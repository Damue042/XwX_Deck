//! Mutations keep durable journals and byte backups or intact displaced objects.
//! Recovery adopts only bytes proven to have reached disk; it never replays writes.
use super::plan::{
    blob, compact_entry, obstacle, retire_manifest_target, set_manifest_target, target_state, Plan,
    Planned,
};
use super::*;
use base64::Engine;
use std::io::Write;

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
        "skills" => [".claude/skills/", ".agents/skills/"]
            .iter()
            .any(|p| relative.starts_with(p)),
        "agents" => {
            [".claude/agents/", ".codex/agents/", ".agents/agents/"]
                .iter()
                .any(|p| relative.starts_with(p))
                || relative == ".codex/config.toml"
        }
        _ => false,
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
fn read_journal_item(file: &fs::DirEntry) -> Result<Value> {
    let path = file.path();
    if !same_physical_path(&path)? {
        return Err("同步目录不能经过符号链接".into());
    }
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
fn remove_journal_file(file: &fs::DirEntry) -> Result<()> {
    // Directories and links stay for remove_dir_all, which never follows links.
    if file.file_type().map_err(err)?.is_file() {
        let path = file.path();
        if !same_physical_path(&path)? {
            return Err("同步目录不能经过符号链接".into());
        }
        fs::remove_file(path).map_err(err)?;
    }
    Ok(())
}
impl Sync {
    // A leaf link may be moved intact. Every ancestor must still be a physical path.
    pub(super) fn target_leaf(&self, path: &Path) -> Result<PathBuf> {
        self.expand(path.parent().and_then(Path::to_str).ok_or("目标目录无效")?)?;
        if path.file_name().is_none() {
            return Err("目标文件名无效".into());
        }
        Ok(path.to_path_buf())
    }
    pub(super) fn private(&self, path: &Path) -> Result<PathBuf> {
        if !path.starts_with(&self.root) {
            return Err("同步操作记录越出数据目录".into());
        }
        self.expand(path.to_str().ok_or("同步操作路径无效")?)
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
        self.atomic_bytes(&path, None, source.as_bytes())
    }
    fn operation_dir(&self, id: &str) -> Result<PathBuf> {
        if !regex::Regex::new(r"^[0-9]+-[a-fA-F0-9]{8}$")
            .unwrap()
            .is_match(id)
        {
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
    fn journal(&self, id: &str, index: usize, item: Value) -> Result<()> {
        let mut item = item;
        item["index"] = json!(index);
        self.json_write(
            &self
                .operation_dir(id)?
                .join("items")
                .join(format!("{index:06}.json")),
            &item,
        )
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
        let items = self.private(&directory.join("items"))?;
        if items.is_dir() {
            let files = fs::read_dir(&items)
                .map_err(err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(err)?;
            for batch in files.chunks(32) {
                journal_batch(batch, remove_journal_file)?;
            }
        }
        fs::remove_dir_all(directory).map_err(err)
    }
    fn target(
        &self,
        profile: &Value,
        resource: &str,
        relative: &str,
        raw: &str,
    ) -> Result<PathBuf> {
        let root = self.expand(text(profile, "target"))?;
        self.target_from_root(&root, resource, relative, raw)
    }
    fn target_from_root(
        &self,
        root: &Path,
        resource: &str,
        relative: &str,
        raw: &str,
    ) -> Result<PathBuf> {
        if !owned_relative(resource, relative) {
            return Err("同步操作不属于本产品管理的字段或路径".into());
        }
        let path = self.target_leaf(Path::new(raw))?;
        if path != root.join(relative) {
            return Err("同步目标与操作记录不一致".into());
        }
        Ok(path)
    }
    fn verify_recovery_target(
        &self,
        root: &Path,
        identity: &(String, String, String),
        path: &Path,
        hash: &Option<String>,
    ) -> Result<()> {
        if self.target_from_root(root, &identity.0, &identity.1, &identity.2)? != path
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
        let target_root = self.expand(text(profile, "target"))?;
        let before = self.manifest_raw()?;
        let mut targets = std::collections::HashMap::new();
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
            let item_name = regex::Regex::new(r"^\d{6,}\.json$").expect("journal item name");
            files.retain(|file| item_name.is_match(&file.file_name().to_string_lossy()));
            for batch in files.chunks(32) {
                // Read at most 32 entries with four workers. Apply the results
                // in the same numeric order; every physical-path check remains.
                for item in journal_batch(batch, read_journal_item)? {
                    let identity = (
                        text(&item, "resource").to_owned(),
                        text(&item, "relativePath").to_owned(),
                        text(&item, "targetPath").to_owned(),
                    );
                    if !targets.contains_key(&identity) {
                        let path = self.target_from_root(
                            &target_root,
                            &identity.0,
                            &identity.1,
                            &identity.2,
                        )?;
                        let hash = target_state(&path)?;
                        targets.insert(identity.clone(), (path, hash));
                    }
                    let (path, hash) = &targets[&identity];
                    if item["action"] == "forget"
                        || item["action"] == "remove" && hash.is_none()
                        || item["action"] == "restore"
                            && hash.as_ref().is_some_and(|hash| item["afterHash"] == *hash)
                    {
                        retire_manifest_target(manifest, path, &profile["id"], &item["resource"])?;
                    } else if ["write", "adopt"].contains(&text(&item, "action"))
                        && hash.as_ref().is_some_and(|hash| item["afterHash"] == *hash)
                    {
                        let next = &item["manifestAfter"];
                        if next["profileId"] != profile["id"]
                            || next["targetPath"] != json!(path)
                            || next["resource"] != item["resource"]
                        {
                            return Err("同步恢复所有权不匹配，保留记录".into());
                        }
                        set_manifest_target(manifest, path, next.clone())?;
                    }
                }
            }
        }
        // A recovery observes each target once, even if thousands of journal
        // entries refer to it. Recheck live paths and bytes before accepting it.
        for (identity, (path, hash)) in targets {
            self.verify_recovery_target(&target_root, &identity, &path, &hash)?;
        }
        if persist {
            self.manifest_save(&before, manifest)?;
            self.finish_operation(id)?;
        }
        Ok(())
    }
    fn atomic_bytes(&self, path: &Path, expected: Option<&str>, bytes: &[u8]) -> Result<()> {
        self.expand(path.to_str().ok_or("目标路径无效")?)?;
        if blob(path)?.as_ref().map(|b| digest(b)).as_deref() != expected {
            return Err("目标在写入前被外部修改，本次未覆盖".into());
        }
        let permissions = fs::metadata(path).ok().map(|m| m.permissions());
        if permissions.as_ref().is_some_and(|p| p.readonly()) {
            return Err("目标文件设为只读，本次未覆盖；请调整权限后重试".into());
        }
        fs::create_dir_all(path.parent().ok_or("目标目录无效")?).map_err(err)?;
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
            file.sync_all().map_err(err)?;
            self.expand(path.to_str().ok_or("目标路径无效")?)?;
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
                    if fs::metadata(path).is_ok_and(|m| m.permissions().mode() != before.mode()) {
                        return Err("目标权限在写入前发生变化，本次未覆盖".into());
                    }
                }
            }
            fs::rename(&tmp, path).map_err(err)?;
            if let Ok(parent) = fs::File::open(path.parent().unwrap()) {
                let _ = parent.sync_all();
            }
            Ok(())
        })();
        if tmp.exists() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
    fn backup(&self, id: &str, index: usize, path: &Path, bytes: &[u8]) -> Result<PathBuf> {
        let directory =
            self.private(&self.root.join("config-sync-backups").join(id).join("files"))?;
        fs::create_dir_all(&directory).map_err(err)?;
        let copy = directory.join(format!("{index:06}.bin"));
        self.atomic_bytes(&copy, None, bytes)?;
        self.json_write(
            &copy.with_extension("meta.json"),
            &json!({"targetPath":path,"savedAt":timestamp()}),
        )?;
        Ok(copy)
    }
    fn apply_write(
        &self,
        plan: &mut Plan,
        item: &Planned,
        id: &str,
        index: usize,
    ) -> Result<Option<PathBuf>> {
        let p = &item.proposal;
        let path = self.target(
            &plan.profile,
            &p.resource,
            &p.relative,
            p.path.to_str().ok_or("目标路径无效")?,
        )?;
        if let Some(identity) = obstacle(&path)? {
            let mut item = item.clone();
            item.obstacle = Some(identity);
            return self.replace_obstacle(plan, &item, id, index, &path);
        }
        let current = blob(&path)?;
        let bytes = if p.policy_merge {
            adapters::skill_policy_candidate(current.as_deref(), true)?
                .ok_or("未能生成 Skill 策略")?
        } else if p.relative == ".codex/config.toml" {
            let required = std::str::from_utf8(&p.bytes)
                .map_err(err)?
                .parse::<toml_edit::DocumentMut>()
                .map_err(err)?["agents"]["max_depth"]
                .as_integer()
                .ok_or("Agent 委派深度无效")?;
            super::project::merge(current.as_deref(), required as usize)?
        } else {
            p.bytes.clone()
        };
        let hash = current.as_ref().map(|b| digest(b));
        let mut copy = None;
        if item.kind != "adopt" {
            if let Some(bytes) = &current {
                copy = Some(self.backup(id, index, &path, bytes)?);
            }
        }
        let mut next = manifest_entry(&plan.profile, item);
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
            self.journal(id,index,json!({"action":"write","resource":p.resource,"relativePath":p.relative,"targetPath":path,"afterHash":digest(&bytes),"manifestAfter":next}))?;
            self.atomic_bytes(&path, hash.as_deref(), &bytes)?;
        }
        // Metadata-only adoption commits with the archived manifest as one batch.
        // No target bytes changed, so a crash can safely recompute it on retry.
        set_manifest_target(&mut plan.manifest, &path, next)?;
        Ok(copy)
    }
    fn object_backup_path(
        &self,
        profile: &Value,
        path: &Path,
        id: &str,
        index: usize,
    ) -> Result<PathBuf> {
        let backups = self
            .expand(text(profile, "target"))?
            .join(".xwxdeck-conflicts");
        self.expand(backups.to_str().ok_or("备份路径无效")?)?;
        fs::create_dir_all(&backups).map_err(err)?;
        let directory = backups.join(format!("{id}-{index}-{:016x}", nonce()?));
        fs::create_dir(&directory).map_err(err)?;
        let copy = directory.join("original");
        self.json_write(
            &self
                .root
                .join("config-sync-conflicts")
                .join(id)
                .join(format!("{index:06}.meta.json")),
            &json!({"targetPath":path,"backupPath":copy,"savedAt":timestamp()}),
        )?;
        Ok(copy)
    }
    fn move_object(&self, path: &Path, copy: &Path, state: &str) -> Result<()> {
        self.target_leaf(path)?;
        if obstacle(path)?.as_deref() != Some(state) {
            return Err("目标对象正在变化，请重试同步".into());
        }
        fs::rename(path, copy).map_err(err)
    }
    fn write_displaced(&self, path: &Path, copy: &Path, bytes: &[u8]) -> Result<()> {
        if let Err(error) = self.atomic_bytes(path, None, bytes) {
            if fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                && self.target_leaf(path).is_ok()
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
    fn replace_obstacle(
        &self,
        plan: &mut Plan,
        item: &Planned,
        id: &str,
        index: usize,
        path: &Path,
    ) -> Result<Option<PathBuf>> {
        let p = &item.proposal;
        let copy = self.object_backup_path(&plan.profile, path, id, index)?;
        let next = manifest_entry(&plan.profile, item);
        self.journal(id,index,json!({"action":"write","resource":p.resource,"relativePath":p.relative,"targetPath":path,"afterHash":digest(&p.bytes),"manifestAfter":next}))?;
        self.move_object(
            path,
            &copy,
            item.obstacle.as_deref().ok_or("目标对象已不存在")?,
        )?;
        self.write_displaced(path, &copy, &p.bytes)?;
        set_manifest_target(&mut plan.manifest, path, next)?;
        Ok(Some(copy))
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
    fn run_blocking(&self, input: Value) -> Result<Value> {
        let config = if input["profiles"].is_array() {
            normalize(&input)
        } else {
            self.read_config()?
        };
        self.validate(&config)?;
        let profile_id = input["profileId"]
            .as_str()
            .unwrap_or(text(&config, "activeProfileId"))
            .to_owned();
        let progress_id = input["progressId"].clone();
        self.report_progress("planning", &profile_id, &progress_id, 0, 0);
        let mut manifest = self.manifest_raw()?;
        self.recover(&mut manifest, true)?;
        self.persist_config(&config)?;
        let mut plan = self.build_plan(&input)?;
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
        if plan.items.is_empty() && plan.removals.is_empty() {
            return Ok(
                json!({"status":if issues.is_empty(){"completed"}else{"failed"},"written":0,"removed":0,"forgotten":0,"adopted":0,"failed":issues.len(),"completed":0,"issues":issues,"preview":plan.preview}),
            );
        }
        let before = self.manifest_raw()?;
        let id = self.start_operation(&plan.profile)?;
        let (mut written, mut removed, mut adopted, mut forgotten) = (0, 0, 0, 0);
        let mut index = 0;
        let total = plan.items.len() + plan.removals.len();
        let mut processed = 0;
        self.report_progress("writing", &profile_id, &progress_id, 0, total);
        let mut write_failed = false;
        for item in plan.items.clone() {
            self.report_entry_progress(&item.proposal.path, "processing");
            let result = self.apply_write(&mut plan, &item, &id, index);
            self.report_entry_progress(
                &item.proposal.path,
                if result.is_ok() {
                    "processed"
                } else {
                    "failed"
                },
            );
            if result.is_err() {
                write_failed = true;
            }
            match result {
                Ok(_) => match item.kind.as_str() {
                    "add" | "update" => written += 1,
                    "adopt" => adopted += 1,
                    _ => {}
                },
                Err(e) => {
                    let message = if plan.removals.is_empty() {
                        e
                    } else {
                        format!("{e}；已保留旧同步文件，写入完成后重试清理")
                    };
                    issues.push(issue(&json!({"resource":item.proposal.resource,"relativePath":item.proposal.relative,"sourcePath":item.proposal.source,"targetPath":item.proposal.path}),"write-failed",&message));
                }
            }
            index += 1;
            processed += 1;
            self.report_progress("writing", &profile_id, &progress_id, processed, total);
        }
        for removal in plan.removals.clone().into_iter().filter(|_| !write_failed) {
            let target_path = Path::new(text(&removal, "targetPath"));
            self.report_entry_progress(target_path, "processing");
            let result: Result<bool> = (|| {
                let path = self.target(
                    &plan.profile,
                    text(&removal, "resource"),
                    text(&removal, "relativePath"),
                    text(&removal, "targetPath"),
                )?;
                if removal["metadataOnly"] == true {
                    self.journal(&id,index,json!({"action":"forget","resource":removal["resource"],"relativePath":removal["relativePath"],"targetPath":path}))?;
                    retire_manifest_target(
                        &mut plan.manifest,
                        &path,
                        &plan.profile["id"],
                        &removal["resource"],
                    )?;
                    return Ok(false);
                }
                if let Some(state) = obstacle(&path)? {
                    let restore = original_bytes(&removal)?;
                    let copy = self.object_backup_path(&plan.profile, &path, &id, index)?;
                    self.journal(&id,index,json!({"action":if restore.is_some(){"restore"}else{"remove"},"resource":removal["resource"],"relativePath":removal["relativePath"],"targetPath":path,"afterHash":restore.as_ref().map(|b|digest(b))}))?;
                    self.move_object(&path, &copy, &state)?;
                    if let Some(bytes) = restore {
                        self.write_displaced(&path, &copy, &bytes)?;
                    }
                    retire_manifest_target(
                        &mut plan.manifest,
                        &path,
                        &plan.profile["id"],
                        &removal["resource"],
                    )?;
                    return Ok(true);
                }
                let current = blob(&path)?;
                if current.is_none() {
                    let restore = original_bytes(&removal)?;
                    self.journal(&id,index,json!({"action":if restore.is_some(){"restore"}else{"remove"},"resource":removal["resource"],"relativePath":removal["relativePath"],"targetPath":path,"afterHash":restore.as_ref().map(|b|digest(b))}))?;
                    if let Some(bytes) = &restore {
                        self.atomic_bytes(&path, None, bytes)?;
                    }
                    retire_manifest_target(
                        &mut plan.manifest,
                        &path,
                        &plan.profile["id"],
                        &removal["resource"],
                    )?;
                    return Ok(restore.is_some());
                }
                let current = current.unwrap();
                self.backup(&id, index, &path, &current)?;
                let restore = if removal["mergedPolicyOriginal"].is_object() {
                    let original = original_bytes(&removal)?;
                    adapters::restore_policy(&current, original.as_deref())?
                } else {
                    None
                };
                self.journal(&id,index,json!({"action":if restore.is_some(){"restore"}else{"remove"},"resource":removal["resource"],"relativePath":removal["relativePath"],"targetPath":path,"afterHash":restore.as_ref().map(|bytes|digest(bytes))}))?;
                self.expand(path.to_str().ok_or("目标路径无效")?)?;
                if blob(&path)?.as_ref().is_none_or(|b| b != &current) {
                    return Err("目标在删除前发生变化，已保留".into());
                }
                if let Some(bytes) = restore {
                    if bytes != current {
                        self.atomic_bytes(&path, Some(&digest(&current)), &bytes)?;
                    }
                } else {
                    if fs::metadata(&path).is_ok_and(|m| m.permissions().readonly()) {
                        return Err("目标文件设为只读，已保留；请调整权限后重试".into());
                    }
                    fs::remove_file(&path).map_err(err)?;
                }
                retire_manifest_target(
                    &mut plan.manifest,
                    &path,
                    &plan.profile["id"],
                    &removal["resource"],
                )?;
                Ok(true)
            })();
            self.report_entry_progress(
                target_path,
                if result.is_ok() {
                    "processed"
                } else {
                    "failed"
                },
            );
            match result {
                Ok(true) => removed += 1,
                Ok(false) => forgotten += 1,
                Err(e) => issues.push(issue(&removal, "remove-failed", &e)),
            }
            index += 1;
            processed += 1;
            self.report_progress("writing", &profile_id, &progress_id, processed, total);
        }
        // A failed manifest save deliberately leaves the durable recovery pointer.
        self.manifest_save(&before, &plan.manifest)?;
        self.finish_operation(&id)?;
        let completed = written + removed + adopted + forgotten;
        self.report_progress("checking", &profile_id, &progress_id, processed, total);
        let preview = self.build_plan(&input)?.preview;
        Ok(
            json!({"status":if issues.is_empty(){"completed"}else if completed>0{"partial"}else{"failed"},"written":written,"removed":removed,"forgotten":forgotten,"adopted":adopted,"failed":issues.len(),"completed":completed,"issues":issues,"preview":preview}),
        )
    }
    pub async fn run(&self, input: Value) -> Result<Value> {
        let _guard = self.queue.lock().await;
        let this = self.clone();
        let result = tokio::task::spawn_blocking(move || this.run_blocking(input))
            .await
            .map_err(|_| "同步任务失败".to_owned())?;
        self.progress.lock().unwrap()["phase"] =
            json!(if result.is_ok() { "done" } else { "failed" });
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

    async fn next_event(received: &mut tokio::sync::mpsc::UnboundedReceiver<Value>) -> Value {
        tokio::time::timeout(std::time::Duration::from_secs(10), received.recv())
            .await
            .expect("auto sync event")
            .unwrap()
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
        assert_eq!(
            progress["entries"][path.to_string_lossy().as_ref()],
            "failed"
        );
        assert_eq!(
            progress["entries"]
                .as_object()
                .unwrap()
                .values()
                .filter(|state| **state == "processed")
                .count(),
            1
        );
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
        assert_eq!(
            progress["entries"][path.to_string_lossy().as_ref()],
            "processed"
        );
        assert_eq!(progress["entries"].as_object().unwrap().len(), 1);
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
        assert!(sync.run_blocking(json!({})).is_err());
        assert_eq!(fs::read_dir(&external).unwrap().count(), 0);
        #[cfg(windows)]
        fs::remove_dir(&parent).unwrap();
        #[cfg(unix)]
        fs::remove_file(&parent).unwrap();
        fs::remove_dir_all(&sync.root).unwrap();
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
            "targetPath":path,"afterHash":digest(&item.proposal.bytes),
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
        let hash = Some(digest(b"before"));
        sync.verify_recovery_target(&root, &identity, &path, &hash)
            .unwrap();
        fs::write(&path, "external-newer").unwrap();
        assert!(sync
            .verify_recovery_target(&root, &identity, &path, &hash)
            .is_err());
        assert_eq!(fs::read(&path).unwrap(), b"external-newer");
        fs::remove_file(&path).unwrap();
        assert!(sync
            .verify_recovery_target(&root, &identity, &path, &hash)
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
}
