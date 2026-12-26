//! At shutdown Codex will replay the rollout without passing through the Gateway.
//! Expand Deck checkpoints and remove only proven foreign reasoning seals.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, BufWriter, Write};
use tempfile::NamedTempFile;

pub(super) fn thread_id(scope: &str) -> Option<&str> {
    let id = scope
        .strip_prefix("codex:")
        .or_else(|| scope.strip_prefix("codex-cli:"))
        .unwrap_or(scope);
    (id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        }))
    .then_some(id)
}

fn strip_reasoning(item: &mut Value, foreign: &HashSet<&str>) -> bool {
    let seal = text(item, "encrypted_content");
    if item["type"] != "reasoning"
        || seal.is_empty()
        || !foreign.contains(storage::digest(seal.as_bytes()).as_str())
    {
        return false;
    }
    let obj = item.as_object_mut().unwrap();
    obj.remove("encrypted_content");
    obj.remove("id");
    true
}

fn expand_checkpoint(item: &mut Value) -> Result<bool> {
    if !matches!(text(item, "type"), "compaction" | "compaction_summary") {
        return Ok(false);
    }
    let Some(message) = checkpoint(item)? else {
        return Ok(false);
    };
    *item = json!({"type":"message","role":"user","content":[{"type":"input_text","text":message["content"]}]});
    Ok(true)
}

fn has_text(item: &Value) -> bool {
    ["summary", "content"]
        .into_iter()
        .any(|key| item[key].as_array().is_some_and(|a| !a.is_empty()))
}

// Return a replacement only for changed rows. Unrelated JSONL stays byte-exact.
fn repair_row(
    line: &str,
    first: bool,
    thread: &str,
    foreign: &HashSet<&str>,
) -> Result<Option<String>> {
    let mut row: Value = serde_json::from_str(line).map_err(err)?;
    if first && (row["type"] != "session_meta" || row["payload"]["id"] != thread) {
        return Err("Codex 会话索引与原文件不一致".into());
    }
    let mut edited = false;
    match text(&row, "type") {
        "response_item" => {
            let item = &mut row["payload"];
            edited = expand_checkpoint(item)?;
            if strip_reasoning(item, foreign) {
                edited = true;
                if !has_text(item) {
                    return Ok(Some(String::new()));
                }
            }
        }
        "compacted" => {
            if let Some(items) = row
                .pointer_mut("/payload/replacement_history")
                .and_then(Value::as_array_mut)
            {
                for item in items.iter_mut() {
                    edited |= expand_checkpoint(item)?;
                }
                items.retain_mut(|item| {
                    if strip_reasoning(item, foreign) {
                        edited = true;
                        has_text(item)
                    } else {
                        true
                    }
                })
            }
        }
        _ => {}
    }
    Ok(edited.then(|| format!("{}{}", row, if line.ends_with('\n') { "\n" } else { "" })))
}

fn file_digest(path: &Path) -> Result<String> {
    let mut input = fs::File::open(path).map_err(err)?;
    let mut digest = Sha256::new();
    std::io::copy(&mut input, &mut digest).map_err(err)?;
    Ok(format!("{:x}", digest.finalize()))
}

fn rewrite_idle_file(
    root: &Path,
    path: &Path,
    thread: &str,
    foreign: &HashSet<&str>,
) -> Result<()> {
    let parent = path.parent().ok_or("Codex 会话路径无效")?;
    let mut stage = NamedTempFile::new_in(parent).map_err(err)?;
    let mut digest = Sha256::new();
    let mut changed = false;
    {
        // Windows requires the original file handle to be closed before replacement.
        let mut reader = BufReader::new(fs::File::open(path).map_err(err)?);
        let mut writer = BufWriter::new(stage.as_file_mut());
        let mut line = String::new();
        let mut number = 0;
        loop {
            line.clear();
            if reader.read_line(&mut line).map_err(err)? == 0 {
                break;
            }
            number += 1;
            digest.update(line.as_bytes());
            let replacement = repair_row(&line, number == 1, thread, foreign)
                .map_err(|e| format!("会话第 {number} 行：{e}"))?;
            changed |= replacement.is_some();
            writer
                .write_all(replacement.as_deref().unwrap_or(&line).as_bytes())
                .map_err(err)?;
        }
        writer.flush().map_err(err)?;
    }
    if !changed {
        return Ok(());
    }
    let original = format!("{:x}", digest.finalize());
    let folder = root.join("codex-history-backups").join(thread);
    fs::create_dir_all(&folder).map_err(err)?;
    if !same_physical_path(&folder)? {
        return Err("会话备份路径已变化".into());
    }
    credentials::private_permissions(&folder, true)?;
    let backup = folder.join(format!("{original}.jsonl"));
    if !backup.try_exists().map_err(err)? {
        let mut tmp = NamedTempFile::new_in(&folder).map_err(err)?;
        std::io::copy(&mut fs::File::open(path).map_err(err)?, tmp.as_file_mut()).map_err(err)?;
        tmp.as_file().sync_all().map_err(err)?;
        if file_digest(tmp.path())? != original {
            return Err("会话备份期间原文已变化".into());
        }
        tmp.persist_noclobber(&backup).map_err(err)?;
        #[cfg(unix)]
        fs::File::open(&folder)
            .and_then(|d| d.sync_all())
            .map_err(err)?;
    }
    if !same_physical_path(&backup)? || file_digest(&backup)? != original {
        return Err("会话备份校验失败".into());
    }
    stage.as_file().sync_all().map_err(err)?;
    if !same_physical_path(path)? || file_digest(path)? != original {
        return Err("会话原文已变化，已保留现场".into());
    }
    stage.persist(path).map_err(err)?;
    #[cfg(unix)]
    fs::File::open(parent)
        .and_then(|d| d.sync_all())
        .map_err(err)?;
    Ok(())
}

fn lock_available(result: std::result::Result<(), fs::TryLockError>) -> Result<bool> {
    match result {
        Ok(()) => Ok(true),
        Err(fs::TryLockError::WouldBlock) => Ok(false),
        Err(fs::TryLockError::Error(e)) => Err(err(e)),
    }
}

fn repair_file(root: &Path, home: &Path, thread: &str, foreign: &HashSet<&str>) -> Result<bool> {
    let Some(path) = codex_checkpoint::indexed_path(home, thread, true)? else {
        return Ok(false);
    };
    // Follow the native writer's coordination protocol. Hold shared coordination
    // while opening/acquiring the per-thread lock so cleanup cannot unlink it.
    let dir = home.join("thread-writer-locks");
    let coord = dir.join(".coordination.lock");
    if !coord.is_file() || !same_physical_path(&coord)? {
        return Err("客户端缺少可验证的会话写锁".into());
    }
    let coordination = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&coord)
        .map_err(err)?;
    if !lock_available(coordination.try_lock_shared())? {
        return Ok(false);
    }
    let lock = dir.join(format!("{thread}.lock"));
    if lock.try_exists().map_err(err)? && !same_physical_path(&lock)? {
        return Err("Codex 写锁路径已变化".into());
    }
    let writer = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock)
        .map_err(err)?;
    if !lock_available(writer.try_lock())? {
        return Ok(false);
    }
    drop(coordination);
    if !same_physical_path(&path)? {
        return Err("Codex 会话路径已变化".into());
    }
    rewrite_idle_file(root, &path, thread, foreign)?;
    Ok(true)
}

// Old Deck versions cleared pendingDirectThread even for a compaction-only ledger.
fn legacy_threads(home: &Path) -> Result<std::collections::HashMap<String, String>> {
    use rusqlite::{Connection, OpenFlags};
    let mut threads = std::collections::HashMap::new();
    for entry in fs::read_dir(home).map_err(err)? {
        let entry = entry.map_err(err)?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("state_")
            || !name.ends_with(".sqlite")
            || !entry.file_type().map_err(err)?.is_file()
        {
            continue;
        }
        let db = Connection::open_with_flags(entry.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(err)?;
        let has_threads: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='threads')",
                [],
                |row| row.get(0),
            )
            .map_err(err)?;
        if !has_threads {
            continue;
        }
        let mut stmt = db.prepare("SELECT id FROM threads").map_err(err)?;
        for id in stmt.query_map([], |r| r.get::<_, String>(0)).map_err(err)? {
            let id = id.map_err(err)?;
            if thread_id(&id) != Some(id.as_str()) {
                continue;
            }
            for prefix in ["", "codex:", "codex-cli:"] {
                let hash = storage::digest(format!("session:{prefix}{id}").as_bytes());
                threads.insert(hash[..32].to_owned(), id.clone());
            }
        }
    }
    Ok(threads)
}

impl Pilot {
    pub(in crate::core) fn repair_direct_threads(&self) -> Result<()> {
        if self.settings.client_enabled["codex"] == false {
            return Ok(());
        }
        self.repair_direct_threads_now()
    }
    pub(in crate::core) fn repair_direct_threads_now(&self) -> Result<()> {
        let dir = self.root.join("continuations");
        if !dir.try_exists().map_err(err)? {
            return Ok(());
        }
        let direct = self
            .selected()
            .filter(|p| !self.codex_native_official(p) && !self.needs_gateway(p, "codex"))
            .map(owner);
        let known_api: HashSet<_> = self
            .settings
            .connections
            .iter()
            .filter(|p| {
                !p.official
                    && !p.oauth
                    && !official_accounts::is_official(&p.subscription_account_id)
            })
            .map(owner)
            .collect();
        let _guard = CACHE_LOCK.lock().map_err(err)?;
        let mut results = Vec::new();
        let mut legacy = None;
        for entry in fs::read_dir(&dir).map_err(err)? {
            let entry = entry.map_err(err)?;
            if !entry.file_type().map_err(err)?.is_dir() {
                continue;
            }
            let path = entry.path().join("owners.json");
            results.push((|| -> Result<()> {
                let Some(mut ledger) = load(&path)? else {
                    return Ok(());
                };
                let pending = thread_id(text(&ledger, "pendingDirectThread"));
                let check_local = ledger["directCheckpointsExpanded"] == false
                    || (ledger["directCheckpointsExpanded"].is_null()
                        && ledger["items"].as_object().is_some_and(|items| {
                            items.keys().any(|id| {
                                id.strip_prefix("ci_").is_some_and(|n| {
                                    !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
                                })
                            })
                        }));
                let thread = match pending {
                    Some(id) => id,
                    None if check_local => {
                        if legacy.is_none() {
                            legacy = Some(legacy_threads(&self.codex_home())?);
                        }
                        let Some(id) = legacy
                            .as_ref()
                            .and_then(|map| map.get(entry.file_name().to_str()?))
                        else {
                            return Ok(());
                        };
                        id
                    }
                    None => return Ok(()),
                };
                let foreign: HashSet<_> = ledger["seals"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(hash, seal)| {
                        if seal.get("kind").is_some() && seal["kind"] != "reasoning" {
                            return None;
                        }
                        let signer = text(seal, "owner");
                        let foreign = match direct.as_deref() {
                            Some(target) => !signer.is_empty() && signer != target,
                            None => {
                                seal["official"] == false
                                    || (seal["official"].is_null() && known_api.contains(signer))
                            }
                        };
                        foreign.then_some(hash.as_str())
                    })
                    .collect();
                if (check_local || !foreign.is_empty())
                    && !repair_file(&self.root, &self.codex_home(), thread, &foreign)
                        .map_err(|e| format!("会话 {thread}：{e}"))?
                {
                    // Keep the ledger pending until the rollout is present and idle.
                    return Ok(());
                }
                if check_local {
                    ledger["directCheckpointsExpanded"] = json!(true);
                }
                ledger
                    .as_object_mut()
                    .unwrap()
                    .remove("pendingDirectThread");
                write(&path, &ledger.to_string())
            })());
        }
        complete_independent(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn legacy_compaction_uses_the_exact_indexed_thread_scope() {
        let home = tempfile::tempdir().unwrap();
        Connection::open(home.path().join("state_obsolete.sqlite")).unwrap();
        let db = Connection::open(home.path().join("state_5.sqlite")).unwrap();
        let id = "01234567-1111-2222-3333-123456789abc";
        db.execute("CREATE TABLE threads(id TEXT)", []).unwrap();
        db.execute("INSERT INTO threads VALUES (?1)", [id]).unwrap();
        let mapped = legacy_threads(home.path()).unwrap();
        for scope in [
            id.to_owned(),
            format!("codex:{id}"),
            format!("codex-cli:{id}"),
        ] {
            let hash = storage::digest(format!("session:{scope}").as_bytes());
            assert_eq!(mapped.get(&hash[..32]).map(String::as_str), Some(id));
        }
        assert_eq!(mapped.len(), 3);
    }

    #[test]
    fn deck_compaction_becomes_a_native_message_and_keeps_parallel_metadata() {
        let local = json!({"type":"compaction","id":"ci_1795122370881","encrypted_content":"xwxc1:aGVsbG8="});
        let native = json!({"type":"compaction","id":"ci_other","encrypted_content":"native-seal"});
        let row = json!({"type":"compacted","payload":{"replacement_history":[local,native],
            "replacement_history_metadata":[{"at":1},{"at":2}]}});
        let fixed = repair_row(&row.to_string(), false, "", &HashSet::new())
            .unwrap()
            .unwrap();
        let parsed: Value = serde_json::from_str(&fixed).unwrap();
        let items = &parsed["payload"]["replacement_history"];
        assert_eq!(items[0]["type"], "message");
        assert_eq!(items[0]["role"], "user");
        assert_eq!(items[0]["content"][0]["type"], "input_text");
        assert!(items[0]["content"][0]["text"]
            .as_str()
            .unwrap()
            .ends_with("hello"));
        assert!(items[0].get("encrypted_content").is_none() && items[0].get("id").is_none());
        assert_eq!(items[1], native);
        assert_eq!(
            parsed["payload"]["replacement_history_metadata"],
            row["payload"]["replacement_history_metadata"]
        );
        assert!(repair_row(&fixed, false, "", &HashSet::new())
            .unwrap()
            .is_none());
        let bad = json!({"type":"response_item","payload":{"type":"compaction","encrypted_content":"xwxc1:!"}});
        assert!(repair_row(&bad.to_string(), false, "", &HashSet::new()).is_err());
    }

    #[test]
    fn repair_requires_idle_native_writer_and_keeps_original_for_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(tmp.path()).unwrap();
        let thread = "01234567-1111-2222-3333-123456789abc";
        let sessions = home.join("sessions");
        let locks = home.join("thread-writer-locks");
        fs::create_dir(&sessions).unwrap();
        fs::create_dir(&locks).unwrap();
        fs::File::create(locks.join(".coordination.lock")).unwrap();
        let lock = fs::File::create(locks.join(format!("{thread}.lock"))).unwrap();
        lock.lock().unwrap();
        let path = sessions.join("original.jsonl");
        let foreign_item =
            json!({"type":"reasoning","id":"rs_a","encrypted_content":"foreign","summary":[]});
        let retained =
            json!({"type":"reasoning","id":"rs_a","encrypted_content":"unknown","summary":[]});
        let mut summary = foreign_item.clone();
        summary["summary"] = json!([{"type":"summary_text","text":"readable"}]);
        let original=[
            json!({"type":"session_meta","payload":{"id":thread}}),
            json!({"type":"response_item","payload":foreign_item}),
            json!({"type":"response_item","payload":retained}),
            json!({"type":"compacted","payload":{"replacement_history":[foreign_item,summary,retained]}}),
            json!({"type":"response_item","payload":{"type":"message","content":"keep"}}),
        ].map(|r|r.to_string()).join("\n")+"\n";
        fs::write(&path, &original).unwrap();
        let db = Connection::open(home.join("state_5.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT,rollout_path TEXT)")
            .unwrap();
        db.execute(
            "INSERT INTO threads VALUES (?1,?2)",
            [thread, path.to_str().unwrap()],
        )
        .unwrap();
        let hash = storage::digest(b"foreign");
        let foreign = HashSet::from([hash.as_str()]);
        assert!(!repair_file(&home, &home, thread, &foreign).unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert!(!home.join("codex-history-backups").exists());
        drop(lock);
        let coordination = fs::File::open(locks.join(".coordination.lock")).unwrap();
        coordination.lock().unwrap();
        assert!(!repair_file(&home, &home, thread, &foreign).unwrap());
        drop(coordination);
        fs::remove_file(&path).unwrap();
        assert!(!repair_file(&home, &home, thread, &foreign).unwrap());
        assert!(!path.exists());
        assert!(!home.join("codex-history-backups").exists());
        fs::write(&path, &original).unwrap();
        assert!(repair_file(&home, &home, thread, &foreign).unwrap());
        let updated = fs::read_to_string(&path).unwrap();
        assert!(!updated.contains("foreign"));
        assert!(updated.contains("readable") && updated.contains("keep"));
        assert_eq!(updated.matches("unknown").count(), 2);
        let backup = home
            .join("codex-history-backups")
            .join(thread)
            .join(format!("{}.jsonl", storage::digest(original.as_bytes())));
        assert_eq!(fs::read_to_string(&backup).unwrap(), original);
        repair_file(&home, &home, thread, &foreign).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), updated);
        assert_eq!(fs::read_dir(backup.parent().unwrap()).unwrap().count(), 1);
    }
}
