use super::*;
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Seek, Write};
fn paths(root: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(err(error)),
    };
    for entry in entries {
        let entry = entry.map_err(err)?;
        let kind = entry.file_type().map_err(err)?;
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            paths(&entry.path(), out)?;
        } else if entry.path().extension().is_some_and(|s| s == "jsonl") {
            out.push(entry.path());
        }
    }
    Ok(())
}
fn first(file: &Path) -> Result<(String, Value)> {
    let mut reader = BufReader::new(fs::File::open(file).map_err(err)?);
    let mut line = String::new();
    (&mut reader)
        .take(1024 * 1024)
        .read_line(&mut line)
        .map_err(err)?;
    if !line.ends_with('\n') {
        return Err("首条 session_meta 超出上限或未完整写入".into());
    }
    let value: Value =
        serde_json::from_str(&line).map_err(|_| "首条 session_meta 无效".to_string())?;
    if value["type"] != "session_meta" || !value["payload"].is_object() {
        return Err("不是 Codex session_meta".into());
    }
    Ok((line, value))
}
fn rewrite(file: &Path, expected: &str, new: &str) -> Result<()> {
    let meta = fs::symlink_metadata(file).map_err(err)?;
    if meta.file_type().is_symlink() {
        return Err("不修改符号链接历史".into());
    }
    let mut source = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(file)
        .map_err(err)?;
    source
        .try_lock()
        .map_err(|_| "历史文件正在使用".to_string())?;
    // Windows range locks exclude reads from other handles, including our own
    // second open. Validate through the locked handle before copying its body.
    let mut current_line = String::new();
    (&mut BufReader::new(&mut source))
        .take(1024 * 1024)
        .read_line(&mut current_line)
        .map_err(err)?;
    if current_line != expected {
        return Err("历史元数据已被外部修改".into());
    }
    source.rewind().map_err(err)?;
    let temp = file.with_extension(format!("rewrite-{}.tmp", millis()));
    let result = (|| {
        let mut target = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(err)?;
        target.set_permissions(meta.permissions()).map_err(err)?;
        target.write_all(new.as_bytes()).map_err(err)?;
        let mut reader = BufReader::new(&mut source);
        let mut discarded = vec![];
        reader.read_until(b'\n', &mut discarded).map_err(err)?;
        std::io::copy(&mut reader, &mut target).map_err(err)?;
        target.sync_all().map_err(err)?;
        let current = fs::metadata(file).map_err(err)?;
        if current.len() != meta.len()
            || current.modified().map_err(err)? != meta.modified().map_err(err)?
        {
            return Err("历史文件正在写入，未覆盖".into());
        }
        fs::rename(&temp, file).map_err(err)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
#[derive(Clone, Deserialize, Serialize)]
struct ProviderChange {
    before: Option<String>,
    after: String,
}

#[derive(Default, Deserialize, Serialize)]
struct HistoryLedger {
    files: BTreeMap<String, ProviderChange>,
    rows: BTreeMap<String, ProviderChange>,
}

impl HistoryLedger {
    fn load(path: &Path) -> Result<Self> {
        let Some(source) = read(path)? else {
            return Ok(Self::default());
        };
        let mut value: Value = serde_json::from_str(&source).map_err(err)?;
        // The previous ledger used rollout paths and hard-coded xwx_deck.
        let target = value["target"].as_str().unwrap_or("xwx_deck").to_owned();
        let files = value["files"].as_object_mut().ok_or("会话迁移账本无效")?;
        for (path, entry) in std::mem::take(files) {
            if let Some(line) = entry["line"].as_str() {
                let session: Value = serde_json::from_str(line).map_err(err)?;
                let id = session["payload"]["id"].as_str().unwrap_or(&path);
                files.insert(
                    id.into(),
                    json!({
                        "before":session["payload"]["model_provider"], "after":target
                    }),
                );
            } else {
                files.insert(path, entry);
            }
        }
        let rows = value["rows"].as_object_mut().ok_or("会话迁移账本无效")?;
        for entry in rows.values_mut() {
            if entry.is_string() {
                *entry = json!({"before":entry, "after":target});
            }
        }
        serde_json::from_value(value).map_err(err)
    }

    fn save(&self, path: &Path) -> Result<()> {
        write(path, &serde_json::to_string(self).map_err(err)?)
    }

    fn remaining(&self) -> usize {
        self.files.len() + self.rows.len()
    }
}

// A retry keeps the original provider while the record still carries our edit.
fn migration(
    current: Option<&str>,
    target: &str,
    saved: Option<&ProviderChange>,
) -> ProviderChange {
    let before = match saved {
        Some(saved) if current == Some(saved.after.as_str()) => saved.before.clone(),
        _ => current.map(str::to_owned),
    };
    ProviderChange {
        before,
        after: target.into(),
    }
}

fn restore_provider(current: Option<&str>, saved: &ProviderChange) -> Result<Option<String>> {
    if current == Some(saved.after.as_str()) || current == saved.before.as_deref() {
        Ok(saved.before.clone())
    } else {
        Err("会话的 provider 已被其他程序修改，保留当前分类".into())
    }
}

fn history_error(outcome: &mut Value, field: &str, error: String) {
    outcome[field] = json!(outcome[field].as_u64().unwrap() + 1);
    if outcome["error"].is_null() {
        outcome["error"] = json!(error);
    }
}

impl Pilot {
    pub(super) fn history_update(&mut self, restore: bool) -> Result<Value> {
        let codex = self.codex_home();
        let ledger_path = self.root.join("history-ledger.json");
        let mut ledger = HistoryLedger::load(&ledger_path)?;
        let target = if restore {
            None
        } else {
            let config = self.config()?;
            Some(
                config
                    .get("model_provider")
                    .and_then(Item::as_str)
                    .unwrap_or("openai")
                    .to_owned(),
            )
        };
        let mut outcome = json!({
            "target":target, "migratedJsonlFiles":0, "migratedStateRows":0,
            "restoredJsonlFiles":0, "restoredStateRows":0,
            "skippedLockedJsonlFiles":0, "skippedLockedStateDbs":0
        });
        let mut files = vec![];
        for folder in ["sessions", "archived_sessions"] {
            if let Err(error) = paths(&codex.join(folder), &mut files) {
                history_error(&mut outcome, "skippedLockedJsonlFiles", error);
            }
        }
        for file in files {
            let result = (|| -> Result<bool> {
                let (line, mut value) = first(&file)?;
                let payload = value["payload"].as_object_mut().unwrap();
                let id = payload
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .ok_or("会话缺少线程 ID")?
                    .to_owned();
                let current = payload.get("model_provider").and_then(Value::as_str);
                let saved = ledger.files.get(&id);
                let next = if let Some(target) = target.as_deref() {
                    if current.unwrap_or("openai") == target {
                        return Ok(false);
                    }
                    let backup = self.root.join("history-jsonl-backup");
                    fs::create_dir_all(&backup).map_err(err)?;
                    fs::copy(
                        &file,
                        backup.join(format!(
                            "{}-{}.jsonl",
                            millis(),
                            storage::digest(id.as_bytes())
                        )),
                    )
                    .map_err(err)?;
                    ledger
                        .files
                        .insert(id.clone(), migration(current, target, saved));
                    ledger.save(&ledger_path)?;
                    Some(target.to_owned())
                } else {
                    let Some(saved) = saved else { return Ok(false) };
                    restore_provider(current, saved)?
                };
                let changed = current != next.as_deref();
                if changed {
                    match next {
                        Some(provider) => {
                            payload.insert("model_provider".into(), json!(provider));
                        }
                        None => {
                            payload.remove("model_provider");
                        }
                    }
                    rewrite(&file, &line, &(value.to_string() + "\n"))?;
                }
                if restore {
                    ledger.files.remove(&id);
                    ledger.save(&ledger_path)?;
                }
                Ok(changed)
            })();
            match result {
                Ok(true) => {
                    let field = if restore {
                        "restoredJsonlFiles"
                    } else {
                        "migratedJsonlFiles"
                    };
                    outcome[field] = json!(outcome[field].as_u64().unwrap() + 1);
                }
                Ok(false) => {}
                Err(error) => history_error(
                    &mut outcome,
                    "skippedLockedJsonlFiles",
                    format!(
                        "{}：{error}",
                        file.file_name().unwrap_or_default().to_string_lossy()
                    ),
                ),
            }
        }
        let entries = match fs::read_dir(&codex) {
            Ok(entries) => Some(entries),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                history_error(&mut outcome, "skippedLockedStateDbs", err(error));
                None
            }
        };
        for entry in entries.into_iter().flatten() {
            let result = (|| -> Result<(u64, Option<String>)> {
                let entry = entry.map_err(err)?;
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.starts_with("state_")
                    || !name.ends_with(".sqlite")
                    || !entry.file_type().map_err(err)?.is_file()
                {
                    return Ok((0, None));
                }
                let mut db = Connection::open_with_flags(
                    entry.path(),
                    OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )
                .map_err(err)?;
                db.busy_timeout(Duration::from_millis(750)).map_err(err)?;
                let has_threads: bool = db
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='threads')",
                        [],
                        |row| row.get(0),
                    )
                    .map_err(err)?;
                if !has_threads {
                    return Ok((0, None));
                }
                let rows = {
                    let mut statement = db
                        .prepare("SELECT id,model_provider FROM threads")
                        .map_err(err)?;
                    let rows = statement
                        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                        .map_err(err)?;
                    rows.collect::<std::result::Result<Vec<_>, _>>()
                        .map_err(err)?
                };
                let mut edits = vec![];
                let mut completed = vec![];
                let mut conflict = None;
                for (id, provider) in rows {
                    let key = format!("{name}:{id}");
                    let next = if let Some(target) = target.as_deref() {
                        if provider == target {
                            continue;
                        }
                        let change = migration(Some(&provider), target, ledger.rows.get(&key));
                        ledger.rows.insert(key.clone(), change);
                        target.to_owned()
                    } else {
                        let Some(saved) = ledger.rows.get(&key) else {
                            continue;
                        };
                        match restore_provider(Some(&provider), saved) {
                            Ok(Some(provider)) => provider,
                            Ok(None) => return Err("侧边栏索引的原 provider 缺失".into()),
                            Err(error) => {
                                conflict = Some(error);
                                continue;
                            }
                        }
                    };
                    completed.push(key);
                    if next != provider {
                        edits.push((id, provider, next));
                    }
                }
                if !edits.is_empty() {
                    let backup = self
                        .root
                        .join(format!("history-db-backup-{}-{name}", millis()));
                    db.backup("main", &backup, None).map_err(err)?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        fs::set_permissions(&backup, fs::Permissions::from_mode(0o600))
                            .map_err(err)?;
                    }
                    if !restore {
                        ledger.save(&ledger_path)?;
                    }
                    let transaction = db
                        .transaction_with_behavior(TransactionBehavior::Immediate)
                        .map_err(err)?;
                    for (id, previous, next) in &edits {
                        let count = transaction.execute("UPDATE threads SET model_provider=?1 WHERE id=?2 AND model_provider=?3", params![next, id, previous]).map_err(err)?;
                        if count != 1 {
                            return Err("侧边栏索引在写入前发生变化".into());
                        }
                    }
                    transaction.commit().map_err(err)?;
                }
                if restore && !completed.is_empty() {
                    for key in completed {
                        ledger.rows.remove(&key);
                    }
                    ledger.save(&ledger_path)?;
                }
                Ok((edits.len() as u64, conflict))
            })();
            match result {
                Ok((count, conflict)) => {
                    let field = if restore {
                        "restoredStateRows"
                    } else {
                        "migratedStateRows"
                    };
                    outcome[field] = json!(outcome[field].as_u64().unwrap() + count);
                    if let Some(error) = conflict {
                        history_error(&mut outcome, "skippedLockedStateDbs", error);
                    }
                }
                Err(error) => history_error(&mut outcome, "skippedLockedStateDbs", error),
            }
        }
        if restore {
            let remaining = ledger.remaining();
            if remaining > 0 && outcome["error"].is_null() {
                outcome["error"] =
                    json!(format!("找不到 {remaining} 条待恢复的会话记录，已保留备份"));
            }
            self.settings.codex_enhancements["pendingHistoryRestore"] = json!(remaining > 0);
            self.persist()?;
            if remaining == 0 {
                match fs::remove_file(&ledger_path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(err(error)),
                }
            }
        }
        Ok(outcome)
    }
}
