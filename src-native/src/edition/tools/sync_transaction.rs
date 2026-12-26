//! Mutations keep durable journals and byte backups or intact displaced objects.
//! Recovery adopts only bytes proven to have reached disk; it never replays writes.
#[cfg(test)]
use super::plan::Plan;
use super::plan::{
    blob, bytes_equal_file, compact_entry, is_skill_package_dir, obstacle, obstacle_from_metadata,
    target_identity, target_identity_starts_with, target_state, LinkReplaceKind, ManifestIndex,
    Planned, PlannedLink,
};
use super::*;
use base64::Engine;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicUsize, Ordering};

fn encode(value: &Value) -> Result<String> {
    serde_json::to_string_pretty(value).map_err(err)
}
fn timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn nonce() -> Result<u64> {
    let mut bytes = [0; 8];
    getrandom::fill(&mut bytes).map_err(|_| "系统随机数不可用，未开始同步".to_owned())?;
    Ok(u64::from_ne_bytes(bytes))
}
pub(super) fn owned_relative(resource: &str, relative: &str) -> bool {
    let path = Path::new(relative);
    if path.is_absolute()
        || path
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return false;
    }
    match resource {
        "instructions" => ["CLAUDE.md", "AGENTS.md"].contains(&relative),
        "skills" => [".claude/skills/", ".agents/skills/", ".kiro/skills/"]
            .iter()
            .any(|p| relative.starts_with(p)),
        "agents" => {
            [".claude/agents/", ".codex/agents/", ".agents/agents/"]
                .iter()
                .any(|p| relative.starts_with(p))
                || relative == ".codex/config.toml"
                || (relative.starts_with(".kiro/agents/")
                    && path
                        .extension()
                        .is_some_and(|ext| ext == "md" || ext == "json"))
        }
        _ => false,
    }
}
/// Removes empty directories bottom-up under `dir` (inclusive) without touching files or links.
fn remove_empty_dir_tree(dir: &Path) -> Result<()> {
    let meta = match fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(err(e)),
    };
    if super::link::is_dir_link(dir, &meta) || !meta.is_dir() {
        return Err("目录在切换为符号链接前发生变化，已保留".into());
    }
    let mut dirs = vec![dir.to_path_buf()];
    let mut order = Vec::new();
    while let Some(current) = dirs.pop() {
        order.push(current.clone());
        for entry in fs::read_dir(&current).map_err(err)? {
            let entry = entry.map_err(err)?;
            let path = entry.path();
            let child_meta = fs::symlink_metadata(&path).map_err(err)?;
            if !super::link::is_dir_link(&path, &child_meta) && child_meta.is_dir() {
                dirs.push(path);
            } else {
                return Err("目录中存在未清理文件，已保留原目录".into());
            }
        }
    }
    for d in order.into_iter().rev() {
        fs::remove_dir(&d).map_err(err)?;
    }
    Ok(())
}
/// Best-effort pruning of empty managed directories up to (and including) managed skill roots,
/// stopping strictly inside `target_root` and never traversing symlinks.
fn prune_empty_managed_ancestors(target_root: &Path, removed_path: &Path) {
    let mut current = removed_path.parent();
    while let Some(dir) = current {
        if dir == target_root {
            break;
        }
        let Ok(rel) = dir.strip_prefix(target_root) else {
            break;
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        let managed_root = rel_str == ".claude/skills"
            || rel_str == ".agents/skills"
            || rel_str == ".kiro/skills"
            || rel_str.starts_with(".claude/skills/")
            || rel_str.starts_with(".agents/skills/")
            || rel_str.starts_with(".kiro/skills/");
        if !managed_root {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(dir) else {
            break;
        };
        if super::link::is_dir_link(dir, &meta) || !meta.is_dir() {
            break;
        }
        if fs::remove_dir(dir).is_err() {
            break;
        }
        current = dir.parent();
    }
}
fn manifest_entry(profile: &Value, item: &Planned) -> Value {
    let mut entry = json!({"profileId":profile["id"],"resource":item.proposal.resource,"targetPath":item.proposal.path});
    if item.proposal.policy_merge && item.previous["mergedPolicyOriginal"].is_object() {
        entry["mergedPolicyOriginal"] = item.previous["mergedPolicyOriginal"].clone();
    }
    entry
}
fn original_bytes(entry: &Value) -> Result<Option<Vec<u8>>> {
    let original = &entry["mergedPolicyOriginal"];
    if original["existed"] != true {
        return Ok(None);
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text(original, "base64"))
        .map_err(|_| "原配置备份无法读取")?;
    if original["hash"] != digest(&bytes) {
        return Err("原配置备份校验失败，已保留记录".into());
    }
    Ok(Some(bytes))
}
fn issue(item: &Value, code: &str, message: &str) -> Value {
    json!({"code":code,"resource":item["resource"],"relativePath":item["relativePath"],
        "sourcePath":item["sourcePath"],"targetPath":item["targetPath"],"message":message})
}
fn read_journal_item(root: &Path, canonical_root: &Path, file: &fs::DirEntry) -> Result<Value> {
    let path = file.path();
    verify_physical_descendant(root, canonical_root, &path)?;
    serde_json::from_str(&read(&path)?.ok_or("操作项缺失")?)
        .map_err(|_| "同步操作项损坏".to_owned())
}
fn journal_batch<T: Send>(
    files: &[fs::DirEntry],
    action: impl Fn(&fs::DirEntry) -> Result<T> + std::marker::Sync,
) -> Result<Vec<T>> {
    std::thread::scope(|scope| {
        let action = &action;
        let workers: Vec<_> = files
            .chunks(8)
            .map(|group| scope.spawn(move || group.iter().map(action).collect::<Result<Vec<_>>>()))
            .collect();
        let groups = workers
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .map_err(|_| "同步日志文件任务失败".to_owned())?
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(groups.into_iter().flatten().collect())
    })
}
fn remove_journal_file(root: &Path, canonical_root: &Path, file: &fs::DirEntry) -> Result<()> {
    // Directories and links stay for remove_dir_all, which never follows links.
    if file.file_type().map_err(err)?.is_file() {
        let path = file.path();
        verify_physical_descendant(root, canonical_root, &path)?;
        fs::remove_file(path).map_err(err)?;
    }
    Ok(())
}
struct JournalLog {
    file: std::sync::Mutex<std::io::BufWriter<fs::File>>,
}
impl JournalLog {
    fn open(path: &Path) -> Result<Self> {
        let private = credentials::prepare_private_write(path)?;
        let mut options = fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(path).map_err(err)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(err)?;
        }
        if private {
            credentials::private_permissions(path, false)?;
        }
        Ok(Self {
            file: std::sync::Mutex::new(std::io::BufWriter::new(file)),
        })
    }
    fn append(&self, index: usize, mut item: Value) -> Result<()> {
        item["index"] = json!(index);
        let line = serde_json::to_string(&item).map_err(err)?;
        let mut writer = self.file.lock().unwrap();
        writer.write_all(line.as_bytes()).map_err(err)?;
        writer.write_all(b"\n").map_err(err)?;
        writer.flush().map_err(err)
    }
    fn sync(&self) -> Result<()> {
        let mut writer = self.file.lock().unwrap();
        writer.flush().map_err(err)?;
        writer.get_ref().sync_all().map_err(err)
    }
}
impl Sync {
    // A leaf link may be moved intact. Every ancestor inside target_root must still be a real physical directory.
    pub(super) fn target_leaf_in(
        &self,
        anchor: &TargetAnchor,
        path: &Path,
        cache: Option<&mut PathCache>,
        allow_missing_cache: bool,
    ) -> Result<PathBuf> {
        let parent = path.parent().ok_or("目标目录无效")?;
        self.verify_target_parent(anchor, parent, cache, allow_missing_cache)?;
        if path.file_name().is_none() {
            return Err("目标文件名无效".into());
        }
        Ok(path.to_path_buf())
    }
    pub(super) fn private(&self, path: &Path) -> Result<PathBuf> {
        if !path.starts_with(&self.root) {
            return Err("同步操作记录越出数据目录".into());
        }
        self.verify_private_path(path, None)?;
        Ok(path.to_path_buf())
    }
    fn json_write(&self, path: &Path, value: &Value) -> Result<()> {
        self.private(path)?;
        fs::create_dir_all(path.parent().ok_or("操作目录无效")?).map_err(err)?;
        write(path, &encode(value)?)
    }
    fn manifest_save(&self, expected: &Value, value: &Value) -> Result<()> {
        let path = self.private(&self.root.join("config-sync-manifest.json"))?;
        let source = read(&path)?;
        let current = match &source {
            Some(source) => serde_json::from_str(source).map_err(err)?,
            None => json!({"version":1,"entries":{}}),
        };
        if &current != expected {
            return Err("同步所有权记录被其他会话修改，已保留操作日志，请刷新后重试".into());
        }
        let mut value = value.clone();
        for entry in value["entries"]
            .as_object_mut()
            .ok_or("同步路径清单无效")?
            .values_mut()
        {
            *entry = compact_entry(entry);
        }
        if current == value {
            return Ok(());
        }
        if let Some(source) = &source {
            self.backup_manifest_source(source)?;
        }
        write_checked(&path, source.as_deref().unwrap_or(""), &encode(&value)?)
    }
    fn backup_manifest(&self) -> Result<()> {
        let Some(source) = read(&self.private(&self.root.join("config-sync-manifest.json"))?)?
        else {
            return Ok(());
        };
        self.backup_manifest_source(&source)
    }
    fn backup_manifest_source(&self, source: &str) -> Result<()> {
        let path = self.private(
            &self
                .root
                .join("config-sync-backups/ledgers")
                .join(format!("{}.json", digest(source.as_bytes()))),
        )?;
        if let Some(saved) = read(&path)? {
            if saved != source {
                return Err("同步账本备份校验失败，未修改目标".into());
            }
            return Ok(());
        }
        let app_anchor = TargetAnchor {
            root: self.root.clone(),
            canonical: self.canonical_app_root(None)?,
        };
        self.atomic_bytes(&app_anchor, &path, None, source.as_bytes())
    }
    fn operation_dir(&self, id: &str) -> Result<PathBuf> {
        let valid = id.split_once('-').is_some_and(|(ts, hex)| {
            !ts.is_empty()
                && ts.bytes().all(|b| b.is_ascii_digit())
                && hex.len() == 8
                && hex.bytes().all(|b| b.is_ascii_hexdigit())
        });
        if !valid {
            return Err("无效的同步操作记录".into());
        }
        self.private(&self.root.join("config-sync-journal/operations").join(id))
    }
    fn pointer(&self) -> Result<Option<Value>> {
        let path = self.private(&self.root.join("config-sync-journal/running.json"))?;
        read(&path)?
            .map(|s| {
                serde_json::from_str(&s).map_err(|_| "同步恢复指针损坏，原记录已保留".to_owned())
            })
            .transpose()
    }
    fn start_operation(&self, profile: &Value) -> Result<String> {
        if self.pointer()?.is_some() {
            return Err("存在未完成的同步操作，先恢复后继续".into());
        }
        self.backup_manifest()?;
        let id = format!("{}-{:08x}", timestamp(), nonce()? as u32);
        let dir = self.operation_dir(&id)?;
        self.json_write(
            &dir.join("operation.json"),
            &json!({"version":1,"id":id,"profileId":profile["id"],"createdAt":timestamp()}),
        )?;
        self.json_write(
            &self.root.join("config-sync-journal/running.json"),
            &json!({"id":id}),
        )?;
        Ok(id)
    }
    fn journal_path(&self, id: &str) -> Result<PathBuf> {
        Ok(self.operation_dir(id)?.join("items.jsonl"))
    }
    fn open_journal(&self, id: &str) -> Result<JournalLog> {
        let path = self.private(&self.journal_path(id)?)?;
        JournalLog::open(&path)
    }
    fn journal(&self, id: &str, index: usize, item: Value) -> Result<()> {
        let log = self.open_journal(id)?;
        log.append(index, item)?;
        log.sync()
    }
    fn finish_operation(&self, id: &str) -> Result<()> {
        let pointer = self.private(&self.root.join("config-sync-journal/running.json"))?;
        if self.pointer()?.is_some_and(|p| p["id"] != id) {
            return Err("同步操作指针已变化，保留恢复记录".into());
        }
        // Keep backups in a separate directory even after a successful operation.
        if pointer.exists() {
            fs::remove_file(pointer).map_err(err)?;
        }
        let directory = self.operation_dir(id)?;
        let jsonl = self.private(&directory.join("items.jsonl"))?;
        if jsonl.is_file() {
            fs::remove_file(jsonl).map_err(err)?;
        }
        let items = self.private(&directory.join("items"))?;
        if items.is_dir() {
            let app_canon = self.canonical_app_root(None)?;
            let files = fs::read_dir(&items)
                .map_err(err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(err)?;
            for batch in files.chunks(32) {
                journal_batch(batch, |entry| {
                    remove_journal_file(&self.root, &app_canon, entry)
                })?;
            }
        }
        fs::remove_dir_all(directory).map_err(err)
    }
    fn target_from_root(
        &self,
        anchor: &TargetAnchor,
        resource: &str,
        relative: &str,
        raw: &str,
    ) -> Result<PathBuf> {
        if !owned_relative(resource, relative) {
            return Err("同步操作不属于本产品管理的字段或路径".into());
        }
        let path = self.target_leaf_in(anchor, Path::new(raw), None, false)?;
        if path != anchor.root.join(relative) {
            return Err("同步目标与操作记录不一致".into());
        }
        Ok(path)
    }
    fn verify_recovery_target(
        &self,
        anchor: &TargetAnchor,
        identity: &(String, String, String),
        path: &Path,
        hash: &Option<String>,
    ) -> Result<()> {
        if self.target_from_root(anchor, &identity.0, &identity.1, &identity.2)? != path
            || target_state(path)? != *hash
        {
            return Err("同步目标在恢复期间被外部修改，已保留操作日志，请刷新后重试".into());
        }
        Ok(())
    }
    pub(super) fn recover(&self, manifest: &mut Value, persist: bool) -> Result<()> {
        let Some(pointer) = self.pointer()? else {
            return Ok(());
        };
        let id = text(&pointer, "id");
        let dir = self.operation_dir(id)?;
        let operation: Value = serde_json::from_str(
            &read(&self.private(&dir.join("operation.json"))?)?
                .ok_or("同步恢复记录缺失，已保留现场")?,
        )
        .map_err(|_| "同步恢复记录损坏".to_owned())?;
        if operation["version"] != 1 || operation["id"] != id {
            return Err("同步恢复记录不匹配".into());
        }
        let config = self.read_config()?;
        let profile = config["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == operation["profileId"])
            .ok_or("原同步配置已移除，保留日志，需手动确认恢复范围")?;
        let items = self.private(&dir.join("items"))?;
        let jsonl = self.private(&dir.join("items.jsonl"))?;
        let target_anchor = self.resolve_anchor(text(profile, "target"), None)?;
        let app_canon = self.canonical_app_root(None)?;
        let before = self.manifest_raw()?;
        let mut manifest_index = ManifestIndex::build(manifest)?;
        let mut targets = std::collections::HashMap::new();
        let mut apply_recovered_item = |item: Value| -> Result<()> {
            let identity = (
                text(&item, "resource").to_owned(),
                text(&item, "relativePath").to_owned(),
                text(&item, "targetPath").to_owned(),
            );
            if !targets.contains_key(&identity) {
                let path =
                    self.target_from_root(&target_anchor, &identity.0, &identity.1, &identity.2)?;
                let hash = target_state(&path)?;
                targets.insert(identity.clone(), (path, hash));
            }
            let (path, hash) = &targets[&identity];
            if item["action"] == "forget"
                || item["action"] == "remove" && hash.is_none()
                || item["action"] == "restore"
                    && hash.as_ref().is_some_and(|hash| item["afterHash"] == *hash)
            {
                manifest_index.retire_target(manifest, path, &profile["id"], &item["resource"])?;
            } else if (["write", "adopt"].contains(&text(&item, "action"))
                && hash.as_ref().is_some_and(|hash| item["afterHash"] == *hash))
                || (item["action"] == "link"
                    && super::link::dir_link_matches(path, Path::new(text(&item, "linkTarget"))))
            {
                let next = &item["manifestAfter"];
                if next["profileId"] != profile["id"]
                    || next["targetPath"] != json!(path)
                    || next["resource"] != item["resource"]
                {
                    return Err("同步恢复所有权不匹配，保留记录".into());
                }
                manifest_index.set_target(manifest, path, next.clone())?;
            }
            Ok(())
        };
        if items.exists() {
            let mut files = fs::read_dir(&items)
                .map_err(err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(err)?;
            files.sort_by_key(|e| {
                e.path()
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.parse::<usize>().ok())
            });
            files.retain(|file| {
                let name = file.file_name();
                let Some(s) = name.to_str() else {
                    return false;
                };
                s.strip_suffix(".json")
                    .is_some_and(|stem| stem.len() >= 6 && stem.bytes().all(|b| b.is_ascii_digit()))
            });
            for batch in files.chunks(32) {
                // Read at most 32 entries with four workers. Apply the results
                // in the same numeric order; every physical-path check remains.
                for item in journal_batch(batch, |entry| {
                    read_journal_item(&self.root, &app_canon, entry)
                })? {
                    apply_recovered_item(item)?;
                }
            }
        }
        if jsonl.exists() {
            verify_physical_descendant(&self.root, &app_canon, &jsonl)?;
            let file = fs::File::open(&jsonl).map_err(err)?;
            let mut reader = BufReader::new(file);
            let mut entries = Vec::new();
            let mut line = String::new();
            loop {
                line.clear();
                let n = reader.read_line(&mut line).map_err(err)?;
                if n == 0 {
                    break;
                }
                let terminated = line.ends_with('\n');
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match serde_json::from_str::<Value>(trimmed) {
                    Ok(item) => entries.push(item),
                    Err(_) if !terminated => {
                        // A crash mid-line before trailing newline never completed its target write.
                        break;
                    }
                    Err(_) => return Err("同步操作项损坏".to_owned()),
                }
            }
            entries.sort_by_key(|item| item["index"].as_u64().unwrap_or(u64::MAX));
            for item in entries {
                apply_recovered_item(item)?;
            }
        }
        // A recovery observes each target once, even if thousands of journal
        // entries refer to it. Recheck live paths and bytes before accepting it.
        for (identity, (path, hash)) in targets {
            self.verify_recovery_target(&target_anchor, &identity, &path, &hash)?;
        }
        if persist {
            self.manifest_save(&before, manifest)?;
            self.finish_operation(id)?;
        }
        Ok(())
    }
    fn atomic_bytes(
        &self,
        anchor: &TargetAnchor,
        path: &Path,
        expected: Option<&str>,
        bytes: &[u8],
    ) -> Result<()> {
        self.atomic_bytes_impl(anchor, path, expected, bytes, false, true)
    }
    fn atomic_bytes_impl(
        &self,
        anchor: &TargetAnchor,
        path: &Path,
        expected: Option<&str>,
        bytes: &[u8],
        parent_verified: bool,
        durable: bool,
    ) -> Result<()> {
        if !parent_verified {
            self.target_leaf_in(anchor, path, None, false)?;
        }
        let existing_meta = match fs::symlink_metadata(path) {
            Ok(meta) => Some(meta),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(err(e)),
        };
        if let Some(meta) = &existing_meta {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err("目标不是普通文件，已保留原位置".into());
            }
        }
        if expected.is_none() {
            if existing_meta.is_some() {
                return Err("目标在写入前被外部修改，本次未覆盖".into());
            }
        } else if blob(path)?.as_ref().map(|b| digest(b)).as_deref() != expected {
            return Err("目标在写入前被外部修改，本次未覆盖".into());
        }
        let permissions = existing_meta.as_ref().map(|m| m.permissions());
        if permissions.as_ref().is_some_and(|p| p.readonly()) {
            return Err("目标文件设为只读，本次未覆盖；请调整权限后重试".into());
        }
        if !parent_verified {
            fs::create_dir_all(path.parent().ok_or("目标目录无效")?).map_err(err)?;
        }
        let tmp = path.with_file_name(format!(".xwxdeck-sync-{:016x}.tmp", nonce()?));
        let result = (|| {
            let mut file = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&tmp)
                .map_err(err)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(
                    permissions
                        .clone()
                        .unwrap_or_else(|| fs::Permissions::from_mode(0o600)),
                )
                .map_err(err)?;
            }
            file.write_all(bytes).map_err(err)?;
            if durable {
                file.sync_all().map_err(err)?;
            }
            drop(file);
            if !parent_verified {
                self.target_leaf_in(anchor, path, None, false)?;
            }
            if expected.is_none() {
                match fs::symlink_metadata(path) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Ok(_) => return Err("目标在写入前被外部修改，本次未覆盖".into()),
                    Err(e) => return Err(err(e)),
                }
            } else {
                if blob(path)?.as_ref().map(|b| digest(b)).as_deref() != expected {
                    return Err("目标在写入前被外部修改，本次未覆盖".into());
                }
                if fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) {
                    return Err("目标权限在写入前发生变化，本次未覆盖".into());
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Some(before) = &permissions {
                        if fs::metadata(path).is_ok_and(|m| m.permissions().mode() != before.mode())
                        {
                            return Err("目标权限在写入前发生变化，本次未覆盖".into());
                        }
                    }
                }
            }
            fs::rename(&tmp, path).map_err(err)?;
            #[cfg(unix)]
            if durable {
                if let Ok(parent) = fs::File::open(path.parent().unwrap()) {
                    let _ = parent.sync_all();
                }
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
    fn write_new_private_file(path: &Path, bytes: &[u8]) -> Result<()> {
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .map_err(err)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(err)?;
        }
        file.write_all(bytes).map_err(err)?;
        Ok(())
    }
    fn prepare_backup_dir(&self, id: &str) -> Result<PathBuf> {
        let directory =
            self.private(&self.root.join("config-sync-backups").join(id).join("files"))?;
        fs::create_dir_all(&directory).map_err(err)?;
        let probe = directory.join("probe.meta.json");
        let _ = credentials::prepare_private_write(&probe)?;
        Ok(directory)
    }
    fn write_backup_in_dir(
        &self,
        directory: &Path,
        index: usize,
        path: &Path,
        bytes: &[u8],
    ) -> Result<PathBuf> {
        let copy = directory.join(format!("{index:06}.bin"));
        Self::write_new_private_file(&copy, bytes)?;
        let meta = encode(&json!({"targetPath":path,"savedAt":timestamp()}))?;
        Self::write_new_private_file(&copy.with_extension("meta.json"), meta.as_bytes())?;
        Ok(copy)
    }
    fn backup(&self, id: &str, index: usize, path: &Path, bytes: &[u8]) -> Result<PathBuf> {
        let directory = self.prepare_backup_dir(id)?;
        self.write_backup_in_dir(&directory, index, path, bytes)
    }
    fn write_journal(
        &self,
        journal: Option<&JournalLog>,
        id: &str,
        index: usize,
        item: Value,
    ) -> Result<()> {
        if let Some(log) = journal {
            log.append(index, item)
        } else {
            self.journal(id, index, item)
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn apply_write_item(
        &self,
        profile: &Value,
        target_anchor: &TargetAnchor,
        item: &Planned,
        id: &str,
        index: usize,
        journal: Option<&JournalLog>,
        backup_dir: Option<&std::sync::Mutex<Option<PathBuf>>>,
        verified_parents: Option<&HashSet<PathBuf>>,
    ) -> Result<(Option<PathBuf>, PathBuf, Value)> {
        let p = &item.proposal;
        let parent_verified = verified_parents
            .is_some_and(|set| p.path.parent().is_some_and(|parent| set.contains(parent)));
        let path = if parent_verified {
            if !owned_relative(&p.resource, &p.relative) {
                return Err("同步操作不属于本产品管理的字段或路径".into());
            }
            if p.path != target_anchor.root.join(&p.relative) {
                return Err("同步目标与操作记录不一致".into());
            }
            p.path.clone()
        } else {
            self.target_from_root(
                target_anchor,
                &p.resource,
                &p.relative,
                p.path.to_str().ok_or("目标路径无效")?,
            )?
        };
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => Some(meta),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(err(e)),
        };
        if let Some(identity) = meta.as_ref().and_then(|m| obstacle_from_metadata(&path, m)) {
            let mut item = item.clone();
            item.obstacle = Some(identity);
            let (copy, next) = self.replace_obstacle_item(
                profile,
                target_anchor,
                &item,
                id,
                index,
                &path,
                journal,
            )?;
            return Ok((copy, path, next));
        }
        if item.kind == "adopt" && !p.policy_merge {
            if let Some(m) = &meta {
                if !m.is_file() {
                    return Err("目标不是普通文件，已保留原位置".into());
                }
            }
            return Ok((None, path, manifest_entry(profile, item)));
        }
        let current = match meta {
            None => None,
            Some(m) if !m.is_file() => return Err("目标不是普通文件，已保留原位置".into()),
            Some(_) => Some(fs::read(&path).map_err(err)?),
        };
        let bytes = if p.policy_merge {
            adapters::skill_policy_candidate(current.as_deref(), true)?
                .ok_or("未能生成 Skill 策略")?
        } else if p.relative == ".codex/config.toml" {
            let raw = p.payload.read_bytes()?;
            let required = std::str::from_utf8(&raw)
                .map_err(err)?
                .parse::<toml_edit::DocumentMut>()
                .map_err(err)?["agents"]["max_depth"]
                .as_integer()
                .ok_or("Agent 委派深度无效")?;
            super::project::merge(current.as_deref(), required as usize)?
        } else {
            p.payload.read_bytes()?
        };
        let hash = current.as_ref().map(|b| digest(b));
        let mut copy = None;
        if item.kind != "adopt" {
            if let Some(existing_bytes) = &current {
                let saved = if let Some(slot) = backup_dir {
                    let dir = {
                        let mut guard = slot.lock().unwrap();
                        if let Some(dir) = guard.as_ref() {
                            dir.clone()
                        } else {
                            let created = self.prepare_backup_dir(id)?;
                            *guard = Some(created.clone());
                            created
                        }
                    };
                    self.write_backup_in_dir(&dir, index, &path, existing_bytes)?
                } else {
                    self.backup(id, index, &path, existing_bytes)?
                };
                copy = Some(saved);
            }
        }
        let mut next = manifest_entry(profile, item);
        if p.policy_merge && p.relative.ends_with("/agents/openai.yaml") {
            let original = &item.previous["mergedPolicyOriginal"];
            let baseline = if original.is_object() {
                let saved = if original["existed"] == true {
                    base64::engine::general_purpose::STANDARD
                        .decode(text(original, "base64"))
                        .ok()
                        .filter(|bytes| original["hash"] == digest(bytes))
                } else {
                    None
                };
                current
                    .as_deref()
                    .and_then(|bytes| adapters::restore_policy(bytes, saved.as_deref()).ok())
                    .unwrap_or_else(|| current.clone())
            } else {
                current.clone()
            };
            next["mergedPolicyOriginal"] = json!({"existed":baseline.is_some(),"base64":baseline.as_ref().map(|b|base64::engine::general_purpose::STANDARD.encode(b)),"hash":baseline.as_ref().map(|b|digest(b))});
        }
        if item.kind != "adopt" {
            self.write_journal(
                journal,
                id,
                index,
                json!({"action":"write","resource":p.resource,"relativePath":p.relative,"targetPath":path,"afterHash":digest(&bytes),"manifestAfter":next}),
            )?;
            self.atomic_bytes_impl(
                target_anchor,
                &path,
                hash.as_deref(),
                &bytes,
                parent_verified,
                false,
            )?;
        }
        Ok((copy, path, next))
    }
    #[cfg(test)]
    fn apply_write(
        &self,
        plan: &mut Plan,
        item: &Planned,
        id: &str,
        index: usize,
    ) -> Result<Option<PathBuf>> {
        let target_anchor = self.resolve_anchor(text(&plan.profile, "target"), None)?;
        let (copy, path, next) = self.apply_write_item(
            &plan.profile,
            &target_anchor,
            item,
            id,
            index,
            None,
            None,
            None,
        )?;
        // Metadata-only adoption commits with the archived manifest as one batch.
        // No target bytes changed, so a crash can safely recompute it on retry.
        super::plan::set_manifest_target(&mut plan.manifest, &path, next)?;
        Ok(copy)
    }
    fn object_backup_path(
        &self,
        anchor: &TargetAnchor,
        path: &Path,
        id: &str,
        meta_name: &str,
    ) -> Result<PathBuf> {
        let backups = anchor.root.join(".xwxdeck-conflicts");
        self.verify_target_parent(anchor, &backups, None, false)?;
        fs::create_dir_all(&backups).map_err(err)?;
        self.verify_target_parent(anchor, &backups, None, false)?;
        let stem = meta_name.trim_end_matches(".meta.json");
        let directory = backups.join(format!("{id}-{stem}-{:016x}", nonce()?));
        fs::create_dir(&directory).map_err(err)?;
        let copy = directory.join("original");
        self.json_write(
            &self
                .root
                .join("config-sync-conflicts")
                .join(id)
                .join(meta_name),
            &json!({"targetPath":path,"backupPath":copy,"savedAt":timestamp()}),
        )?;
        Ok(copy)
    }
    fn move_object(
        &self,
        anchor: &TargetAnchor,
        path: &Path,
        copy: &Path,
        state: &str,
    ) -> Result<()> {
        self.target_leaf_in(anchor, path, None, false)?;
        if obstacle(path)?.as_deref() != Some(state) {
            return Err("目标对象正在变化，请重试同步".into());
        }
        fs::rename(path, copy).map_err(err)
    }
    fn displace_parent_obstacle(
        &self,
        anchor: &TargetAnchor,
        obs: &ParentObstacle,
        id: &str,
        slot: usize,
    ) -> Result<PathBuf> {
        let parent = obs.path.parent().ok_or("目标目录无效")?;
        self.verify_target_parent(anchor, parent, None, false)?;
        let meta = match fs::symlink_metadata(&obs.path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err("目标目录已不存在，请重试同步".into());
            }
            Err(e) => return Err(err(e)),
        };
        if parent_obstacle_identity(&obs.path, &meta) != obs.identity {
            return Err("目标目录在同步前发生变化，请重试同步".into());
        }
        let copy = self.object_backup_path(
            anchor,
            &obs.path,
            id,
            &format!("parent-{slot:06}.meta.json"),
        )?;
        if let Err(error) = fs::rename(&obs.path, &copy) {
            if let Some(backup_parent) = copy.parent() {
                let _ = fs::remove_dir(backup_parent);
            }
            return Err(format!(
                "无法备份占位目录或链接 {}：{}",
                obs.relative, error
            ));
        }
        Ok(copy)
    }
    fn write_displaced(
        &self,
        anchor: &TargetAnchor,
        path: &Path,
        copy: &Path,
        bytes: &[u8],
    ) -> Result<()> {
        if let Err(error) = self.atomic_bytes(anchor, path, None, bytes) {
            if fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                && self.target_leaf_in(anchor, path, None, false).is_ok()
                && fs::rename(copy, path).is_ok()
            {
                return Err(format!("{error}；原对象已恢复到原位置"));
            }
            return Err(format!(
                "{error}；原对象已保留，备份位置：{}",
                copy.display()
            ));
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn replace_obstacle_item(
        &self,
        profile: &Value,
        anchor: &TargetAnchor,
        item: &Planned,
        id: &str,
        index: usize,
        path: &Path,
        journal: Option<&JournalLog>,
    ) -> Result<(Option<PathBuf>, Value)> {
        let p = &item.proposal;
        let bytes = p.payload.read_bytes()?;
        let copy = self.object_backup_path(anchor, path, id, &format!("{index:06}.meta.json"))?;
        let next = manifest_entry(profile, item);
        self.write_journal(
            journal,
            id,
            index,
            json!({"action":"write","resource":p.resource,"relativePath":p.relative,"targetPath":path,"afterHash":digest(&bytes),"manifestAfter":next}),
        )?;
        self.move_object(
            anchor,
            path,
            &copy,
            item.obstacle.as_deref().ok_or("目标对象已不存在")?,
        )?;
        self.write_displaced(anchor, path, &copy, &bytes)?;
        Ok((Some(copy), next))
    }
    #[allow(clippy::too_many_arguments)]
    fn apply_removal_item(
        &self,
        target_anchor: &TargetAnchor,
        removal: &Value,
        id: &str,
        index: usize,
        journal: &JournalLog,
        backup_dir: &std::sync::Mutex<Option<PathBuf>>,
        verified_parents: &HashSet<PathBuf>,
    ) -> Result<(PathBuf, bool)> {
        let raw_target = text(removal, "targetPath");
        let resource = text(removal, "resource");
        let relative = text(removal, "relativePath");
        let raw_path = Path::new(raw_target);
        let parent_verified = raw_path
            .parent()
            .is_some_and(|parent| verified_parents.contains(parent));
        let path = if parent_verified {
            if !owned_relative(resource, relative) {
                return Err("同步操作不属于本产品管理的字段或路径".into());
            }
            if raw_path != target_anchor.root.join(relative) {
                return Err("同步目标与操作记录不一致".into());
            }
            raw_path.to_path_buf()
        } else {
            self.target_from_root(target_anchor, resource, relative, raw_target)?
        };
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => Some(meta),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(err(e)),
        };
        if let Some(m) = &meta {
            if is_skill_package_dir(resource, relative) && super::link::is_dir_link(&path, m) {
                journal.append(
                    index,
                    json!({"action":"remove","resource":removal["resource"],"relativePath":removal["relativePath"],"targetPath":path,"afterHash":Value::Null}),
                )?;
                super::link::remove_dir_link(&path)?;
                return Ok((path, true));
            }
        }
        if let Some(state) = meta.as_ref().and_then(|m| obstacle_from_metadata(&path, m)) {
            let restore = original_bytes(removal)?;
            let copy = self.object_backup_path(
                target_anchor,
                &path,
                id,
                &format!("{index:06}.meta.json"),
            )?;
            journal.append(
                index,
                json!({"action":if restore.is_some(){"restore"}else{"remove"},"resource":removal["resource"],"relativePath":removal["relativePath"],"targetPath":path,"afterHash":restore.as_ref().map(|b|digest(b))}),
            )?;
            self.move_object(target_anchor, &path, &copy, &state)?;
            if let Some(bytes) = restore {
                self.write_displaced(target_anchor, &path, &copy, &bytes)?;
            }
            return Ok((path, true));
        }
        let current = match meta {
            None => None,
            Some(m) if !m.is_file() => return Err("目标不是普通文件，已保留原位置".into()),
            Some(_) => Some(fs::read(&path).map_err(err)?),
        };
        let Some(current) = current else {
            let restore = original_bytes(removal)?;
            journal.append(
                index,
                json!({"action":if restore.is_some(){"restore"}else{"remove"},"resource":removal["resource"],"relativePath":removal["relativePath"],"targetPath":path,"afterHash":restore.as_ref().map(|b|digest(b))}),
            )?;
            if let Some(bytes) = &restore {
                self.atomic_bytes_impl(target_anchor, &path, None, bytes, parent_verified, false)?;
            }
            return Ok((path, restore.is_some()));
        };
        let dir = {
            let mut guard = backup_dir.lock().unwrap();
            if let Some(dir) = guard.as_ref() {
                dir.clone()
            } else {
                let created = self.prepare_backup_dir(id)?;
                *guard = Some(created.clone());
                created
            }
        };
        self.write_backup_in_dir(&dir, index, &path, &current)?;
        let restore = if removal["mergedPolicyOriginal"].is_object() {
            let original = original_bytes(removal)?;
            adapters::restore_policy(&current, original.as_deref())?
        } else {
            None
        };
        journal.append(
            index,
            json!({"action":if restore.is_some(){"restore"}else{"remove"},"resource":removal["resource"],"relativePath":removal["relativePath"],"targetPath":path,"afterHash":restore.as_ref().map(|bytes|digest(bytes))}),
        )?;
        if !parent_verified {
            self.target_leaf_in(target_anchor, &path, None, false)?;
        }
        let recheck = fs::symlink_metadata(&path).ok();
        let unchanged = recheck.as_ref().is_some_and(|m| {
            !m.file_type().is_symlink()
                && m.is_file()
                && m.len() == current.len() as u64
                && bytes_equal_file(&current, &path).unwrap_or(false)
        });
        if !unchanged {
            return Err("目标在删除前发生变化，已保留".into());
        }
        if let Some(bytes) = restore {
            if bytes != current {
                self.atomic_bytes_impl(
                    target_anchor,
                    &path,
                    Some(&digest(&current)),
                    &bytes,
                    parent_verified,
                    false,
                )?;
            }
        } else {
            if recheck.is_some_and(|m| m.permissions().readonly()) {
                return Err("目标文件设为只读，已保留；请调整权限后重试".into());
            }
            fs::remove_file(&path).map_err(err)?;
        }
        Ok((path, true))
    }
    fn persist_config(&self, config: &Value) -> Result<()> {
        let path = self.path();
        let original = read(&path)?;
        if let Some(s) = &original {
            let backup = self.root.join("config-sync-before-native.json");
            if !backup.exists() {
                self.private(&backup)?;
                write(&backup, s)?;
            }
        }
        let updated = encode(config)?;
        if original.as_deref() == Some(updated.as_str()) {
            return Ok(());
        }
        write_checked(&path, original.as_deref().unwrap_or(""), &updated)
    }
    fn report_writing_monotonic(
        &self,
        profile: &str,
        token: &Value,
        completed: usize,
        total: usize,
    ) {
        let mut progress = self.progress.lock().unwrap();
        let prev = if progress["progressId"] == *token && progress["phase"] == "writing" {
            progress["completed"].as_u64().unwrap_or(0) as usize
        } else {
            0
        };
        *progress = json!({
            "profileId": profile,
            "progressId": token,
            "phase": "writing",
            "completed": prev.max(completed),
            "total": total,
        });
    }
}

enum LinkOutcome {
    Adopted,
    Linked,
    FallbackCopied,
}

impl Sync {
    #[allow(clippy::too_many_arguments)]
    fn apply_link_item(
        &self,
        profile: &Value,
        target_anchor: &TargetAnchor,
        link: &PlannedLink,
        id: &str,
        auto_mode: bool,
        journal: &JournalLog,
        backup_dir: &std::sync::Mutex<Option<PathBuf>>,
        manifest_index: &mut ManifestIndex,
        manifest: &mut Value,
        path_cache: &mut PathCache,
        failed_write_identities: &HashSet<String>,
        journal_seq: &mut usize,
    ) -> std::result::Result<LinkOutcome, (&'static str, String)> {
        let p = &link.proposal;
        let path = self
            .target_from_root(
                target_anchor,
                &p.resource,
                &p.relative,
                p.path
                    .to_str()
                    .ok_or(("write-failed", "目标路径无效".into()))?,
            )
            .map_err(|e| ("write-failed", e))?;
        let next = json!({"profileId": profile["id"], "resource": p.resource, "targetPath": path});

        if link.kind == "adopt" {
            if !super::link::dir_link_matches(&path, &p.link_target) {
                return Err((
                    "write-failed",
                    "目标符号链接在写入前发生变化，请重试同步".into(),
                ));
            }
            manifest_index
                .set_target(manifest, &path, next)
                .map_err(|e| ("write-failed", e))?;
            return Ok(LinkOutcome::Adopted);
        }

        if failed_write_identities
            .iter()
            .any(|failed| target_identity_starts_with(failed, &p.canonical_dir_prefix))
        {
            return Err((
                "write-failed",
                "对应实体目录写入未完成，已保留原链接位置".into(),
            ));
        }

        let parent = path
            .parent()
            .ok_or(("write-failed", "目标目录无效".to_owned()))?;
        self.verify_target_parent(target_anchor, parent, Some(path_cache), false)
            .map_err(|e| ("write-failed", e))?;
        fs::create_dir_all(parent).map_err(|e| ("write-failed", err(e)))?;
        path_cache.clear_missing();
        self.verify_target_parent(target_anchor, parent, Some(path_cache), false)
            .map_err(|e| ("write-failed", e))?;

        let mut displaced_backup: Option<PathBuf> = None;
        match &link.replace {
            LinkReplaceKind::None => match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Ok(meta)
                    if super::link::is_dir_link(&path, &meta)
                        && super::link::dir_link_matches(&path, &p.link_target) =>
                {
                    manifest_index
                        .set_target(manifest, &path, next)
                        .map_err(|e| ("write-failed", e))?;
                    return Ok(LinkOutcome::Adopted);
                }
                Ok(_) => {
                    return Err((
                        "write-failed",
                        "目标在创建符号链接前被外部修改，本次未覆盖".into(),
                    ));
                }
                Err(e) => return Err(("write-failed", err(e))),
            },
            LinkReplaceKind::ManagedCopyDir(legacy_files) => {
                let empty_verified = HashSet::new();
                for legacy in legacy_files {
                    let seq = *journal_seq;
                    *journal_seq += 1;
                    let (removed_path, _) = self
                        .apply_removal_item(
                            target_anchor,
                            legacy,
                            id,
                            seq,
                            journal,
                            backup_dir,
                            &empty_verified,
                        )
                        .map_err(|e| ("write-failed", e))?;
                    manifest_index
                        .retire_target(manifest, &removed_path, &profile["id"], &legacy["resource"])
                        .map_err(|e| ("write-failed", e))?;
                }
                remove_empty_dir_tree(&path).map_err(|e| ("write-failed", e))?;
            }
            LinkReplaceKind::ManagedLink => {
                let seq = *journal_seq;
                *journal_seq += 1;
                journal
                    .append(
                        seq,
                        json!({"action":"remove","resource":p.resource,"relativePath":p.relative,"targetPath":path,"afterHash":Value::Null}),
                    )
                    .map_err(|e| ("write-failed", e))?;
                super::link::remove_dir_link(&path).map_err(|e| ("write-failed", e))?;
            }
            LinkReplaceKind::Obstacle {
                identity,
                external_link,
                legacy_entries,
            } => {
                if auto_mode && *external_link {
                    return Err((
                        "parent-link",
                        format!(
                            "目标 {} 为外部符号链接，请在配置同步页点击「自动处理」备份原链接后再同步",
                            p.relative
                        ),
                    ));
                }
                let seq = *journal_seq;
                *journal_seq += 1;
                let copy = self
                    .object_backup_path(
                        target_anchor,
                        &path,
                        id,
                        &format!("link-{seq:06}.meta.json"),
                    )
                    .map_err(|e| ("write-failed", e))?;
                self.move_object(target_anchor, &path, &copy, identity)
                    .map_err(|e| ("write-failed", e))?;
                displaced_backup = Some(copy);
                for legacy in legacy_entries {
                    let fseq = *journal_seq;
                    *journal_seq += 1;
                    let lpath = PathBuf::from(text(legacy, "targetPath"));
                    journal
                        .append(
                            fseq,
                            json!({"action":"forget","resource":legacy["resource"],"relativePath":legacy["relativePath"],"targetPath":lpath}),
                        )
                        .map_err(|e| ("write-failed", e))?;
                    manifest_index
                        .retire_target(manifest, &lpath, &profile["id"], &legacy["resource"])
                        .map_err(|e| ("write-failed", e))?;
                }
            }
        }

        let seq = *journal_seq;
        *journal_seq += 1;
        journal
            .append(
                seq,
                json!({
                    "action": "link",
                    "resource": p.resource,
                    "relativePath": p.relative,
                    "targetPath": path,
                    "linkTarget": p.link_target,
                    "manifestAfter": next,
                }),
            )
            .map_err(|e| ("write-failed", e))?;

        match super::link::create_dir_link(&path, &p.link_target) {
            Ok(_) => {
                manifest_index
                    .set_target(manifest, &path, next)
                    .map_err(|e| ("write-failed", e))?;
                Ok(LinkOutcome::Linked)
            }
            Err(link_error) => {
                self.record_diagnostic(
                    "skill-link-fallback-copy",
                    "info",
                    &format!(
                        "无法创建符号链接 {}，自动回退为文件复制：{link_error}",
                        p.relative
                    ),
                    json!({
                        "profileId": profile["id"],
                        "relativePath": p.relative,
                        "linkTarget": p.link_target_relative,
                    }),
                );
                let mut fallback_ok = true;
                let mut fallback_error = String::new();
                for fb in &p.fallback_files {
                    if let Some(fb_parent) = fb.path.parent() {
                        if let Err(e) = fs::create_dir_all(fb_parent) {
                            fallback_ok = false;
                            fallback_error = err(e);
                            break;
                        }
                    }
                    let fseq = *journal_seq;
                    *journal_seq += 1;
                    let planned = Planned {
                        proposal: fb.clone(),
                        kind: "add".into(),
                        previous: Value::Null,
                        obstacle: None,
                        parent_obstacle: None,
                    };
                    match self.apply_write_item(
                        profile,
                        target_anchor,
                        &planned,
                        id,
                        fseq,
                        Some(journal),
                        Some(backup_dir),
                        None,
                    ) {
                        Ok((_, fb_path, fb_next)) => {
                            if let Err(e) = manifest_index.set_target(manifest, &fb_path, fb_next) {
                                fallback_ok = false;
                                fallback_error = e;
                                break;
                            }
                        }
                        Err(e) => {
                            fallback_ok = false;
                            fallback_error = e;
                            break;
                        }
                    }
                }
                if fallback_ok {
                    Ok(LinkOutcome::FallbackCopied)
                } else {
                    if let Some(copy) = displaced_backup {
                        if fs::symlink_metadata(&path)
                            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                            && fs::rename(&copy, &path).is_ok()
                        {
                            return Err((
                                "write-failed",
                                format!("{fallback_error}；原对象已恢复到原位置"),
                            ));
                        }
                        return Err((
                            "write-failed",
                            format!(
                                "{fallback_error}；原对象已保留，备份位置：{}",
                                copy.display()
                            ),
                        ));
                    }
                    Err(("write-failed", fallback_error))
                }
            }
        }
    }
    fn run_blocking(&self, input: Value) -> Result<Value> {
        let config = if input["profiles"].is_array() {
            normalize(&input)
        } else {
            self.read_config()?
        };
        let auto_mode = input["auto"] == true;
        let profile_id = input["profileId"]
            .as_str()
            .unwrap_or(text(&config, "activeProfileId"))
            .to_owned();
        let progress_id = input["progressId"].clone();
        self.report_progress("planning", &profile_id, &progress_id, 0, 0);
        let mut manifest = self.manifest_raw()?;
        self.recover(&mut manifest, true)?;
        let mut plan = self.build_plan(&input)?;
        self.persist_config(&config)?;
        let mut issues = plan
            .all_entries
            .iter()
            .filter(|e| e["kind"] == "blocked")
            .map(|e| {
                issue(
                    e,
                    e["reasonCode"].as_str().unwrap_or("invalid-source"),
                    text(e, "detail"),
                )
            })
            .collect::<Vec<_>>();
        if plan.preview["ready"] != true {
            return Ok(
                json!({"status":"failed","written":0,"removed":0,"adopted":0,"failed":issues.len(),"completed":0,"issues":issues,"preview":plan.preview}),
            );
        }
        if plan.items.is_empty() && plan.links.is_empty() && plan.removals.is_empty() {
            return Ok(
                json!({"status":if issues.is_empty(){"completed"}else{"failed"},"written":0,"removed":0,"forgotten":0,"adopted":0,"failed":issues.len(),"completed":0,"issues":issues,"preview":plan.preview}),
            );
        }
        let before = self.manifest_raw()?;
        let id = self.start_operation(&plan.profile)?;
        let journal = self.open_journal(&id)?;
        let backup_dir = std::sync::Mutex::new(None::<PathBuf>);
        let mut manifest_index = ManifestIndex::build(&plan.manifest)?;
        let mut path_cache = PathCache::default();
        let target_anchor =
            self.resolve_anchor(text(&plan.profile, "target"), Some(&mut path_cache))?;
        let (mut written, mut removed, mut adopted, mut forgotten) = (0, 0, 0, 0);
        let total = plan.items.len() + plan.links.len() + plan.removals.len();
        let processed = AtomicUsize::new(0);
        self.report_progress("writing", &profile_id, &progress_id, 0, total);
        let mut write_failed = false;
        let mut failed_write_identities: HashSet<String> = HashSet::new();
        let mut journal_seq = plan.items.len();

        // Partition fast metadata-only adoptions from disk writes.
        let mut disk_items: Vec<(usize, Planned)> = Vec::new();
        for (index, item) in plan.items.iter().cloned().enumerate() {
            if item.kind == "adopt" {
                let result = self.apply_write_item(
                    &plan.profile,
                    &target_anchor,
                    &item,
                    &id,
                    index,
                    Some(&journal),
                    Some(&backup_dir),
                    None,
                );
                match result {
                    Ok((_, path, next)) => {
                        manifest_index.set_target(&mut plan.manifest, &path, next)?;
                        adopted += 1;
                    }
                    Err(e) => {
                        write_failed = true;
                        failed_write_identities.insert(target_identity(&item.proposal.path));
                        let message = if plan.removals.is_empty() {
                            e
                        } else {
                            format!("{e}；已保留旧同步文件，写入完成后重试清理")
                        };
                        issues.push(issue(&json!({"resource":item.proposal.resource,"relativePath":item.proposal.relative,"sourcePath":item.proposal.source,"targetPath":item.proposal.path}),"write-failed",&message));
                    }
                }
                let done = processed.fetch_add(1, Ordering::Relaxed) + 1;
                self.report_writing_monotonic(&profile_id, &progress_id, done, total);
            } else {
                disk_items.push((index, item));
            }
        }

        // First transition our own managed skill directory links back to physical directories
        // when switching targets or converting a skill (works seamlessly in both manual & auto sync).
        let mut managed_link_removed: HashSet<PathBuf> = HashSet::new();
        let mut failed_parent_obstacles: Vec<(PathBuf, String)> = Vec::new();
        for (_, item) in &disk_items {
            let Some(obs) = &item.parent_obstacle else {
                continue;
            };
            if !obs.managed_link || managed_link_removed.contains(&obs.path) {
                continue;
            }
            if failed_parent_obstacles
                .iter()
                .any(|(path, _)| *path == obs.path)
            {
                continue;
            }
            let seq = journal_seq;
            journal_seq += 1;
            let result = (|| -> Result<()> {
                journal.append(
                    seq,
                    json!({"action":"remove","resource":"skills","relativePath":obs.relative,"targetPath":obs.path,"afterHash":Value::Null}),
                )?;
                super::link::remove_dir_link(&obs.path)?;
                manifest_index.retire_target(
                    &mut plan.manifest,
                    &obs.path,
                    &plan.profile["id"],
                    &json!("skills"),
                )?;
                Ok(())
            })();
            match result {
                Ok(()) => {
                    managed_link_removed.insert(obs.path.clone());
                    path_cache.clear_under(&obs.path);
                    path_cache.clear_missing();
                }
                Err(error) => {
                    write_failed = true;
                    failed_parent_obstacles.push((obs.path.clone(), error));
                }
            }
        }

        // Archive unique external parent directory obstacles (symlinks/junctions/occupying files)
        // before spawning concurrent writers. Background auto-sync never displaces external parent links silently.
        let mut planned_links = plan.links.clone();
        if auto_mode {
            let mut remaining = Vec::with_capacity(disk_items.len());
            for (index, item) in disk_items {
                if let Some(obs) = &item.parent_obstacle {
                    if obs.managed_link {
                        if let Some((_, reason)) = failed_parent_obstacles
                            .iter()
                            .find(|(path, _)| *path == obs.path)
                        {
                            failed_write_identities.insert(target_identity(&item.proposal.path));
                            issues.push(issue(
                                &json!({"resource":item.proposal.resource,"relativePath":item.proposal.relative,"sourcePath":item.proposal.source,"targetPath":item.proposal.path}),
                                "write-failed",
                                reason,
                            ));
                            let done = processed.fetch_add(1, Ordering::Relaxed) + 1;
                            self.report_writing_monotonic(&profile_id, &progress_id, done, total);
                        } else {
                            remaining.push((index, item));
                        }
                        continue;
                    }
                    write_failed = true;
                    failed_write_identities.insert(target_identity(&item.proposal.path));
                    let msg = if obs.is_link {
                        format!(
                            "父目录 {} 为符号链接，请在配置同步页点击「自动处理」备份原链接后再同步",
                            obs.relative
                        )
                    } else {
                        format!(
                            "父路径 {} 不是目录，请在配置同步页点击「自动处理」备份原对象后再同步",
                            obs.relative
                        )
                    };
                    issues.push(issue(
                        &json!({"resource":item.proposal.resource,"relativePath":item.proposal.relative,"sourcePath":item.proposal.source,"targetPath":item.proposal.path}),
                        "parent-link",
                        &msg,
                    ));
                    let done = processed.fetch_add(1, Ordering::Relaxed) + 1;
                    self.report_writing_monotonic(&profile_id, &progress_id, done, total);
                } else {
                    remaining.push((index, item));
                }
            }
            disk_items = remaining;

            let mut remaining_links = Vec::with_capacity(planned_links.len());
            for link in planned_links {
                if let Some(obs) = &link.parent_obstacle {
                    write_failed = true;
                    let msg = if obs.is_link {
                        format!(
                            "父目录 {} 为符号链接，请在配置同步页点击「自动处理」备份原链接后再同步",
                            obs.relative
                        )
                    } else {
                        format!(
                            "父路径 {} 不是目录，请在配置同步页点击「自动处理」备份原对象后再同步",
                            obs.relative
                        )
                    };
                    issues.push(issue(
                        &json!({"resource":link.proposal.resource,"relativePath":link.proposal.relative,"sourcePath":link.proposal.source,"targetPath":link.proposal.path}),
                        "parent-link",
                        &msg,
                    ));
                    let done = processed.fetch_add(1, Ordering::Relaxed) + 1;
                    self.report_writing_monotonic(&profile_id, &progress_id, done, total);
                } else {
                    remaining_links.push(link);
                }
            }
            planned_links = remaining_links;
        } else {
            let mut unique_obstacles: Vec<ParentObstacle> = Vec::new();
            for obs in disk_items
                .iter()
                .filter_map(|(_, item)| item.parent_obstacle.as_ref())
                .chain(
                    planned_links
                        .iter()
                        .filter_map(|link| link.parent_obstacle.as_ref()),
                )
                .filter(|obs| !obs.managed_link)
            {
                if !unique_obstacles.iter().any(|u| u.path == obs.path) {
                    let depth = obs.path.components().count();
                    let pos = unique_obstacles
                        .iter()
                        .position(|u| {
                            let u_depth = u.path.components().count();
                            u_depth > depth
                                || (u_depth == depth && u.relative.as_str() > obs.relative.as_str())
                        })
                        .unwrap_or(unique_obstacles.len());
                    unique_obstacles.insert(pos, obs.clone());
                }
            }
            let mut displaced_obstacles: Vec<PathBuf> = Vec::new();
            for (slot, obs) in unique_obstacles.iter().enumerate() {
                if let Some((_, reason)) = failed_parent_obstacles
                    .iter()
                    .find(|(failed, _)| obs.path.starts_with(failed))
                {
                    let reason = reason.clone();
                    failed_parent_obstacles.push((obs.path.clone(), reason));
                    continue;
                }
                if displaced_obstacles
                    .iter()
                    .any(|done| obs.path.starts_with(done))
                {
                    continue;
                }
                match self.displace_parent_obstacle(&target_anchor, obs, &id, slot) {
                    Ok(backup_copy) => {
                        displaced_obstacles.push(obs.path.clone());
                        path_cache.clear_under(&obs.path);
                        path_cache.clear_missing();
                        self.record_diagnostic(
                            "parent-obstacle-archived",
                            "info",
                            &format!("已备份并替换占位父路径：{}", obs.relative),
                            json!({
                                "profileId": profile_id,
                                "relativePath": obs.relative,
                                "isLink": obs.is_link,
                                "linkTarget": obs.link_target,
                                "backupPath": app_diagnostics::redact_path(&backup_copy),
                            }),
                        );
                    }
                    Err(error) => {
                        write_failed = true;
                        failed_parent_obstacles.push((obs.path.clone(), error));
                    }
                }
            }
            if !failed_parent_obstacles.is_empty() {
                let mut remaining = Vec::with_capacity(disk_items.len());
                for (index, item) in disk_items {
                    if let Some((_, reason)) = item.parent_obstacle.as_ref().and_then(|obs| {
                        failed_parent_obstacles
                            .iter()
                            .find(|(path, _)| *path == obs.path)
                    }) {
                        failed_write_identities.insert(target_identity(&item.proposal.path));
                        let message = if plan.removals.is_empty() {
                            reason.clone()
                        } else {
                            format!("{reason}；已保留旧同步文件，写入完成后重试清理")
                        };
                        issues.push(issue(
                            &json!({"resource":item.proposal.resource,"relativePath":item.proposal.relative,"sourcePath":item.proposal.source,"targetPath":item.proposal.path}),
                            "write-failed",
                            &message,
                        ));
                        let done = processed.fetch_add(1, Ordering::Relaxed) + 1;
                        self.report_writing_monotonic(&profile_id, &progress_id, done, total);
                    } else {
                        remaining.push((index, item));
                    }
                }
                disk_items = remaining;

                let mut remaining_links = Vec::with_capacity(planned_links.len());
                for link in planned_links {
                    if let Some((_, reason)) = link.parent_obstacle.as_ref().and_then(|obs| {
                        failed_parent_obstacles
                            .iter()
                            .find(|(path, _)| *path == obs.path)
                    }) {
                        let message = if plan.removals.is_empty() {
                            reason.clone()
                        } else {
                            format!("{reason}；已保留旧同步文件，写入完成后重试清理")
                        };
                        issues.push(issue(
                            &json!({"resource":link.proposal.resource,"relativePath":link.proposal.relative,"sourcePath":link.proposal.source,"targetPath":link.proposal.path}),
                            "write-failed",
                            &message,
                        ));
                        let done = processed.fetch_add(1, Ordering::Relaxed) + 1;
                        self.report_writing_monotonic(&profile_id, &progress_id, done, total);
                    } else {
                        remaining_links.push(link);
                    }
                }
                planned_links = remaining_links;
            }
        }

        // Pre-create and verify every unique parent directory once before concurrent writes.
        let mut verified_parents = HashSet::new();
        for (_, item) in &disk_items {
            let Some(parent) = item.proposal.path.parent() else {
                continue;
            };
            if verified_parents.contains(parent) {
                continue;
            }
            if self
                .verify_target_parent(&target_anchor, parent, Some(&mut path_cache), false)
                .is_ok()
                && fs::create_dir_all(parent).is_ok()
            {
                path_cache.clear_missing();
                if self
                    .verify_target_parent(&target_anchor, parent, Some(&mut path_cache), false)
                    .is_ok()
                {
                    verified_parents.insert(parent.to_path_buf());
                }
            }
        }

        // Phase 1: Write all entity files.
        if !disk_items.is_empty() {
            let workers = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
                .clamp(1, 8)
                .min(disk_items.len());
            let cursor = AtomicUsize::new(0);
            type WriteResult = Result<(PathBuf, Value)>;
            let outcomes: std::sync::Mutex<Vec<Option<WriteResult>>> =
                std::sync::Mutex::new((0..disk_items.len()).map(|_| None).collect());
            let profile_ref = &plan.profile;
            let target_anchor_ref = &target_anchor;
            let id_ref = &id;
            let journal_ref = &journal;
            let backup_dir_ref = &backup_dir;
            let verified_ref = &verified_parents;
            let processed_ref = &processed;
            let profile_id_ref = &profile_id;
            let progress_id_ref = &progress_id;
            let items_ref = &disk_items;
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| loop {
                        let slot = cursor.fetch_add(1, Ordering::Relaxed);
                        let Some((index, item)) = items_ref.get(slot) else {
                            break;
                        };
                        let res = self
                            .apply_write_item(
                                profile_ref,
                                target_anchor_ref,
                                item,
                                id_ref,
                                *index,
                                Some(journal_ref),
                                Some(backup_dir_ref),
                                Some(verified_ref),
                            )
                            .map(|(_, path, next)| (path, next));
                        let done = processed_ref.fetch_add(1, Ordering::Relaxed) + 1;
                        self.report_writing_monotonic(profile_id_ref, progress_id_ref, done, total);
                        outcomes.lock().unwrap()[slot] = Some(res);
                    });
                }
            });
            for ((_, item), result) in disk_items
                .into_iter()
                .zip(outcomes.into_inner().unwrap().into_iter().flatten())
            {
                match result {
                    Ok((path, next)) => {
                        manifest_index.set_target(&mut plan.manifest, &path, next)?;
                        written += 1;
                    }
                    Err(e) => {
                        write_failed = true;
                        failed_write_identities.insert(target_identity(&item.proposal.path));
                        let message = if plan.removals.is_empty() {
                            e
                        } else {
                            format!("{e}；已保留旧同步文件，写入完成后重试清理")
                        };
                        issues.push(issue(&json!({"resource":item.proposal.resource,"relativePath":item.proposal.relative,"sourcePath":item.proposal.source,"targetPath":item.proposal.path}),"write-failed",&message));
                    }
                }
            }
        }

        // Phase 2 & 3: Create / update single-source Skill directory links after entity files land.
        for link in planned_links {
            let outcome = self.apply_link_item(
                &plan.profile,
                &target_anchor,
                &link,
                &id,
                auto_mode,
                &journal,
                &backup_dir,
                &mut manifest_index,
                &mut plan.manifest,
                &mut path_cache,
                &failed_write_identities,
                &mut journal_seq,
            );
            match outcome {
                Ok(LinkOutcome::Adopted) => adopted += 1,
                Ok(LinkOutcome::Linked | LinkOutcome::FallbackCopied) => written += 1,
                Err((code, msg)) => {
                    write_failed = true;
                    issues.push(issue(
                        &json!({"resource":link.proposal.resource,"relativePath":link.proposal.relative,"sourcePath":link.proposal.source,"targetPath":link.proposal.path}),
                        code,
                        &msg,
                    ));
                }
            }
            let done = processed.fetch_add(1, Ordering::Relaxed) + 1;
            self.report_writing_monotonic(&profile_id, &progress_id, done, total);
        }

        // Phase 4: Execute removals (skill directory links first, then entity files).
        let mut disk_link_removals: Vec<(usize, Value)> = Vec::new();
        let mut disk_file_removals: Vec<(usize, Value)> = Vec::new();
        for removal in plan.removals.clone().into_iter().filter(|_| !write_failed) {
            let seq = journal_seq;
            journal_seq += 1;
            if removal["metadataOnly"] == true {
                let result: Result<()> = (|| {
                    let resource = text(&removal, "resource");
                    let relative = text(&removal, "relativePath");
                    let raw_target = text(&removal, "targetPath");
                    if !owned_relative(resource, relative) {
                        return Err("同步操作不属于本产品管理的字段或路径".into());
                    }
                    let path = PathBuf::from(raw_target);
                    if path != target_anchor.root.join(relative) {
                        return Err("同步目标与操作记录不一致".into());
                    }
                    journal.append(
                        seq,
                        json!({"action":"forget","resource":removal["resource"],"relativePath":removal["relativePath"],"targetPath":path}),
                    )?;
                    manifest_index.retire_target(
                        &mut plan.manifest,
                        &path,
                        &plan.profile["id"],
                        &removal["resource"],
                    )?;
                    Ok(())
                })();
                match result {
                    Ok(()) => forgotten += 1,
                    Err(e) => issues.push(issue(&removal, "remove-failed", &e)),
                }
                let done = processed.fetch_add(1, Ordering::Relaxed) + 1;
                self.report_writing_monotonic(&profile_id, &progress_id, done, total);
            } else if is_skill_package_dir(
                text(&removal, "resource"),
                text(&removal, "relativePath"),
            ) {
                disk_link_removals.push((seq, removal));
            } else {
                disk_file_removals.push((seq, removal));
            }
        }
        let mut removed_paths: Vec<PathBuf> = Vec::new();
        for batch in [disk_link_removals, disk_file_removals] {
            if batch.is_empty() {
                continue;
            }
            let mut verified_removal_parents = verified_parents.clone();
            for (_, removal) in &batch {
                let path = Path::new(text(removal, "targetPath"));
                let Some(parent) = path.parent() else {
                    continue;
                };
                if verified_removal_parents.contains(parent) {
                    continue;
                }
                if self
                    .verify_target_parent(&target_anchor, parent, Some(&mut path_cache), false)
                    .is_ok()
                {
                    verified_removal_parents.insert(parent.to_path_buf());
                }
            }
            let workers = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
                .clamp(1, 8)
                .min(batch.len());
            let cursor = AtomicUsize::new(0);
            type RemovalResult = Result<(PathBuf, bool)>;
            let outcomes: std::sync::Mutex<Vec<Option<RemovalResult>>> =
                std::sync::Mutex::new((0..batch.len()).map(|_| None).collect());
            let target_anchor_ref = &target_anchor;
            let id_ref = &id;
            let journal_ref = &journal;
            let backup_dir_ref = &backup_dir;
            let verified_ref = &verified_removal_parents;
            let processed_ref = &processed;
            let profile_id_ref = &profile_id;
            let progress_id_ref = &progress_id;
            let removals_ref = &batch;
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| loop {
                        let slot = cursor.fetch_add(1, Ordering::Relaxed);
                        let Some((idx, removal)) = removals_ref.get(slot) else {
                            break;
                        };
                        let res = self.apply_removal_item(
                            target_anchor_ref,
                            removal,
                            id_ref,
                            *idx,
                            journal_ref,
                            backup_dir_ref,
                            verified_ref,
                        );
                        let done = processed_ref.fetch_add(1, Ordering::Relaxed) + 1;
                        self.report_writing_monotonic(profile_id_ref, progress_id_ref, done, total);
                        outcomes.lock().unwrap()[slot] = Some(res);
                    });
                }
            });
            for ((_, removal), result) in batch
                .into_iter()
                .zip(outcomes.into_inner().unwrap().into_iter().flatten())
            {
                match result {
                    Ok((path, did_remove)) => {
                        manifest_index.retire_target(
                            &mut plan.manifest,
                            &path,
                            &plan.profile["id"],
                            &removal["resource"],
                        )?;
                        if did_remove {
                            removed += 1;
                            removed_paths.push(path);
                        } else {
                            forgotten += 1;
                        }
                    }
                    Err(e) => issues.push(issue(&removal, "remove-failed", &e)),
                }
            }
        }
        for path in &removed_paths {
            prune_empty_managed_ancestors(&target_anchor.root, path);
        }
        journal.sync()?;
        drop(journal);
        // A failed manifest save deliberately leaves the durable recovery pointer.
        self.manifest_save(&before, &plan.manifest)?;
        self.finish_operation(&id)?;
        let completed = written + removed + adopted + forgotten;
        let final_processed = processed.load(Ordering::Relaxed);
        self.report_progress(
            "checking",
            &profile_id,
            &progress_id,
            final_processed,
            total,
        );
        let preview = self.build_plan(&input)?.preview;
        Ok(
            json!({"status":if issues.is_empty(){"completed"}else if completed>0{"partial"}else{"failed"},"written":written,"removed":removed,"forgotten":forgotten,"adopted":adopted,"failed":issues.len(),"completed":completed,"issues":issues,"preview":preview}),
        )
    }
    pub async fn run(&self, input: Value) -> Result<Value> {
        let _guard = self.op_lock.write().await;
        let profile_hint = input["profileId"].as_str().unwrap_or("").to_owned();
        let auto_mode = input["auto"] == true;
        let this = self.clone();
        let result = tokio::task::spawn_blocking(move || this.run_blocking(input))
            .await
            .map_err(|_| "同步任务失败".to_owned())?;
        self.progress.lock().unwrap()["phase"] =
            json!(if result.is_ok() { "done" } else { "failed" });
        match &result {
            Ok(outcome) => {
                let failed = outcome["failed"].as_u64().unwrap_or(0);
                let status = text(outcome, "status");
                if failed > 0 || status == "failed" {
                    let sample_issues: Vec<Value> = outcome["issues"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .take(10)
                        .map(|item| {
                            json!({
                                "code": item["code"],
                                "relativePath": item["relativePath"],
                                "message": item["message"],
                            })
                        })
                        .collect();
                    self.record_diagnostic(
                        if auto_mode {
                            "auto-run-issues"
                        } else {
                            "run-issues"
                        },
                        "warn",
                        &format!("配置同步存在 {failed} 项未完成"),
                        json!({
                            "profileId": profile_hint,
                            "auto": auto_mode,
                            "status": status,
                            "completed": outcome["completed"],
                            "failed": failed,
                            "issues": sample_issues,
                        }),
                    );
                }
            }
            Err(error) => {
                self.record_diagnostic(
                    if auto_mode {
                        "auto-run-failed"
                    } else {
                        "run-failed"
                    },
                    "error",
                    error,
                    json!({ "profileId": profile_hint, "auto": auto_mode }),
                );
            }
        }
        result
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    fn obstacle_fixture() -> (Sync, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "xwx-sync-object-{}-{:016x}",
            std::process::id(),
            nonce().unwrap()
        ));
        fs::create_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let sync = Sync::new(root.clone(), true);
        let source = root.join("source");
        let target = root.join("target");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&target).unwrap();
        fs::write(source.join("CLAUDE.md"), "source instruction\n").unwrap();
        sync.persist_config(
            &json!({"version":5,"activeProfileId":"objects","profiles":[{
            "id":"objects","name":"Objects","sources":[source],"target":target,
            "targets":{"claude":true,"codex":false}}]}),
        )
        .unwrap();
        (sync, source, target)
    }

    fn agent_model(target: &Path) -> Option<String> {
        let text = fs::read_to_string(target.join(".codex/agents/reviewer.toml")).ok()?;
        let doc = text.parse::<DocumentMut>().unwrap();
        doc.get("model").and_then(|v| v.as_str()).map(str::to_owned)
    }

    #[tokio::test]
    async fn saved_model_mapping_drives_preview_and_written_agents_until_restored() {
        let (sync, source, target) = obstacle_fixture();
        fs::create_dir_all(source.join(".claude/agents")).unwrap();
        fs::write(
            source.join(".claude/agents/reviewer.md"),
            "---\nname: reviewer\ndescription: Review\nmodel: claude-opus-4-7\n---\nReview.\n",
        )
        .unwrap();
        let mut config = sync.read_config().unwrap();
        config["profiles"][0]["targets"]["codex"] = json!(true);
        config["modelMapping"] = json!({"defaultReasoningEffort":"low","rules":[{"source":"claude-*","target":"custom-model"}]});
        let saved = sync.save(config.clone()).await.unwrap();
        assert_eq!(saved["modelMapping"]["rules"][0]["target"], "custom-model");
        assert!(saved["defaultModelMapping"]["rules"].is_array());
        sync.run(json!({})).await.unwrap();
        assert_eq!(agent_model(&target).as_deref(), Some("custom-model"));
        let text = fs::read_to_string(target.join(".codex/agents/reviewer.toml")).unwrap();
        assert!(text.contains("model_reasoning_effort = \"low\""));
        // The settings response may be posted back unchanged; defaults stay implicit.
        let mut restored = saved;
        restored.as_object_mut().unwrap().remove("modelMapping");
        let restored = sync.save(restored).await.unwrap();
        assert!(sync.read_config().unwrap().get("modelMapping").is_none());
        assert!(restored.get("modelMapping").is_none());
        let preview = sync.preview(json!({})).await.unwrap();
        assert_eq!(preview["update"], 1);
        sync.run(json!({})).await.unwrap();
        assert_eq!(agent_model(&target).as_deref(), Some("gpt-6.1-sol"));
    }

    #[tokio::test]
    async fn sync_plan_reuses_live_codex_catalog_and_models_dev_reasoning_levels() {
        let (sync, source, target) = obstacle_fixture();
        fs::create_dir_all(source.join(".claude/agents")).unwrap();
        let codex_home = Pilot::codex_home_for(&sync.root, true);
        fs::create_dir_all(&codex_home).unwrap();
        fs::write(
            codex_home.join(crate::edition::config::CATALOG_FILE),
            json!({
                "models": [
                    {
                        "slug": "live-two-tier",
                        "visibility": "list",
                        "supported_reasoning_levels": [
                            {"effort": "low", "description": "low"},
                            {"effort": "high", "description": "high"}
                        ]
                    },
                    {
                        "slug": "live-no-reasoning",
                        "visibility": "list",
                        "supported_reasoning_levels": []
                    }
                ]
            })
            .to_string(),
        )
        .unwrap();

        for (name, model, effort) in [
            ("sol-max", "opus", "max"),
            ("gem-xhigh", "gemini-3.1-pro-preview", "xhigh"),
            ("live-clamped", "live-two-tier", "xhigh"),
            ("live-none", "live-no-reasoning", "high"),
        ] {
            fs::write(
                source.join(format!(".claude/agents/{name}.md")),
                format!(
                    "---\nname: {name}\ndescription: Test\nmodel: {model}\neffort: {effort}\n---\nDo.\n"
                ),
            )
            .unwrap();
        }

        let mut config = sync.read_config().unwrap();
        config["profiles"][0]["targets"]["codex"] = json!(true);
        config["modelMapping"] = json!({
            "defaultReasoningEffort": "high",
            "rules": [
                {"source": "opus", "target": "gpt-6.1-sol"},
                {"source": "gemini-3.1-pro-preview", "target": "gemini-3.1-pro-preview"},
                {"source": "live-two-tier", "target": "live-two-tier"},
                {"source": "live-no-reasoning", "target": "live-no-reasoning"}
            ]
        });
        sync.save(config).await.unwrap();
        sync.run(json!({})).await.unwrap();

        let effort_on_disk = |name: &str| -> Option<String> {
            let text =
                fs::read_to_string(target.join(format!(".codex/agents/{name}.toml"))).ok()?;
            let doc = text.parse::<DocumentMut>().unwrap();
            doc.get("model_reasoning_effort")
                .and_then(|v| v.as_str())
                .map(str::to_owned)
        };

        // gpt-6.1-sol comes from bundled models.dev and natively supports max.
        assert_eq!(effort_on_disk("sol-max").as_deref(), Some("max"));
        // gemini-3.1-pro-preview reuses gemini_outbound::thinking_levels [low, medium, high] -> xhigh clamps to high.
        assert_eq!(effort_on_disk("gem-xhigh").as_deref(), Some("high"));
        // live-two-tier comes from live Codex catalog [low, high] -> xhigh clamps to high.
        assert_eq!(effort_on_disk("live-clamped").as_deref(), Some("high"));
        // live-no-reasoning explicitly advertises [] -> effort omitted.
        assert_eq!(effort_on_disk("live-none"), None);

        fs::remove_dir_all(&sync.root).unwrap();
    }

    async fn next_event(received: &mut tokio::sync::mpsc::UnboundedReceiver<Value>) -> Value {
        tokio::time::timeout(std::time::Duration::from_secs(10), received.recv())
            .await
            .expect("auto sync event")
            .unwrap()
    }

    #[tokio::test]
    async fn auto_sync_recognizes_kiro_as_the_only_target() {
        let (sync, source, target) = obstacle_fixture();
        let instruction = source.join("X3AGENTS.md");
        fs::write(&instruction, "Kiro instructions\n").unwrap();
        let mut config = sync.read_config().unwrap();
        config["profiles"][0]["targets"] = json!({"claude":false,"codex":false,"kiro":true});
        sync.save(config).await.unwrap();
        let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
        sync.start_auto_sync(Arc::new(move |event| {
            let _ = events.send(event);
        }));
        assert_eq!(next_event(&mut received).await["result"]["written"], 1);
        assert_eq!(
            fs::read_to_string(target.join("AGENTS.md")).unwrap(),
            "Kiro instructions\n"
        );
        fs::write(instruction, "Updated Kiro instructions\n").unwrap();
        assert_eq!(next_event(&mut received).await["result"]["written"], 1);
        assert_eq!(
            fs::read_to_string(target.join("AGENTS.md")).unwrap(),
            "Updated Kiro instructions\n"
        );
        fs::remove_dir_all(&sync.root).unwrap();
    }

    #[tokio::test]
    async fn auto_sync_runs_after_a_source_change_and_respects_the_switch() {
        let (sync, source, target) = obstacle_fixture();
        let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
        sync.start_auto_sync(Arc::new(move |event| {
            let _ = events.send(event);
        }));
        // Existing differences sync once after start, without a later edit.
        let event = next_event(&mut received).await;
        assert_eq!(event["result"]["completed"], 1);
        assert_eq!(
            fs::read_to_string(target.join("CLAUDE.md")).unwrap(),
            "source instruction\n"
        );
        fs::write(source.join("CLAUDE.md"), "changed instruction\n").unwrap();
        let event = next_event(&mut received).await;
        assert_eq!(event["profileId"], "objects");
        assert_eq!(event["result"]["status"], "completed");
        assert_eq!(
            fs::read_to_string(target.join("CLAUDE.md")).unwrap(),
            "changed instruction\n"
        );
        let mut config = sync.read_config().unwrap();
        config["autoSync"] = json!(false);
        sync.save(config.clone()).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
        fs::write(source.join("CLAUDE.md"), "not synced\n").unwrap();
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(6), received.recv())
                .await
                .is_err()
        );
        assert_eq!(
            fs::read_to_string(target.join("CLAUDE.md")).unwrap(),
            "changed instruction\n"
        );
        // Turning the switch back on syncs the pending difference at once.
        config["autoSync"] = json!(true);
        sync.save(config).await.unwrap();
        let event = next_event(&mut received).await;
        assert_eq!(event["result"]["completed"], 1);
        assert_eq!(
            fs::read_to_string(target.join("CLAUDE.md")).unwrap(),
            "not synced\n"
        );
    }
    #[test]
    fn automatic_handling_preserves_a_nonempty_directory_and_is_repeatable() {
        let (sync, source, target) = obstacle_fixture();
        let path = target.join("CLAUDE.md");
        fs::create_dir(&path).unwrap();
        fs::create_dir(path.join("nested")).unwrap();
        fs::write(path.join("nested/user.txt"), "keep user bytes").unwrap();
        let mut config = sync.read_config().unwrap();
        config["profiles"][0]["targets"]["codex"] = json!(true);
        sync.persist_config(&config).unwrap();
        fs::write(source.join("AGENTS.md"), "codex instruction\n").unwrap();
        fs::write(target.join("AGENTS.md"), "local instruction").unwrap();
        let preview = sync.build_plan(&json!({})).unwrap().preview;
        assert_eq!(preview["resolvable"], 1);
        assert_eq!(preview["blocked"], 0);
        assert_eq!(preview["conflicts"], 0);
        assert!(preview["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["resolvable"] == true));
        let armed = sync.build_plan(&json!({})).unwrap().preview;
        assert_eq!(armed["blocked"], 0);
        assert_eq!(armed["update"], 2);
        assert_eq!(armed["conflicts"], 0);
        assert_eq!(armed["resolvable"], 1);
        assert!(armed["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["kind"] == "update"));
        assert!(path.is_dir(), "preview must never move the object");
        let result = sync.run_blocking(json!({})).unwrap();
        assert_eq!(result["status"], "completed");
        assert_eq!(result["written"], 2);
        assert_eq!(
            fs::read(&path).unwrap(),
            fs::read(source.join("CLAUDE.md")).unwrap()
        );
        let backup = fs::read_dir(target.join(".xwxdeck-conflicts"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            fs::read(backup.join("original/nested/user.txt")).unwrap(),
            b"keep user bytes"
        );
        assert_eq!(sync.run_blocking(json!({})).unwrap()["written"], 0);
        fs::remove_dir_all(&sync.root).unwrap();
    }

    #[test]
    fn copying_uses_the_current_run_snapshot_and_backs_up_the_actual_target() {
        let (sync, source, target) = obstacle_fixture();
        let path = target.join("CLAUDE.md");
        fs::create_dir(&path).unwrap();
        let mut plan = sync.build_plan(&json!({})).unwrap();
        let item = plan.items[0].clone();
        let id = sync.start_operation(&plan.profile).unwrap();
        fs::write(source.join("CLAUDE.md"), "newer source").unwrap();
        sync.apply_write(&mut plan, &item, &id, 0).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"source instruction\n");
        sync.finish_operation(&id).unwrap();
        sync.run_blocking(json!({})).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"newer source");
        fs::write(source.join("CLAUDE.md"), "latest source").unwrap();
        let mut plan = sync.build_plan(&json!({})).unwrap();
        let item = plan.items[0].clone();
        let id = sync.start_operation(&plan.profile).unwrap();
        fs::write(&path, "external replacement").unwrap();
        let backup = sync.apply_write(&mut plan, &item, &id, 0).unwrap().unwrap();
        assert_eq!(fs::read(&backup).unwrap(), b"external replacement");
        assert_eq!(fs::read(&path).unwrap(), b"latest source");
        fs::remove_dir_all(&sync.root).unwrap();
    }

    #[test]
    fn generated_policy_merges_the_actual_target_instead_of_a_stale_preview() {
        let (sync, source, target) = obstacle_fixture();
        let skill = source.join("skills/review");
        fs::create_dir_all(&skill).unwrap();
        fs::write(
            skill.join("SKILL.md"),
            "---\nname: review\ndescription: Test\ndisable-model-invocation: true\n---\nReview\n",
        )
        .unwrap();
        let mut config = sync.read_config().unwrap();
        config["profiles"][0]["targets"]["codex"] = json!(true);
        sync.persist_config(&config).unwrap();
        let mut plan = sync.build_plan(&json!({})).unwrap();
        let item = plan
            .items
            .iter()
            .find(|item| item.proposal.policy_merge)
            .unwrap()
            .clone();
        let path = target.join(".agents/skills/review/agents/openai.yaml");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let external = b"interface:\n  display_name: Added after preview\npolicy:\n  allow_implicit_invocation: true # choice\n";
        fs::write(&path, external).unwrap();
        let id = sync.start_operation(&plan.profile).unwrap();
        let copy = sync.apply_write(&mut plan, &item, &id, 0).unwrap().unwrap();
        assert_eq!(fs::read(copy).unwrap(), external);
        let written = fs::read_to_string(&path).unwrap();
        assert!(written.contains("display_name: Added after preview"));
        assert!(written.contains("allow_implicit_invocation: false # choice"));
        fs::remove_dir_all(&sync.root).unwrap();
    }

    #[test]
    fn two_profiles_keep_independent_path_claims_through_updates_and_deletions() {
        let (sync, source, target) = obstacle_fixture();
        let second = sync.root.join("second-source");
        fs::create_dir(&second).unwrap();
        fs::write(second.join("CLAUDE.md"), "second source\n").unwrap();
        let mut config = sync.read_config().unwrap();
        let mut other = config["profiles"][0].clone();
        other["id"] = json!("second");
        other["sources"] = json!([second]);
        config["profiles"].as_array_mut().unwrap().push(other);
        sync.persist_config(&config).unwrap();
        sync.run_blocking(json!({"profileId":"objects"})).unwrap();
        sync.run_blocking(json!({"profileId":"second"})).unwrap();
        assert_eq!(
            sync.manifest_raw().unwrap()["entries"]
                .as_object()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            sync.run_blocking(json!({"profileId":"second"})).unwrap()["completed"],
            0
        );
        fs::remove_file(source.join("CLAUDE.md")).unwrap();
        let result = sync.run_blocking(json!({"profileId":"objects"})).unwrap();
        assert_eq!(result["removed"], 0);
        assert_eq!(result["forgotten"], 1);
        assert_eq!(
            fs::read(target.join("CLAUDE.md")).unwrap(),
            b"second source\n"
        );
        assert_eq!(
            sync.run_blocking(json!({"profileId":"second"})).unwrap()["completed"],
            0
        );
        fs::remove_file(second.join("CLAUDE.md")).unwrap();
        assert_eq!(
            sync.run_blocking(json!({"profileId":"second"})).unwrap()["removed"],
            1
        );
        assert!(!target.join("CLAUDE.md").exists());
        fs::remove_dir_all(&sync.root).unwrap();
    }

    #[test]
    fn shared_generated_policy_restores_the_original_after_the_last_source_is_removed() {
        let (sync, source, target) = obstacle_fixture();
        let second = sync.root.join("second-source");
        for root in [&source, &second] {
            let skill = root.join("skills/review");
            fs::create_dir_all(&skill).unwrap();
            fs::write(skill.join("SKILL.md"), "---\nname: review\ndescription: Test\ndisable-model-invocation: true\n---\nReview\n").unwrap();
        }
        let policy = target.join(".agents/skills/review/agents/openai.yaml");
        fs::create_dir_all(policy.parent().unwrap()).unwrap();
        fs::write(&policy, "interface:\n  display_name: Original\npolicy:\n  allow_implicit_invocation: true # explicit\n").unwrap();
        let mut config = sync.read_config().unwrap();
        config["profiles"][0]["targets"] = json!({"claude":false,"codex":true});
        let mut other = config["profiles"][0].clone();
        other["id"] = json!("second");
        other["sources"] = json!([second]);
        config["profiles"].as_array_mut().unwrap().push(other);
        sync.persist_config(&config).unwrap();
        for id in ["objects", "second"] {
            assert_eq!(
                sync.run_blocking(json!({"profileId":id})).unwrap()["failed"],
                0
            );
        }
        fs::write(
            &policy,
            fs::read_to_string(&policy)
                .unwrap()
                .replace("Original", "Later choice"),
        )
        .unwrap();
        fs::remove_dir_all(source.join("skills/review")).unwrap();
        sync.run_blocking(json!({"profileId":"objects"})).unwrap();
        assert!(fs::read_to_string(&policy)
            .unwrap()
            .contains("allow_implicit_invocation: false"));
        fs::remove_dir_all(second.join("skills/review")).unwrap();
        let result = sync.run_blocking(json!({"profileId":"second"})).unwrap();
        assert_eq!(result["failed"], 0);
        let restored = fs::read_to_string(&policy).unwrap();
        assert!(restored.contains("display_name: Later choice"));
        assert!(restored.contains("allow_implicit_invocation: true # explicit"));
        fs::remove_dir_all(&sync.root).unwrap();
    }

    #[test]
    fn failed_object_backup_does_not_block_other_items_and_can_be_retried() {
        let (sync, source, target) = obstacle_fixture();
        let path = target.join("CLAUDE.md");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("user.txt"), "keep original").unwrap();
        fs::write(target.join(".xwxdeck-conflicts"), "existing user file").unwrap();
        let skill = source.join("skills/simple");
        fs::create_dir_all(&skill).unwrap();
        fs::write(
            skill.join("SKILL.md"),
            "---\nname: simple\ndescription: Test\n---\nReview\n",
        )
        .unwrap();
        let result = sync.run_blocking(json!({})).unwrap();
        assert_eq!(result["status"], "partial");
        assert_eq!(result["written"], 1);
        assert_eq!(result["failed"], 1);
        let progress = sync.progress();
        assert_eq!(progress["phase"], "checking");
        assert_eq!(progress["completed"], 2);
        assert_eq!(progress["total"], 2);
        assert!(progress.get("entries").is_none());
        assert_eq!(fs::read(path.join("user.txt")).unwrap(), b"keep original");
        assert_eq!(
            fs::read(target.join(".xwxdeck-conflicts")).unwrap(),
            b"existing user file"
        );
        fs::remove_file(target.join(".xwxdeck-conflicts")).unwrap();
        let retry = sync.run_blocking(json!({})).unwrap();
        assert_eq!(retry["status"], "completed");
        assert_eq!(retry["written"], 1);
        let progress = sync.progress();
        assert_eq!(progress["completed"], 1);
        assert_eq!(progress["total"], 1);
        assert_eq!(fs::read(&path).unwrap(), b"source instruction\n");
        fs::remove_dir_all(&sync.root).unwrap();
    }

    #[test]
    fn automatic_handling_preserves_invalid_sources_and_parent_link_boundaries() {
        let (sync, source, target) = obstacle_fixture();
        let agents = source.join("agents");
        fs::create_dir(&agents).unwrap();
        let invalid = agents.join("invalid.agent.md");
        let bytes = b"---\nname: [\n---\nInvalid source\n";
        fs::write(&invalid, bytes).unwrap();
        let result = sync.run_blocking(json!({})).unwrap();
        assert_eq!(result["status"], "partial");
        assert!(result["preview"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["reasonCode"] == "invalid-source" && entry["resolvable"] == false));
        assert_eq!(fs::read(invalid).unwrap(), bytes);
        let external = sync.root.join("external");
        fs::create_dir(&external).unwrap();
        let parent = target.join(".claude");
        #[cfg(windows)]
        make_junction(&external, &parent);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&external, &parent).unwrap();
        let skill = source.join("skills/simple");
        fs::create_dir_all(&skill).unwrap();
        fs::write(
            skill.join("SKILL.md"),
            "---\nname: simple\ndescription: Test\n---\nReview\n",
        )
        .unwrap();
        // Preview must succeed and identify the parent symlink without traversing it.
        let plan = sync.build_plan(&json!({})).unwrap();
        assert_eq!(plan.preview["ready"], true);
        assert!(plan.preview["resolvable"].as_u64().unwrap() >= 1);
        assert!(plan.preview["parentObstacles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["relativePath"] == ".claude" && item["isLink"] == true));
        // Background auto-sync never silently displaces a parent directory symlink.
        let auto_run = sync.run_blocking(json!({"auto": true})).unwrap();
        assert!(auto_run["failed"].as_u64().unwrap() >= 1);
        assert_eq!(fs::read_dir(&external).unwrap().count(), 0);
        // Explicit automatic handling moves only the link itself into .xwxdeck-conflicts and never writes to external.
        let manual_run = sync.run_blocking(json!({})).unwrap();
        assert_eq!(manual_run["status"], "partial"); // invalid-source remains blocked
        assert_eq!(fs::read_dir(&external).unwrap().count(), 0);
        assert!(target.join(".claude/skills/simple/SKILL.md").is_file());
        assert!(!fs::symlink_metadata(&parent)
            .unwrap()
            .file_type()
            .is_symlink());
        let backups: Vec<_> = fs::read_dir(target.join(".xwxdeck-conflicts"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(backups.len(), 1);
        assert!(fs::read_link(backups[0].join("original")).is_ok());
        // Clean link before removing fixture root.
        #[cfg(windows)]
        fs::remove_dir(backups[0].join("original")).unwrap();
        #[cfg(unix)]
        fs::remove_file(backups[0].join("original")).unwrap();
        fs::remove_dir_all(&sync.root).unwrap();
    }

    #[test]
    fn parent_skills_link_pointing_to_source_archives_link_without_touching_source() {
        let (sync, source, target) = obstacle_fixture();
        let skill_dir = source.join("skills/review");
        fs::create_dir_all(&skill_dir).unwrap();
        let skill_body = "---\nname: review\ndescription: Review code\n---\nKeep source intact\n";
        fs::write(skill_dir.join("SKILL.md"), skill_body).unwrap();
        fs::write(skill_dir.join("notes.txt"), "source-bytes").unwrap();
        fs::create_dir_all(target.join(".claude")).unwrap();
        let skills_link = target.join(".claude/skills");
        #[cfg(windows)]
        make_junction(&source.join("skills"), &skills_link);
        #[cfg(unix)]
        std::os::unix::fs::symlink(source.join("skills"), &skills_link).unwrap();

        let plan = sync.build_plan(&json!({})).unwrap();
        assert_eq!(plan.preview["ready"], true);
        assert!(plan.preview["resolvable"].as_u64().unwrap() >= 2);
        assert!(plan.preview["parentObstacles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["relativePath"] == ".claude/skills"));

        let run = sync.run_blocking(json!({})).unwrap();
        assert_eq!(run["status"], "completed");
        assert_eq!(run["failed"], 0);
        assert_eq!(
            fs::read_to_string(target.join(".claude/skills/review/SKILL.md")).unwrap(),
            skill_body
        );
        assert_eq!(
            fs::read_to_string(source.join("skills/review/notes.txt")).unwrap(),
            "source-bytes"
        );
        assert_eq!(
            fs::read_to_string(target.join(".claude/skills/review/notes.txt")).unwrap(),
            "source-bytes"
        );
        assert_eq!(sync.run_blocking(json!({})).unwrap()["written"], 0);

        for entry in fs::read_dir(target.join(".xwxdeck-conflicts")).unwrap() {
            let original = entry.unwrap().path().join("original");
            #[cfg(windows)]
            let _ = fs::remove_dir(&original);
            #[cfg(unix)]
            let _ = fs::remove_file(&original);
        }
        fs::remove_dir_all(&sync.root).unwrap();
    }

    #[test]
    fn removals_behind_symlinked_parent_never_delete_external_files() {
        let (sync, source, target) = obstacle_fixture();
        let skill_dir = source.join("skills/ephemeral");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: ephemeral\ndescription: Temp skill\n---\nBody\n",
        )
        .unwrap();
        assert_eq!(sync.run_blocking(json!({})).unwrap()["status"], "completed");
        assert!(target.join(".claude/skills/ephemeral/SKILL.md").is_file());

        // Replace target/.claude/skills with a link to an external folder holding a same-named file,
        // and remove the skill from source. Removal must retire only manifest records and leave external intact.
        let external = sync.root.join("external-skills");
        fs::create_dir_all(external.join("ephemeral")).unwrap();
        fs::write(
            external.join("ephemeral/SKILL.md"),
            "precious external file",
        )
        .unwrap();
        fs::remove_dir_all(target.join(".claude/skills")).unwrap();
        #[cfg(windows)]
        make_junction(&external, &target.join(".claude/skills"));
        #[cfg(unix)]
        std::os::unix::fs::symlink(&external, target.join(".claude/skills")).unwrap();
        fs::remove_dir_all(&skill_dir).unwrap();

        let run = sync.run_blocking(json!({})).unwrap();
        assert_eq!(run["status"], "completed");
        assert_eq!(run["forgotten"].as_u64().unwrap(), 1);
        assert_eq!(run["removed"].as_u64().unwrap(), 0);
        assert_eq!(
            fs::read_to_string(external.join("ephemeral/SKILL.md")).unwrap(),
            "precious external file"
        );
        #[cfg(windows)]
        fs::remove_dir(target.join(".claude/skills")).unwrap();
        #[cfg(unix)]
        fs::remove_file(target.join(".claude/skills")).unwrap();
        fs::remove_dir_all(&sync.root).unwrap();
    }

    #[tokio::test]
    async fn symlinked_workspace_sources_cycles_overlap_isolation_and_diagnostics() {
        let root = std::env::temp_dir().join(format!(
            "xwx-sync-links-{}-{:016x}",
            std::process::id(),
            nonce().unwrap()
        ));
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(&root).unwrap();
        let diag = app_diagnostics::Log::new(root.join("logs"));
        let sync = Sync::new(root.clone(), true).with_diagnostics(diag.clone());

        let real_source = root.join("real-source");
        let shared_skills = root.join("shared-skills");
        let real_target = root.join("real-target");
        fs::create_dir_all(shared_skills.join("linked-skill")).unwrap();
        fs::create_dir_all(&real_source).unwrap();
        fs::create_dir_all(&real_target).unwrap();
        fs::write(real_source.join("X3CLAUDE.md"), "# Linked root\n").unwrap();
        fs::write(
            shared_skills.join("linked-skill/SKILL.md"),
            "---\nname: linked-skill\ndescription: From linked skills\n---\nHello\n",
        )
        .unwrap();
        // Source/skills -> shared-skills, plus a cyclic symlink inside the skill to verify cycle safety.
        let source_skills_link = real_source.join("skills");
        let cycle_link = shared_skills.join("linked-skill/loop-back");
        let linked_source = root.join("linked-source");
        let linked_target = root.join("linked-target");
        let broken_link = root.join("broken-source");
        #[cfg(windows)]
        {
            make_junction(&shared_skills, &source_skills_link);
            make_junction(&shared_skills.join("linked-skill"), &cycle_link);
            make_junction(&real_source, &linked_source);
            make_junction(&real_target, &linked_target);
            make_junction(&root.join("nonexistent-target"), &broken_link);
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&shared_skills, &source_skills_link).unwrap();
            std::os::unix::fs::symlink(shared_skills.join("linked-skill"), &cycle_link).unwrap();
            std::os::unix::fs::symlink(&real_source, &linked_source).unwrap();
            std::os::unix::fs::symlink(&real_target, &linked_target).unwrap();
            std::os::unix::fs::symlink(root.join("nonexistent-target"), &broken_link).unwrap();
        }

        // Write a config containing both a valid symlinked profile and an unrelated broken profile.
        let raw_config = json!({
            "version": 5,
            "activeProfileId": "valid",
            "profiles": [
                {"id": "broken-other", "name": "Other", "sources": [broken_link], "target": real_target, "targets": {"claude": true, "codex": false}},
                {"id": "valid", "name": "Linked", "sources": [linked_source], "target": linked_target, "targets": {"claude": true, "codex": false}}
            ]
        });
        fs::write(
            sync.path(),
            serde_json::to_string_pretty(&raw_config).unwrap(),
        )
        .unwrap();

        // Preview and run on the valid profile succeed despite the other profile having a broken link,
        // and despite source/target roots and source/skills being junctions with a directory cycle.
        let preview = sync.preview(json!({"profileId": "valid"})).await.unwrap();
        assert_eq!(preview["ready"], true);
        assert!(preview["add"].as_u64().unwrap() >= 2);
        let run = sync.run(json!({"profileId": "valid"})).await.unwrap();
        assert_eq!(run["status"], "completed");
        assert_eq!(
            fs::read_to_string(real_target.join("CLAUDE.md")).unwrap(),
            "# Linked root\n"
        );
        assert!(real_target
            .join(".claude/skills/linked-skill/SKILL.md")
            .is_file());

        // Broken symlink profile reports exact offending path and records an in-memory diagnostic without writing to disk.
        let broken_err = sync
            .preview(json!({"profileId": "broken-other"}))
            .await
            .unwrap_err();
        assert!(broken_err.contains("符号链接目标不存在"), "{broken_err}");
        assert!(
            broken_err.contains(&broken_link.to_string_lossy().to_string()),
            "{broken_err}"
        );
        assert!(sync
            .recent_diagnostics()
            .iter()
            .any(|evt| evt["category"] == "config-sync" && evt["event"] == "preview-failed"));
        assert!(!root.join("logs/app-diagnostics.jsonl").exists());

        // A source symlink pointing into target/.claude must still be caught as overlapping and persisted to diagnostics.
        let overlap_source = root.join("overlap-source");
        #[cfg(windows)]
        make_junction(&real_target.join(".claude"), &overlap_source);
        #[cfg(unix)]
        std::os::unix::fs::symlink(real_target.join(".claude"), &overlap_source).unwrap();
        let overlap_err = sync
            .save(json!({
                "version": 5,
                "activeProfileId": "overlap",
                "profiles": [
                    {"id": "overlap", "name": "Overlap", "sources": [overlap_source], "target": linked_target, "targets": {"claude": true, "codex": false}}
                ]
            }))
            .await
            .unwrap_err();
        assert!(
            overlap_err.contains("来源目录不能与实际写入目录重叠"),
            "{overlap_err}"
        );
        assert!(diag
            .recent_events(10)
            .iter()
            .any(|evt| evt["category"] == "config-sync" && evt["event"] == "save-failed"));

        for link in [
            &cycle_link,
            &source_skills_link,
            &linked_source,
            &linked_target,
            &broken_link,
            &overlap_source,
        ] {
            #[cfg(windows)]
            let _ = fs::remove_dir(link);
            #[cfg(unix)]
            let _ = fs::remove_file(link);
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn interrupted_object_move_keeps_backup_and_recovery_does_not_replay_writes() {
        let (sync, _, target) = obstacle_fixture();
        let path = target.join("CLAUDE.md");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("user.txt"), "original").unwrap();
        let plan = sync.build_plan(&json!({})).unwrap();
        let item = &plan.items[0];
        let id = sync.start_operation(&plan.profile).unwrap();
        let copy = target.join("interrupted-backup");
        sync.journal(
            &id,
            0,
            json!({"action":"write","resource":"instructions","relativePath":"CLAUDE.md",
            "targetPath":path,"afterHash":digest(&item.proposal.payload.read_bytes().unwrap()),
            "manifestAfter":manifest_entry(&plan.profile,item),"displacedPath":copy}),
        )
        .unwrap();
        // Interruption before moving must also allow a read-only preview.
        sync.build_plan(&json!({})).unwrap();
        assert!(path.is_dir());
        fs::rename(&path, &copy).unwrap();
        let mut manifest = sync.manifest_raw().unwrap();
        sync.recover(&mut manifest, false).unwrap();
        assert!(!path.exists());
        assert!(sync.pointer().unwrap().is_some());
        sync.recover(&mut manifest, true).unwrap();
        assert!(!path.exists(), "recovery never replays source writes");
        assert_eq!(fs::read(copy.join("user.txt")).unwrap(), b"original");
        assert_eq!(sync.run_blocking(json!({})).unwrap()["written"], 1);
        fs::remove_dir_all(&sync.root).unwrap();
    }

    #[test]
    fn automatic_handling_moves_a_leaf_link_without_touching_its_destination() {
        let (sync, _, target) = obstacle_fixture();
        let external = sync.root.join("external");
        fs::create_dir(&external).unwrap();
        fs::write(external.join("user.txt"), "keep linked bytes").unwrap();
        let path = target.join("CLAUDE.md");
        #[cfg(windows)]
        make_junction(&external, &path);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&external, &path).unwrap();
        let result = sync.run_blocking(json!({})).unwrap();
        assert_eq!(result["status"], "completed");
        assert_eq!(fs::read(&path).unwrap(), b"source instruction\n");
        assert_eq!(
            fs::read(external.join("user.txt")).unwrap(),
            b"keep linked bytes"
        );
        let backup = fs::read_dir(target.join(".xwxdeck-conflicts"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(fs::read_link(backup.join("original")).is_ok());
        // Remove only the link before the fixture tree; its destination stays intact.
        #[cfg(windows)]
        fs::remove_dir(backup.join("original")).unwrap();
        #[cfg(unix)]
        fs::remove_file(backup.join("original")).unwrap();
        assert!(external.join("user.txt").is_file());
        fs::remove_dir_all(&sync.root).unwrap();
    }

    #[cfg(windows)]
    fn make_junction(source: &Path, target: &Path) {
        // Fixed mklink arguments and generated fixture paths, no user command text.
        let result = std::process::Command::new("cmd.exe")
            .args(["/c", "mklink", "/J"])
            .arg(target)
            .arg(source)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    #[test]
    fn recovery_snapshot_rejects_later_edits_and_removal_without_touching_bytes() {
        let root = std::env::temp_dir().join(format!(
            "xwx-recovery-snapshot-{}-{:016x}",
            std::process::id(),
            nonce().unwrap()
        ));
        fs::create_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let sync = Sync::new(root.clone(), true);
        let path = root.join("CLAUDE.md");
        fs::write(&path, "before").unwrap();
        let identity = (
            "instructions".into(),
            "CLAUDE.md".into(),
            path.to_string_lossy().into_owned(),
        );
        let anchor = TargetAnchor {
            root: root.clone(),
            canonical: root.clone(),
        };
        let hash = Some(digest(b"before"));
        sync.verify_recovery_target(&anchor, &identity, &path, &hash)
            .unwrap();
        fs::write(&path, "external-newer").unwrap();
        assert!(sync
            .verify_recovery_target(&anchor, &identity, &path, &hash)
            .is_err());
        assert_eq!(fs::read(&path).unwrap(), b"external-newer");
        fs::remove_file(&path).unwrap();
        assert!(sync
            .verify_recovery_target(&anchor, &identity, &path, &hash)
            .is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn antigravity_shares_agents_dir_safely_with_codex_and_isolates_cleanup() {
        let (sync, source, target) = obstacle_fixture();
        let oversized_agents = format!("# Shared rules\n{}\n", "a".repeat(24_100));
        fs::write(source.join("X3AGENTS.md"), &oversized_agents).unwrap();
        fs::create_dir_all(source.join("skills/Review")).unwrap();
        fs::write(
            source.join("skills/Review/SKILL.md"),
            "---\nname: Review\ndescription: Review changes\ndisable-model-invocation: true\nallowed-tools: Read Edit\n---\nUse /Review with $ARGUMENTS[0]. Use Read and Edit.\n",
        )
        .unwrap();
        fs::create_dir_all(source.join(".claude/agents")).unwrap();
        fs::write(
            source.join(".claude/agents/research.md"),
            "---\nname: research\ndescription: Deep code research\ntools: Read, Bash\n---\nInspect files.\n",
        )
        .unwrap();
        fs::write(
            source.join(".claude/agents/lead.md"),
            "---\nname: lead\ndescription: Coordinate\ntools: Agent(research)\n---\nDelegate work.\n",
        )
        .unwrap();
        fs::create_dir_all(source.join(".agents/agents")).unwrap();
        fs::write(
            source.join(".agents/agents/browser.md"),
            "---\nname: browser\ndescription: Native Antigravity browser agent\nsubagent: true\nmainAgent: false\ntools:\n  - read_file\n---\nNative browser prompt.\n",
        )
        .unwrap();

        // 1. Both Codex and Antigravity enabled.
        let mut config = sync.read_config().unwrap();
        config["profiles"][0]["targets"] = json!({"claude":false,"codex":true,"antigravity":true});
        sync.save(config.clone()).await.unwrap();
        let preview = sync.preview(json!({})).await.unwrap();
        assert_eq!(preview["blocked"], 0);
        assert!(preview["warningDetails"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["relativePath"] == "AGENTS.md"
                && item["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|m| m.as_str().unwrap_or("").contains("24,000"))));
        let run = sync.run(json!({})).await.unwrap();
        assert_eq!(run["failed"], 0);
        assert_eq!(
            fs::read_to_string(target.join("AGENTS.md")).unwrap(),
            oversized_agents
        );
        let shared_skill =
            fs::read_to_string(target.join(".agents/skills/review/SKILL.md")).unwrap();
        assert!(shared_skill.contains("<skill-argument-0>"));
        assert!(!shared_skill.contains("exec_command"));
        assert!(!shared_skill.contains("Codex tool bindings"));
        assert!(target
            .join(".agents/skills/review/agents/openai.yaml")
            .is_file());
        assert!(target.join(".codex/agents/research.toml").is_file());
        assert!(target.join(".agents/agents/custom-research.md").is_file());
        assert!(!target.join(".agents/agents/research.md").exists());
        let lead_ag = fs::read_to_string(target.join(".agents/agents/lead.md")).unwrap();
        assert!(lead_ag.contains("research → custom-research"));
        assert!(lead_ag.contains("subagent: true"));
        let native_browser = fs::read_to_string(target.join(".agents/agents/browser.md")).unwrap();
        assert!(native_browser.contains("Native browser prompt."));

        // 2. Disable Codex, keep Antigravity: Codex files & openai.yaml removed, shared files preserved.
        config["profiles"][0]["targets"] = json!({"claude":false,"codex":false,"antigravity":true});
        sync.save(config.clone()).await.unwrap();
        let run = sync.run(json!({})).await.unwrap();
        assert_eq!(run["failed"], 0);
        assert!(!target.join(".codex/agents/research.toml").exists());
        assert!(!target
            .join(".agents/skills/review/agents/openai.yaml")
            .exists());
        assert!(target.join("AGENTS.md").is_file());
        assert!(target.join(".agents/skills/review/SKILL.md").is_file());
        assert!(target.join(".agents/agents/custom-research.md").is_file());

        // 3. Re-enable Codex, disable Antigravity: Antigravity agents removed, shared skill switches back to Codex mode.
        config["profiles"][0]["targets"] = json!({"claude":false,"codex":true,"antigravity":false});
        sync.save(config.clone()).await.unwrap();
        let run = sync.run(json!({})).await.unwrap();
        assert_eq!(run["failed"], 0);
        assert!(!target.join(".agents/agents/custom-research.md").exists());
        assert!(!target.join(".agents/agents/browser.md").exists());
        assert!(target.join("AGENTS.md").is_file());
        assert!(target.join(".codex/agents/research.toml").is_file());
        assert!(target
            .join(".agents/skills/review/agents/openai.yaml")
            .is_file());
        let codex_skill =
            fs::read_to_string(target.join(".agents/skills/review/SKILL.md")).unwrap();
        assert!(codex_skill.contains("exec_command"));
        assert!(codex_skill.contains("__CODEX_SKILL_ARGUMENT_0__"));

        // 4. Disable all targets: cleans up all managed outputs.
        config["profiles"][0]["targets"] =
            json!({"claude":false,"codex":false,"antigravity":false});
        sync.save(config).await.unwrap();
        let run = sync.run(json!({})).await.unwrap();
        assert_eq!(run["failed"], 0);
        assert!(!target.join("AGENTS.md").exists());
        assert!(!target.join(".agents/skills/review/SKILL.md").exists());
        assert!(!target.join(".codex/agents/research.toml").exists());
        fs::remove_dir_all(&sync.root).unwrap();
    }

    #[tokio::test]
    async fn jsonl_journal_recovery_handles_out_of_order_and_truncated_tail_and_save_is_nonblocking(
    ) {
        let (sync, source, target) = obstacle_fixture();
        fs::write(source.join("AGENTS.md"), "second instruction\n").unwrap();
        let config = json!({
            "version": 5,
            "activeProfileId": "objects",
            "profiles": [{
                "id": "objects",
                "name": "Journal Recovery",
                "sources": [source],
                "target": target,
                "targets": {"claude": true, "codex": true}
            }]
        });
        // Verify save() does not block while an operation holds op_lock read guard (e.g. preview).
        {
            let _preview_guard = sync.op_lock.read().await;
            let saved =
                tokio::time::timeout(std::time::Duration::from_secs(2), sync.save(config.clone()))
                    .await
                    .expect("save must not wait on active preview lock")
                    .unwrap();
            assert_eq!(saved["activeProfileId"], "objects");
        }

        // Simulate an interrupted concurrent operation using items.jsonl with out-of-order indices
        // and a partial crash-truncated trailing line.
        let claude_path = target.join("CLAUDE.md");
        let agents_path = target.join("AGENTS.md");
        let reached_bytes = b"reached disk before crash\n";
        fs::write(&claude_path, reached_bytes).unwrap();
        let profile = &config["profiles"][0];
        let id = sync.start_operation(profile).unwrap();
        let journal = sync.open_journal(&id).unwrap();
        // Write index 1 (unreached on disk) before index 0 (reached on disk), like concurrent workers.
        journal
            .append(
                1,
                json!({
                    "action": "write",
                    "resource": "instructions",
                    "relativePath": "AGENTS.md",
                    "targetPath": agents_path,
                    "afterHash": digest(b"never reached disk\n"),
                    "manifestAfter": {
                        "profileId": "objects",
                        "resource": "instructions",
                        "targetPath": agents_path
                    }
                }),
            )
            .unwrap();
        journal
            .append(
                0,
                json!({
                    "action": "write",
                    "resource": "instructions",
                    "relativePath": "CLAUDE.md",
                    "targetPath": claude_path,
                    "afterHash": digest(reached_bytes),
                    "manifestAfter": {
                        "profileId": "objects",
                        "resource": "instructions",
                        "targetPath": claude_path
                    }
                }),
            )
            .unwrap();
        journal.sync().unwrap();
        drop(journal);
        // Append a truncated trailing line without newline to simulate mid-line crash.
        let mut raw = fs::OpenOptions::new()
            .append(true)
            .open(sync.operation_dir(&id).unwrap().join("items.jsonl"))
            .unwrap();
        raw.write_all(br#"{"index":2,"action":"write","broken"#)
            .unwrap();
        drop(raw);

        let mut manifest = sync.manifest_raw().unwrap();
        sync.recover(&mut manifest, true).unwrap();
        let entries = manifest["entries"].as_object().unwrap();
        assert!(
            entries
                .values()
                .any(|e| e["targetPath"] == json!(claude_path)),
            "bytes proven on disk must be adopted into manifest"
        );
        assert!(
            !entries
                .values()
                .any(|e| e["targetPath"] == json!(agents_path)),
            "unreached writes must not be adopted or replayed"
        );
        assert!(!agents_path.exists());
        assert!(!sync.root.join("config-sync-journal/running.json").exists());
        fs::remove_dir_all(&sync.root).unwrap();
    }

    #[tokio::test]
    async fn universal_skills_sync_verbatim_with_single_source_dir_links_and_safe_lifecycle() {
        let (sync, source, target) = obstacle_fixture();
        let skill_dir = source.join("skills/p4-reconcile");
        fs::create_dir_all(skill_dir.join("scripts")).unwrap();
        let skill_bytes = "---\nname: p4-reconcile\ndescription: Standard portable skill\nallowed-tools: Read, Bash\nargument-hint: '<path>'\n---\n\n# P4 Reconcile\n\nKeep original formatting.\n";
        fs::write(skill_dir.join("SKILL.md"), skill_bytes).unwrap();
        fs::write(skill_dir.join("scripts/run.py"), "print('ok')\n").unwrap();

        // Also seed an unrelated external symlink in .claude/skills (like `npx skills add`).
        let external_other = sync.root.join("external-other-skill");
        fs::create_dir_all(&external_other).unwrap();
        fs::write(external_other.join("SKILL.md"), "external skill\n").unwrap();
        fs::create_dir_all(target.join(".claude/skills")).unwrap();
        let external_other_link = target.join(".claude/skills/other-tool");
        super::link::create_dir_link(&external_other_link, &external_other).unwrap();

        // 1. Enable Claude + Codex + Kiro -> entity lives in .agents/skills/p4-reconcile,
        // while .claude/skills/p4-reconcile and .kiro/skills/p4-reconcile are directory links.
        let mut config = sync.read_config().unwrap();
        config["profiles"][0]["targets"] = json!({"claude":true,"codex":true,"kiro":true});
        sync.save(config.clone()).await.unwrap();

        let run1 = sync.run(json!({})).await.unwrap();
        assert_eq!(run1["status"], "completed");
        assert_eq!(run1["failed"], 0);
        let canonical = target.join(".agents/skills/p4-reconcile");
        let claude_link = target.join(".claude/skills/p4-reconcile");
        let kiro_link = target.join(".kiro/skills/p4-reconcile");

        // Verbatim bytes without frontmatter re-serialization.
        assert_eq!(
            fs::read_to_string(canonical.join("SKILL.md")).unwrap(),
            skill_bytes
        );
        assert!(super::link::dir_link_matches(&claude_link, &canonical));
        assert!(super::link::dir_link_matches(&kiro_link, &canonical));
        assert_eq!(
            fs::read_to_string(claude_link.join("SKILL.md")).unwrap(),
            skill_bytes
        );
        assert_eq!(
            fs::read_to_string(kiro_link.join("scripts/run.py")).unwrap(),
            "print('ok')\n"
        );
        // Unrelated external symlink untouched.
        assert!(super::link::dir_link_matches(
            &external_other_link,
            &external_other
        ));
        // Manifest stays compact (only profileId, resource, targetPath).
        let manifest = sync.manifest_raw().unwrap();
        for entry in manifest["entries"].as_object().unwrap().values() {
            let mut keys: Vec<&str> = entry
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            keys.sort_unstable();
            assert_eq!(keys, vec!["profileId", "resource", "targetPath"]);
        }

        // Repeat sync is a complete no-op.
        let repeat = sync.run(json!({})).await.unwrap();
        assert_eq!(repeat["completed"], 0);

        // 2. Updating source SKILL.md only writes the single canonical file; links stay untouched.
        let updated_bytes = skill_bytes.replace("Keep original", "Updated once");
        fs::write(skill_dir.join("SKILL.md"), &updated_bytes).unwrap();
        let update_preview = sync.preview(json!({})).await.unwrap();
        assert_eq!(update_preview["update"], 1);
        let update_run = sync.run(json!({})).await.unwrap();
        assert_eq!(update_run["written"], 1);
        assert_eq!(
            fs::read_to_string(claude_link.join("SKILL.md")).unwrap(),
            updated_bytes
        );

        // 3. Disabling Kiro removes only .kiro/skills/p4-reconcile link, keeping canonical & Claude intact.
        config["profiles"][0]["targets"] = json!({"claude":true,"codex":true,"kiro":false});
        sync.save(config.clone()).await.unwrap();
        let disable_kiro = sync.run(json!({})).await.unwrap();
        assert_eq!(disable_kiro["failed"], 0);
        assert!(fs::symlink_metadata(&kiro_link).is_err());
        assert!(canonical.join("SKILL.md").is_file());
        assert!(super::link::dir_link_matches(&claude_link, &canonical));

        // 4. Disabling Codex while keeping Claude seamlessly transitions Claude from link -> real dir
        // even in auto-sync mode, without creating .xwxdeck-conflicts backups.
        config["profiles"][0]["targets"] = json!({"claude":true,"codex":false,"kiro":false});
        sync.save(config.clone()).await.unwrap();
        let disable_codex = sync.run(json!({"auto": true})).await.unwrap();
        assert_eq!(disable_codex["status"], "completed");
        assert_eq!(disable_codex["failed"], 0);
        assert!(!super::link::is_dir_link(
            &claude_link,
            &fs::symlink_metadata(&claude_link).unwrap()
        ));
        assert_eq!(
            fs::read_to_string(claude_link.join("SKILL.md")).unwrap(),
            updated_bytes
        );
        assert!(!canonical.exists());
        assert!(!target.join(".xwxdeck-conflicts").exists());

        // 5. Re-enabling Codex upgrades the managed physical copy in .claude/skills/p4-reconcile
        // back into a directory link cleanly (also without .xwxdeck-conflicts).
        config["profiles"][0]["targets"] = json!({"claude":true,"codex":true,"kiro":false});
        sync.save(config.clone()).await.unwrap();
        let upgrade = sync.run(json!({"auto": true})).await.unwrap();
        assert_eq!(upgrade["status"], "completed");
        assert_eq!(upgrade["failed"], 0);
        assert!(super::link::dir_link_matches(&claude_link, &canonical));
        assert!(!target.join(".xwxdeck-conflicts").exists());

        // 6. Deleting the skill from source removes link first and entity files, pruning empty dirs.
        fs::remove_dir_all(&skill_dir).unwrap();
        let removed = sync.run(json!({})).await.unwrap();
        assert_eq!(removed["status"], "completed");
        assert_eq!(removed["failed"], 0);
        assert!(fs::symlink_metadata(&claude_link).is_err());
        assert!(!canonical.exists());
        assert!(super::link::dir_link_matches(
            &external_other_link,
            &external_other
        ));

        super::link::remove_dir_link(&external_other_link).unwrap();
        fs::remove_dir_all(&sync.root).unwrap();
    }

    #[tokio::test]
    async fn link_sync_preserves_unmanaged_files_and_external_links_and_recovers_journal() {
        let (sync, source, target) = obstacle_fixture();
        let skill_dir = source.join("skills/helper");
        fs::create_dir_all(&skill_dir).unwrap();
        let skill_bytes = "---\nname: helper\ndescription: Helper skill\n---\nHelper body.\n";
        fs::write(skill_dir.join("SKILL.md"), skill_bytes).unwrap();

        // Place an external symlink at .claude/skills/helper pointing to an external dir.
        let external = sync.root.join("external-helper");
        fs::create_dir_all(&external).unwrap();
        fs::write(external.join("precious.txt"), "do-not-touch").unwrap();
        fs::create_dir_all(target.join(".claude/skills")).unwrap();
        let claude_link = target.join(".claude/skills/helper");
        super::link::create_dir_link(&claude_link, &external).unwrap();

        let mut config = sync.read_config().unwrap();
        config["profiles"][0]["targets"] = json!({"claude":true,"codex":true});
        sync.save(config.clone()).await.unwrap();

        // Auto-sync writes canonical entity but does NOT silently displace unmanaged external link.
        let auto_run = sync.run(json!({"auto": true})).await.unwrap();
        assert!(auto_run["failed"].as_u64().unwrap() >= 1);
        assert!(target.join(".agents/skills/helper/SKILL.md").is_file());
        assert!(super::link::dir_link_matches(&claude_link, &external));

        // Manual run backs up the external link intact into .xwxdeck-conflicts and creates our link.
        let manual_run = sync.run(json!({})).await.unwrap();
        assert_eq!(manual_run["status"], "completed");
        assert!(super::link::dir_link_matches(
            &claude_link,
            &target.join(".agents/skills/helper")
        ));
        assert_eq!(
            fs::read_to_string(external.join("precious.txt")).unwrap(),
            "do-not-touch"
        );
        // Clean archived link before later cleanup.
        for entry in fs::read_dir(target.join(".xwxdeck-conflicts")).unwrap() {
            let orig = entry.unwrap().path().join("original");
            let _ = super::link::remove_dir_link(&orig);
        }
        fs::remove_dir_all(target.join(".xwxdeck-conflicts")).unwrap();

        // Replace managed link with a physical directory containing an unmanaged user file;
        // sync must archive the directory intact before re-linking.
        super::link::remove_dir_link(&claude_link).unwrap();
        fs::create_dir_all(&claude_link).unwrap();
        fs::write(claude_link.join("my-note.txt"), "keep-me").unwrap();
        let relink = sync.run(json!({})).await.unwrap();
        assert_eq!(relink["status"], "completed");
        assert!(super::link::dir_link_matches(
            &claude_link,
            &target.join(".agents/skills/helper")
        ));
        let conflict_backup = fs::read_dir(target.join(".xwxdeck-conflicts"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            fs::read_to_string(conflict_backup.join("original/my-note.txt")).unwrap(),
            "keep-me"
        );

        // Journal recovery for action: "link" adopts a link proven on disk.
        let id = sync.start_operation(&config["profiles"][0]).unwrap();
        let journal = sync.open_journal(&id).unwrap();
        journal
            .append(
                0,
                json!({
                    "action": "link",
                    "resource": "skills",
                    "relativePath": ".claude/skills/helper",
                    "targetPath": claude_link,
                    "linkTarget": target.join(".agents/skills/helper"),
                    "manifestAfter": {
                        "profileId": "objects",
                        "resource": "skills",
                        "targetPath": claude_link
                    }
                }),
            )
            .unwrap();
        journal.sync().unwrap();
        drop(journal);
        let mut manifest = json!({"version":1,"entries":{}});
        sync.recover(&mut manifest, false).unwrap();
        assert!(manifest["entries"]
            .as_object()
            .unwrap()
            .values()
            .any(|e| e["targetPath"] == json!(claude_link)));
        sync.finish_operation(&id).unwrap();

        super::link::remove_dir_link(&claude_link).unwrap();
        fs::remove_dir_all(&sync.root).unwrap();
    }
}
