//! Staged writes recheck the captured source after fsync and before replacement.
//! This detects cooperative external edits; editors do not share an OS-wide CAS.
use super::*;
use std::io::Write;

// Active edits compute their temporary direct configuration and their final
// Gateway overlay in this task. Other requests always read the live file.
struct LiveConfig {
    client: &'static str,
    path: PathBuf,
    versions: std::cell::RefCell<Option<(String, String)>>,
}
tokio::task_local! { static LIVE_CONFIG: Vec<LiveConfig>; }

pub(super) async fn with_live_configs<T>(
    codex: PathBuf,
    claude: Option<PathBuf>,
    action: impl std::future::Future<Output = T>,
) -> T {
    let configs = [("codex", Some(codex)), ("claude", claude)]
        .into_iter()
        .filter_map(|(client, path)| {
            Some(LiveConfig {
                client,
                path: path?,
                versions: Default::default(),
            })
        })
        .collect();
    LIVE_CONFIG.scope(configs, action).await
}

pub(super) fn live_read(path: &Path) -> Option<String> {
    LIVE_CONFIG
        .try_with(|configs| {
            let config = configs.iter().find(|config| path == config.path)?;
            config
                .versions
                .borrow()
                .as_ref()
                .map(|(_, current)| current.clone())
        })
        .ok()
        .flatten()
}

fn live_write(path: &Path, expected: Option<&str>, updated: &str) -> Option<Result<()>> {
    LIVE_CONFIG
        .try_with(|configs| {
            let config = configs.iter().find(|config| path == config.path)?;
            Some((|| {
                let mut versions = config.versions.borrow_mut();
                if versions.is_none() {
                    let old = read_disk(path)?.unwrap_or_default();
                    *versions = Some((old.clone(), old));
                }
                let (_, current) = versions.as_mut().unwrap();
                if expected.is_some_and(|old| old != current) {
                    return Err("配置在写入前被其他软件修改，用户文件已保留".into());
                }
                *current = updated.to_string();
                Ok(())
            })())
        })
        .ok()
        .flatten()
}

// Replay only the edited keys on top of external changes made while the
// route was being prepared. Independent provider tables stay untouched.
fn merge_changes(
    current: &mut dyn toml_edit::TableLike,
    before: &dyn toml_edit::TableLike,
    after: &dyn toml_edit::TableLike,
) {
    for (key, _) in before.iter() {
        if !after.contains_key(key) {
            current.remove(key);
        }
    }
    for (key, item) in after.iter() {
        if semantic(before.get(key)) == semantic(Some(item)) {
            continue;
        }
        if let (Some(now), Some(next)) = (
            current.get_mut(key).and_then(Item::as_table_like_mut),
            item.as_table_like(),
        ) {
            let empty = toml_edit::Table::new();
            let old = before
                .get(key)
                .and_then(Item::as_table_like)
                .unwrap_or(&empty);
            merge_changes(now, old, next);
        } else {
            current.insert(key, item.clone());
        }
    }
}
pub(super) fn publish_live_configs(backup: impl Fn(&str, &str) -> Result<()>) -> Result<()> {
    LIVE_CONFIG
        .try_with(|configs| {
            complete_independent(configs.iter().map(|config| {
                let versions = config.versions.borrow();
                let Some((before, desired)) = versions.as_ref() else {
                    return Ok(());
                };
                retry_external_edit(|| {
                    let current = read_disk(&config.path)?.unwrap_or_default();
                    let mut merged = desired.clone();
                    if current != *before {
                        backup(config.client, &current)?;
                        if config.client == "claude" {
                            merged = client_repair::claude_owned(&current, desired)?;
                        } else if let (Ok(mut actual), Ok(original), Ok(next)) =
                            (doc(&current), doc(before), doc(desired))
                        {
                            merge_changes(
                                actual.as_table_mut(),
                                original.as_table(),
                                next.as_table(),
                            );
                            // Routing fields may have been modified even if their desired
                            // value, including the stable listener URL, did not change.
                            for key in [
                                "model_provider",
                                "model",
                                "openai_base_url",
                                "chatgpt_base_url",
                                "model_catalog_json",
                                "model_context_window",
                            ] {
                                if let Some(item) = next.get(key) {
                                    set_codex_field(&mut actual, key, item.clone())
                                } else {
                                    actual.remove(key);
                                }
                            }
                            let provider = next
                                .get("model_provider")
                                .and_then(Item::as_str)
                                .unwrap_or("openai");
                            for id in [provider, "xwx_deck"] {
                                if id == "openai" {
                                    if let Some(table) = actual
                                        .get_mut("model_providers")
                                        .and_then(Item::as_table_like_mut)
                                    {
                                        table.remove("openai");
                                    }
                                    continue;
                                }
                                for key in CODEX_PROVIDER_FIELDS {
                                    if let Some(item) = provider_field(&next, id, key) {
                                        set_codex_provider_field(&mut actual, id, key, item.clone())
                                    } else if let Some(table) = actual
                                        .get_mut("model_providers")
                                        .and_then(|p| p.get_mut(id))
                                        .and_then(Item::as_table_like_mut)
                                    {
                                        table.remove(key);
                                    }
                                }
                            }
                            merged = actual.to_string();
                        }
                    }
                    staged(&config.path, Some(&current), &merged, || {})
                })
            }))
        })
        .unwrap_or(Ok(()))
}

pub(super) fn retry_external_edit<T>(mut action: impl FnMut() -> Result<T>) -> Result<T> {
    const MAX_RETRIES: usize = 8;
    for attempt in 0..=MAX_RETRIES {
        match action() {
            Err(error)
                if attempt < MAX_RETRIES
                    && error.starts_with("配置在")
                    && error.contains("其他软件修改") =>
            {
                std::thread::sleep(Duration::from_millis((attempt as u64 + 1) * 10));
            }
            result => return result,
        }
    }
    unreachable!()
}

pub(super) fn write(path: &Path, content: &str) -> Result<()> {
    live_write(path, None, content).unwrap_or_else(|| staged(path, None, content, || {}))
}
pub(super) fn write_checked(path: &Path, expected: &str, updated: &str) -> Result<()> {
    live_write(path, Some(expected), updated)
        .unwrap_or_else(|| staged(path, Some(expected), updated, || {}))
}
fn staged(
    path: &Path,
    expected: Option<&str>,
    content: &str,
    before_replace: impl FnOnce(),
) -> Result<()> {
    let source = read_disk(path)?;
    if expected.is_some_and(|expected| source.as_deref().unwrap_or_default() != expected) {
        return Err("配置在写入前被其他软件修改，用户文件已保留".into());
    }
    let private = credentials::prepare_private_write(path)?;
    let content = credentials::encode(path, content)?;
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut nonce).map_err(err)?;
    let suffix: String = nonce.iter().map(|byte| format!("{byte:02x}")).collect();
    let temporary = path.with_extension(format!("{suffix}.pilot-tmp"));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            "临时文件已存在，保留现场"
        } else {
            "无法创建写入临时文件，已保留原文件和现有现场"
        }
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(err)?;
    }
    if private {
        credentials::private_permissions(&temporary, false)?;
    }
    file.write_all(content.as_bytes()).map_err(err)?;
    file.sync_all().map_err(err)?;
    drop(file);
    before_replace();
    let result = (|| -> Result<()> {
        if read_disk(path)? != source {
            Err("配置在准备替换时被其他软件修改，用户文件已保留".into())
        } else {
            fs::rename(&temporary, path).map_err(err)?;
            #[cfg(unix)]
            if let Some(parent) = path.parent() {
                fs::File::open(parent)
                    .and_then(|file| file.sync_all())
                    .map_err(err)?;
            }
            Ok(())
        }
    })();
    if result.is_err() && fs::read(&temporary).is_ok_and(|bytes| bytes == content.as_bytes()) {
        let _ = fs::remove_file(&temporary);
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn provider_switch_never_exposes_staged_direct_route() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.toml");
        let live = "model='old'\nopenai_base_url='http://127.0.0.1:51234'\n";
        let direct = "model='third-party'\n";
        let next = live.replace("old", "new");
        fs::write(&path, live).unwrap();
        with_live_configs(path.clone(), None, async {
            write_checked(&path, live, direct).unwrap();
            assert_eq!(read(&path).unwrap().as_deref(), Some(direct));
            tokio::task::yield_now().await;
            assert_eq!(fs::read_to_string(&path).unwrap(), live);
            let external = live.replace("51234", "61000") + "[local]\nkeep=true\n";
            fs::write(&path, &external).unwrap();
            write_checked(&path, direct, &next).unwrap();
            publish_live_configs(|_, saved| {
                assert_eq!(saved, external);
                Ok(())
            })
            .unwrap();
        })
        .await;
        let applied = doc(&fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(applied["model"].as_str(), Some("new"));
        assert_eq!(
            applied["openai_base_url"].as_str(),
            Some("http://127.0.0.1:51234")
        );
        assert_eq!(applied["local"]["keep"].as_bool(), Some(true));
    }

    #[tokio::test]
    async fn claude_selection_commits_despite_an_independent_codex_write_failure() {
        let root = tempfile::tempdir().unwrap();
        let codex = root.path().join("config.toml");
        let claude = root.path().join("settings.json");
        let old = r#"{"env":{"ANTHROPIC_BASE_URL":"http://localhost/old"}}"#;
        let direct = r#"{"env":{"ANTHROPIC_BASE_URL":"https://example.invalid"}}"#;
        let new = r#"{"env":{"ANTHROPIC_BASE_URL":"http://localhost/new"}}"#;
        fs::write(&codex, "model='a'").unwrap();
        fs::write(&claude, old).unwrap();
        with_live_configs(codex.clone(), Some(claude.clone()), async {
            write_checked(&claude, old, direct).unwrap();
            assert_eq!(fs::read_to_string(&claude).unwrap(), old);
            write_checked(&claude, direct, new).unwrap();
            write_checked(&codex, "model='a'", "model='b'").unwrap();
            fs::remove_file(&codex).unwrap();
            fs::create_dir(&codex).unwrap();
            fs::write(
                &claude,
                r#"{"permissions":{"allow":["Read"]},"env":{"PERSONAL":"keep"}}"#,
            )
            .unwrap();
            assert!(publish_live_configs(|_, _| Ok(())).is_err());
        })
        .await;
        let result: Value = serde_json::from_str(&fs::read_to_string(claude).unwrap()).unwrap();
        assert_eq!(result["env"]["ANTHROPIC_BASE_URL"], "http://localhost/new");
        assert_eq!(result["env"]["PERSONAL"], "keep");
        assert_eq!(result["permissions"]["allow"][0], "Read");
    }

    #[test]
    fn changes_during_staging_are_preserved() {
        let root =
            std::env::temp_dir().join(format!("xwxdeck-write-{}-{}", std::process::id(), millis()));
        fs::create_dir(&root).unwrap();
        let path = root.join("client.toml");
        fs::write(&path, "before").unwrap();
        let result = staged(&path, Some("before"), "ours", || {
            fs::write(&path, "external-newer").unwrap();
        });
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "external-newer");
        assert!(!path.with_extension("pilot-tmp").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn foreign_staging_file_and_initial_drift_are_preserved() {
        let root = std::env::temp_dir().join(format!(
            "xwxdeck-write-conflict-{}-{}",
            std::process::id(),
            millis()
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("client.toml");
        fs::write(&path, "before").unwrap();
        let temporary = path.with_extension("pilot-tmp");
        fs::write(&temporary, "foreign").unwrap();
        write_checked(&path, "before", "ours").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "ours");
        assert_eq!(fs::read_to_string(&temporary).unwrap(), "foreign");
        fs::remove_file(&temporary).unwrap();
        assert!(write_checked(&path, "older", "ours").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "ours");
        write_checked(&path, "ours", "ours").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "ours");
        fs::remove_dir_all(root).unwrap();
    }
}
