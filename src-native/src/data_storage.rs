//! Move only Deck's default bulk directories. Explicit user paths stay unchanged.
use super::*;
use std::io::{Read, Write};

pub(crate) fn installation_root() -> Option<PathBuf> {
    if std::env::args().any(|a| matches!(a.as_str(), "--pilot-root" | "--data-root")) {
        return None;
    }
    #[cfg(target_os = "windows")]
    if crate::windows_setup::is_registered() {
        return std::env::current_exe()
            .ok()?
            .parent()
            .map(|p| p.join("XwXTrace"));
    }
    None
}

pub(crate) fn backup_storage_root() -> Option<PathBuf> {
    if std::env::args().any(|a| matches!(a.as_str(), "--pilot-root" | "--data-root")) {
        return None;
    }
    #[cfg(windows)]
    return std::env::current_exe()
        .ok()?
        .parent()
        .map(|p| p.join("XwXTrace"));
    #[cfg(not(windows))]
    None
}

pub(crate) fn prepare_directory(root: &Path, path: &Path) -> Result<PathBuf> {
    let base = validated_directory(root, path)?;
    credentials::private_permissions(&base, true)?;
    Ok(base)
}
pub(crate) fn validated_directory(root: &Path, path: &Path) -> Result<PathBuf> {
    Pilot::directory(root, &path.to_string_lossy(), "")
}

fn files(directory: &Path, output: &mut Vec<PathBuf>, skipped: &mut usize) {
    let Ok(entries) = fs::read_dir(directory) else {
        *skipped += usize::from(directory.exists());
        return;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            *skipped += 1;
            continue;
        };
        let Ok(info) = entry.file_type() else {
            *skipped += 1;
            continue;
        };
        if info.is_dir() && !info.is_symlink() {
            files(&entry.path(), output, skipped);
        } else if info.is_file() && !info.is_symlink() {
            output.push(entry.path());
        } else {
            *skipped += 1;
        }
    }
}

fn replace_file(target: &Path, write: impl FnOnce(&mut fs::File) -> Result<()>) -> Result<()> {
    let temporary = target.with_extension(format!("storage-{}.tmp", std::process::id()));
    let _ = fs::remove_file(&temporary);
    let result = (|| {
        let mut output = fs::File::create(&temporary).map_err(err)?;
        write(&mut output)?;
        output.sync_all().map_err(err)?;
        drop(output);
        if target.exists() {
            let _ = fs::remove_file(target);
        }
        fs::rename(&temporary, target).map_err(err)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn remove_empty_directories(path: &Path) {
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            if entry
                .file_type()
                .is_ok_and(|t| t.is_dir() && !t.is_symlink())
            {
                remove_empty_directories(&entry.path());
            }
        }
        let _ = fs::remove_dir(path);
    }
}

fn rewrite_index(bytes: &[u8], source: &Path, destination: &Path) -> Result<Vec<u8>> {
    let mut index: Value = serde_json::from_slice(bytes).map_err(err)?;
    if !index["sessions"].is_array() {
        return Err("Trace 索引损坏，原文件已保留；请先修复索引再迁移".into());
    }
    if let Some(sessions) = index["sessions"].as_array_mut() {
        for session in sessions {
            if let Some(path) = session["jsonlPath"].as_str() {
                // Leave references to independently chosen external files unchanged.
                let relative = Path::new(path)
                    .strip_prefix(source)
                    .ok()
                    .map(Path::to_path_buf)
                    .or_else(|| {
                        let path = fs::canonicalize(path).ok()?;
                        let source = fs::canonicalize(source).ok()?;
                        path.strip_prefix(source).ok().map(Path::to_path_buf)
                    });
                if let Some(relative) = relative {
                    if relative
                        .components()
                        .any(|c| !matches!(c, std::path::Component::Normal(_)))
                    {
                        return Err("Trace 索引路径无效，原文件已保留".into());
                    }
                    session["jsonlPath"] = json!(destination.join(relative));
                }
            }
        }
    }
    serde_json::to_vec_pretty(&index).map_err(err)
}

impl Pilot {
    fn storage_moves(&self, base: &Path) -> Vec<(String, PathBuf, PathBuf)> {
        let previous = self
            .settings
            .other
            .get("bulkStorageInstallRoot")
            .and_then(Value::as_str)
            .map(PathBuf::from);
        let mut moves: Vec<_> = [
            ("traceRoot", self.trace_root(), "traces"),
            ("logRoot", self.log_root(), "logs"),
        ]
        .into_iter()
        .filter(|(_, path, name)| {
            path != &base.join(name)
                && (path == &self.root.join(name)
                    || (*name == "traces"
                        && extension::legacy_bulk_trace_root(&self.root).as_ref() == Some(path))
                    || previous
                        .as_ref()
                        .is_some_and(|root| path == &root.join(name)))
        })
        .map(|(key, source, name)| (key.to_owned(), source, base.join(name)))
        .collect();
        let backups = self.root.join("backups");
        if backups.exists() && backups != base.join("backups") {
            moves.push((String::new(), backups, base.join("backups")));
        }
        if let Some(previous) = previous.as_ref().filter(|path| *path != base) {
            let backups = previous.join("backups");
            if backups.exists() {
                moves.push((String::new(), backups, base.join("backups")));
            }
        }
        let backup = self.root.join("legacy-data-backup");
        if backup.exists() {
            moves.push((String::new(), backup, base.join("legacy-data-backup")));
        }
        if let Some(previous) = previous.filter(|path| path != base) {
            let backup = previous.join("legacy-data-backup");
            if backup.exists() {
                moves.push((String::new(), backup, base.join("legacy-data-backup")));
            }
        }
        moves
    }
    pub fn inspect_storage_migration(&self) -> Result<Value> {
        let Some(base) = installation_root() else {
            return Ok(Value::Null);
        };
        if self.settings.other.get("bulkStorageRepairRoot") == Some(&json!(base)) {
            return Ok(Value::Null);
        }
        if extension::defer_storage_migration(&self.root).unwrap_or(false) {
            return Ok(json!({"destination":base,"deferred":true}));
        }
        if self.storage_moves(&base).is_empty() {
            return Ok(Value::Null);
        }
        Ok(json!({"destination":base}))
    }
    pub fn migrate_storage(&mut self, repair: bool, progress: impl FnMut(Value)) -> Result<Value> {
        if repair {
            return Ok(self.repair_storage(progress));
        }
        let base = installation_root().ok_or("当前程序没有有效的安装位置，未移动数据")?;
        self.migrate_storage_to(&base, progress)
    }
    /// Automatic repair always finishes: install directory, then the local
    /// default directory, otherwise the current location stays in use.
    fn repair_storage(&mut self, mut progress: impl FnMut(Value)) -> Value {
        let mut errors = vec![];
        if self.settings_problem.is_some() {
            let path = self.root.join("settings.json");
            if let Ok(Some(source)) = read(&path) {
                let _ = self.save_backup("settings-backup", "json", &source);
            }
            self.settings = Settings::default();
            self.settings_problem = None;
            if let Err(error) =
                Self::settings_document(&self.settings).and_then(|text| write(&path, &text))
            {
                errors.push(format!("重建设置失败：{error}"));
            }
        }
        let base = installation_root();
        let fallback = self.root.join("XwXTrace");
        let mut targets: Vec<PathBuf> = base.iter().cloned().collect();
        if !targets.contains(&fallback) {
            targets.push(fallback);
        }
        for target in &targets {
            match self.migrate_storage_to(target, &mut progress) {
                Ok(mut state) => {
                    if let Some(base) = base.as_ref().filter(|base| *base != target) {
                        self.settings
                            .other
                            .insert("bulkStorageRepairRoot".into(), json!(base));
                        if let Err(error) = self.persist() {
                            errors.push(format!("保存修复位置失败：{error}"));
                        }
                    }
                    let report = &mut state["storageMigrationResult"];
                    if report.is_object() {
                        report["repairDestination"] = json!(target);
                        if !errors.is_empty() {
                            report["repairError"] = json!(errors.join("；"));
                        }
                    }
                    return state;
                }
                Err(error) => errors.push(format!("{}：{error}", target.display())),
            }
        }
        if let Some(base) = &base {
            self.settings
                .other
                .insert("bulkStorageRepairRoot".into(), json!(base));
            if let Err(error) = self.persist() {
                errors.push(format!("保存当前位置失败：{error}"));
            }
        }
        let report = json!({"keptCurrentLocation":true,"traceRoot":self.trace_root(),"logRoot":self.log_root(),"repairError":errors.join("；"),"failed":[],"skipped":0,"cleanupPending":0});
        let _ = write(
            &self.root.join("storage-migration-result.json"),
            &report.to_string(),
        );
        progress(
            json!({"phase":"complete","percent":100,"processedBytes":0,"totalBytes":0,"completedFiles":0,"totalFiles":0}),
        );
        let mut state = self.state();
        state["storageMigrationResult"] = report;
        state
    }
    pub(super) fn migrate_storage_to(
        &mut self,
        base: &Path,
        mut emit: impl FnMut(Value),
    ) -> Result<Value> {
        let moves = self.storage_moves(base);
        if moves.is_empty() {
            return Ok(self.state());
        }
        if moves.iter().any(|(_, source, destination)| {
            source.starts_with(destination) || destination.starts_with(source)
        }) {
            return Err("源目录和目标目录不能互相包含，原文件已保留".into());
        }
        prepare_directory(&self.root, base)?;
        let mut entries = vec![];
        let mut skipped = 0;
        for (_, source, destination) in &moves {
            let mut found = vec![];
            files(source, &mut found, &mut skipped);
            for path in found {
                if let Ok(relative) = path.strip_prefix(source) {
                    entries.push((
                        path.clone(),
                        destination.join(relative),
                        source.clone(),
                        destination.clone(),
                    ));
                }
            }
        }
        // Copy payloads before the index, so every published reference has a file.
        entries
            .sort_by_key(|(source, _, _, _)| source.file_name().is_some_and(|n| n == "index.json"));
        let total = entries
            .iter()
            .filter_map(|(path, _, _, _)| fs::metadata(path).ok().map(|m| m.len()))
            .sum::<u64>()
            .max(1);
        let mut done = 0u64;
        let mut copied = vec![];
        let mut failed = vec![];
        for (number, (source, target, old_root, new_root)) in entries.iter().enumerate() {
            let mut advance = |bytes: u64| {
                done = done.saturating_add(bytes);
                emit(
                    json!({"phase":"merging","percent":done.saturating_mul(100).checked_div(total).unwrap_or(0).min(99),"processedBytes":done,"totalBytes":total,"completedFiles":number,"totalFiles":entries.len()}),
                );
            };
            let index = new_root.file_name().is_some_and(|name| name == "traces")
                && source == &old_root.join("index.json");
            let result = (|| -> Result<()> {
                let parent = target.parent().ok_or("无效目标目录")?;
                Self::directory(&self.root, &parent.to_string_lossy(), "")?;
                if index {
                    let bytes = fs::read(source).map_err(err)?;
                    let bytes = rewrite_index(&bytes, old_root, new_root).unwrap_or(bytes);
                    replace_file(target, |output| output.write_all(&bytes).map_err(err))?;
                    advance(bytes.len() as u64);
                } else {
                    replace_file(target, |output| {
                        let mut input = fs::File::open(source).map_err(err)?;
                        let mut buffer = [0; 64 * 1024];
                        loop {
                            let size = input.read(&mut buffer).map_err(err)?;
                            if size == 0 {
                                return Ok(());
                            }
                            output.write_all(&buffer[..size]).map_err(err)?;
                            advance(size as u64);
                        }
                    })?;
                }
                Ok(())
            })();
            match result {
                Ok(()) => copied.push(source.clone()),
                Err(error) if index => {
                    // The index is copied last; without it the new directory has no history.
                    return Err(format!(
                        "Trace 索引无法写入目标目录，原目录继续使用：{error}"
                    ));
                }
                Err(error) => failed.push(json!({"path":source,"error":error})),
            }
        }
        if copied.is_empty() && !entries.is_empty() {
            return Err(format!(
                "目标目录无法写入，原目录继续使用：{}",
                failed[0]["error"]
            ));
        }
        let mut settings = self.settings.clone();
        settings
            .other
            .insert("bulkStorageInstallRoot".into(), json!(base));
        for (key, _, target) in &moves {
            if key == "traceRoot" {
                settings.trace_root = target.to_string_lossy().into_owned();
            } else if key == "logRoot" {
                settings.log_root = target.to_string_lossy().into_owned();
            }
        }
        for (_, _, target) in &moves {
            Self::directory(&self.root, &target.to_string_lossy(), "")?;
        }
        let store = self.relocated_trace_store(PathBuf::from(&settings.trace_root))?;
        let previous = std::mem::replace(&mut self.settings, settings);
        if let Err(error) = self.persist() {
            self.settings = previous;
            return Err(error);
        }
        self.store = store;
        self.dashboard = None;
        let mut cleanup_pending = 0;
        for path in copied {
            if fs::remove_file(path).is_err() {
                cleanup_pending += 1;
            }
        }
        for (_, source, _) in &moves {
            remove_empty_directories(source);
        }
        let report = json!({"destination":base,"files":entries.len(),"cleanupPending":cleanup_pending,"skipped":skipped,"failed":failed});
        let _ = write(
            &self.root.join("storage-migration-result.json"),
            &report.to_string(),
        );
        emit(
            json!({"phase":"complete","percent":100,"processedBytes":total,"totalBytes":total,"completedFiles":entries.len(),"totalFiles":entries.len(),"cleanupPending":cleanup_pending}),
        );
        let mut state = self.state();
        state["storageMigrationResult"] = report;
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn index_relocation_changes_only_owned_session_paths() {
        let root = std::env::temp_dir().join("storage-index-fixture");
        let old = root.join("old");
        let new = root.join("new");
        let external = root.join("explicit/session.jsonl");
        let value = json!({"sessions":[{"jsonlPath":old.join("one.jsonl"),"title":"old is user text"},{"jsonlPath":external}],"other":"keep"});
        let result: Value = serde_json::from_slice(
            &rewrite_index(&serde_json::to_vec(&value).unwrap(), &old, &new).unwrap(),
        )
        .unwrap();
        assert_eq!(
            result["sessions"][0]["jsonlPath"],
            json!(new.join("one.jsonl"))
        );
        assert_eq!(
            result["sessions"][0]["title"],
            value["sessions"][0]["title"]
        );
        assert_eq!(result["sessions"][1], value["sessions"][1]);
        assert_eq!(result["other"], value["other"]);
    }
    #[test]
    fn malformed_and_escaping_indexes_are_rejected() {
        let root = std::env::temp_dir().join("storage-index-fixture");
        assert!(rewrite_index(b"{broken", &root, &root.join("new")).is_err());
        let value = json!({"sessions":[{"jsonlPath":root.join("../outside.jsonl")}]});
        assert!(rewrite_index(
            &serde_json::to_vec(&value).unwrap(),
            &root,
            &root.join("new")
        )
        .is_err());
    }
}
