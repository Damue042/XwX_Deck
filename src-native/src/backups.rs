//! Backup history exposes owned archives, never active recovery journals.
use super::*;

struct Record {
    path: PathBuf,
    title: &'static str,
    kind: &'static str,
    at: u64,
}
fn regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && !m.file_type().is_symlink())
        && same_physical_path(path).unwrap_or(false)
}
fn kind(name: &str) -> Option<(&'static str, &'static str)> {
    if name.starts_with("settings-") && name.ends_with(".json") {
        Some(("应用设置", "settings"))
    } else if name.starts_with("config-backup-") && name.ends_with(".toml") {
        Some(("ChatGPT 配置", "codex"))
    } else if name.starts_with("desktop-migration-") || name.starts_with("legacy-recovery-desktop-")
    {
        Some(("Claude Desktop 配置", "archive"))
    } else if name.starts_with("claude-environment-before-") {
        Some(("Claude 配置", "archive"))
    } else {
        None
    }
}
fn settings_value(source: &str) -> Result<Settings> {
    let mut value: Value = serde_json::from_str(source).map_err(err)?;
    if !value.is_object() {
        return Err("备份不是有效设置，原配置未修改".into());
    }
    if value.get("connections").is_none() && value["providers"]["connections"].is_array() {
        value["connections"] = value["providers"]["connections"].clone();
        value["selected"] = value["providers"]["selected"].clone();
    }
    if !value["connections"].is_array() || !value["selected"].is_object() {
        return Err("备份格式不支持直接恢复，请打开位置查看".into());
    }
    serde_json::from_value(value).map_err(err)
}
fn backup_reason(name: &str) -> &'static str {
    if name.starts_with("settings-import-") {
        "导入配置前自动备份"
    } else if name.starts_with("settings-before-restore-") {
        "恢复配置前自动备份"
    } else if name.starts_with("settings-backup-") {
        "修改设置前自动备份"
    } else if name.starts_with("config-backup-") {
        "修改 ChatGPT 配置前自动备份"
    } else if name.starts_with("desktop-migration-") || name.starts_with("legacy-recovery-desktop-")
    {
        "迁移桌面端配置前备份"
    } else if name.starts_with("claude-environment-before-") {
        "清理环境变量前备份"
    } else if name.starts_with("xwxdeck-reset-backup-") {
        "重置应用前完整备份"
    } else {
        "配置变更前自动备份"
    }
}

fn sanitize_url_display(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    if let Some((scheme, rest)) = without_query.split_once("://") {
        let cleaned = match rest.split_once('@') {
            Some((_, after_at)) => after_at,
            None => rest,
        };
        format!("{scheme}://{cleaned}")
    } else {
        without_query.to_owned()
    }
}

fn summarize_backup(kind: &str, name: &str, source: Option<&str>) -> (String, Vec<String>) {
    match kind {
        "settings" => {
            let Some(raw) = source else {
                return ("无法读取备份内容".into(), vec![]);
            };
            let Ok(value) = serde_json::from_str::<Value>(raw) else {
                return ("备份文件格式损坏".into(), vec![]);
            };
            let connections = value["connections"]
                .as_array()
                .or_else(|| value["providers"]["connections"].as_array());
            let selected = value["selected"]
                .as_object()
                .or_else(|| value["providers"]["selected"].as_object());
            let mut names = vec![];
            let mut by_id = std::collections::HashMap::<String, String>::new();
            if let Some(rows) = connections {
                for row in rows {
                    let display = row["displayName"].as_str().unwrap_or("").trim().to_owned();
                    if let Some(id) = row["id"].as_str() {
                        if !display.is_empty() {
                            by_id.insert(id.to_owned(), display.clone());
                        }
                    }
                    if !display.is_empty() {
                        names.push(display);
                    }
                }
            }
            let summary = if names.is_empty() {
                "未配置模型服务".into()
            } else if names.len() <= 3 {
                format!("含 {} 个服务（{}）", names.len(), names.join("、"))
            } else {
                format!("含 {} 个服务（{} 等）", names.len(), names[..3].join("、"))
            };
            let mut details = vec![];
            if !names.is_empty() {
                let shown: Vec<&str> = names.iter().take(8).map(String::as_str).collect();
                let suffix = if names.len() > 8 {
                    format!(" 等共 {} 个", names.len())
                } else {
                    String::new()
                };
                details.push(format!("模型服务：{}{}", shown.join("、"), suffix));
            }
            if let Some(sel) = selected {
                for (client, label) in [("claude", "Claude"), ("codex", "ChatGPT")] {
                    if let Some(id) = sel.get(client).and_then(Value::as_str) {
                        if let Some(provider_name) = by_id.get(id) {
                            details.push(format!("{label} 当前使用：{provider_name}"));
                        }
                    }
                }
            }
            (summary, details)
        }
        "codex" => {
            let Some(raw) = source else {
                return ("无法读取配置内容".into(), vec![]);
            };
            let Ok(parsed) = doc(raw) else {
                return ("配置文件格式损坏".into(), vec![]);
            };
            let model = parsed
                .get("model")
                .and_then(|item| item.as_str())
                .unwrap_or("")
                .trim()
                .to_owned();
            let provider = parsed
                .get("model_provider")
                .and_then(|item| item.as_str())
                .unwrap_or("")
                .trim()
                .to_owned();
            let is_official = provider.is_empty() || provider.eq_ignore_ascii_case("openai");
            let mut provider_label = if is_official {
                "官方登录".to_owned()
            } else {
                provider.clone()
            };
            let mut base_url = String::new();
            if !is_official {
                if let Some(table) = parsed
                    .get("model_providers")
                    .and_then(|item| item.as_table())
                    .and_then(|tbl| tbl.get(&provider))
                    .and_then(|item| item.as_table())
                {
                    if let Some(custom_name) = table.get("name").and_then(|item| item.as_str()) {
                        let trimmed = custom_name.trim();
                        if !trimmed.is_empty() {
                            provider_label = trimmed.to_owned();
                        }
                    }
                    if let Some(url) = table.get("base_url").and_then(|item| item.as_str()) {
                        base_url = sanitize_url_display(url);
                    }
                }
            }
            let summary = match (is_official, model.is_empty()) {
                (true, true) => "官方登录".into(),
                (true, false) => format!("官方登录，模型 {model}"),
                (false, true) => format!("连接 {provider_label}"),
                (false, false) => format!("连接 {provider_label}，模型 {model}"),
            };
            let mut details = vec![format!(
                "连接方式：{}",
                if is_official {
                    "ChatGPT 官方登录".to_owned()
                } else {
                    format!("自定义或中转服务（{provider_label}）")
                }
            )];
            if !model.is_empty() {
                details.push(format!("默认模型：{model}"));
            }
            if !base_url.is_empty() {
                details.push(format!("服务地址：{base_url}"));
            }
            (summary, details)
        }
        _ => {
            if name.starts_with("claude-environment-before-") {
                let mut var_names = vec![];
                if let Some(raw) = source {
                    if let Ok(value) = serde_json::from_str::<Value>(raw) {
                        if let Some(arr) = value["overrides"].as_array() {
                            for item in arr {
                                if let Some(var) = item["name"].as_str() {
                                    if !var.is_empty() {
                                        var_names.push(var.to_owned());
                                    }
                                }
                            }
                        } else if let Some(obj) = value.as_object() {
                            for key in obj.keys() {
                                if key.bytes().all(|b| {
                                    b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'
                                }) {
                                    var_names.push(key.clone());
                                }
                            }
                        }
                    }
                }
                let summary = if var_names.is_empty() {
                    "原系统环境变量存档".into()
                } else {
                    format!("含 {} 项原环境变量记录", var_names.len())
                };
                let mut details = vec![];
                if !var_names.is_empty() {
                    details.push(format!("记录变量名：{}", var_names.join("、")));
                }
                details.push("仅作留底参考，不支持一键恢复".into());
                (summary, details)
            } else if name.starts_with("xwxdeck-reset-backup-") {
                (
                    "重置前的完整数据目录存档".into(),
                    vec!["可打开目录查看重置前保存的原文件".into()],
                )
            } else {
                (
                    "原桌面端配置存档".into(),
                    vec!["仅作留底查看，可打开目录查看原文件".into()],
                )
            }
        }
    }
}

fn restore_state(kind: &str, valid: bool, target_safe: bool) -> &'static str {
    if kind == "archive" {
        "unsupported"
    } else if !valid {
        "invalid-backup"
    } else if !target_safe {
        "unsafe-target"
    } else {
        "ready"
    }
}
impl Pilot {
    pub(super) fn backup_root(&self) -> PathBuf {
        data_storage::backup_storage_root()
            .unwrap_or_else(|| self.root.clone())
            .join("backups")
    }
    pub(super) fn save_backup(
        &self,
        prefix: &str,
        extension: &str,
        source: &str,
    ) -> Result<PathBuf> {
        if ![
            "settings-import",
            "settings-backup",
            "settings-before-restore",
            "config-backup",
            "desktop-migration",
        ]
        .contains(&prefix)
            || !["json", "toml"].contains(&extension)
        {
            return Err("备份类型无效".into());
        }
        let directory = data_storage::prepare_directory(&self.root, &self.backup_root())?;
        let mut nonce = [0u8; 8];
        getrandom::fill(&mut nonce).map_err(err)?;
        let nonce: String = nonce.iter().map(|byte| format!("{byte:02x}")).collect();
        let path = directory.join(format!("{prefix}-{}-{nonce}.{extension}", millis()));
        if path.exists() {
            return Err("备份位置已被占用，原文件未覆盖".into());
        }
        write(&path, source)?;
        credentials::private_permissions(&path, false)?;
        Ok(path)
    }
    fn backup_records(&self) -> Result<Vec<Record>> {
        let mut result = vec![];
        let mut directories = vec![
            self.root.clone(),
            self.root.join("codex"),
            self.root.join("backups"),
            self.backup_root(),
        ];
        directories.sort();
        directories.dedup();
        for directory in directories {
            if !directory.exists() {
                continue;
            }
            if !same_physical_path(&directory)? {
                continue;
            }
            for entry in fs::read_dir(directory).map_err(err)? {
                let entry = entry.map_err(err)?;
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                let Some((title, kind)) = kind(&name) else {
                    continue;
                };
                if !regular(&path) {
                    continue;
                }
                let at = entry
                    .metadata()
                    .map_err(err)?
                    .modified()
                    .map_err(err)?
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                result.push(Record {
                    path,
                    title,
                    kind,
                    at,
                });
            }
        }
        let mut parents = self
            .root
            .parent()
            .map(Path::to_path_buf)
            .into_iter()
            .collect::<Vec<_>>();
        if let Some(base) = data_storage::backup_storage_root() {
            parents.push(base.join("backups"));
        }
        parents.sort();
        parents.dedup();
        for parent in parents
            .into_iter()
            .filter(|p| same_physical_path(p).unwrap_or(false))
        {
            for entry in fs::read_dir(parent).map_err(err)? {
                let entry = entry.map_err(err)?;
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name
                    .strip_prefix("xwxdeck-reset-backup-")
                    .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    continue;
                }
                let path = entry.path();
                if !same_physical_path(&path)? || !regular(&path.join("job.json")) {
                    continue;
                }
                let Some(source) = read(&path.join("job.json"))? else {
                    continue;
                };
                let Ok(job) = serde_json::from_str::<Value>(&source) else {
                    continue;
                };
                if job["root"].as_str().map(Path::new) != Some(self.root.as_path()) {
                    continue;
                }
                let at = entry
                    .metadata()
                    .map_err(err)?
                    .modified()
                    .map_err(err)?
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                result.push(Record {
                    path,
                    title: "应用数据",
                    kind: "archive",
                    at,
                });
            }
        }
        result.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.path.cmp(&b.path)));
        Ok(result)
    }
    fn backup_target(&self, kind: &str) -> Option<PathBuf> {
        match kind {
            "settings" => Some(self.root.join("settings.json")),
            "codex" => Some(self.config_path()),
            _ => None,
        }
    }
    pub(super) fn backup_history(&self) -> Result<Value> {
        let mut target_info: std::collections::HashMap<&'static str, (bool, Option<String>)> =
            std::collections::HashMap::new();
        for kind in ["settings", "codex"] {
            let target = self.backup_target(kind);
            let safe = target
                .as_deref()
                .is_some_and(|path| fs::symlink_metadata(path).is_err() || regular(path));
            let digest = if safe {
                target
                    .as_deref()
                    .map(read)
                    .transpose()?
                    .flatten()
                    .map(|s| storage::digest(s.as_bytes()))
            } else {
                None
            };
            target_info.insert(kind, (safe, digest));
        }
        self.backup_records()?
            .into_iter()
            .map(|record| {
                let source = if record.path.is_file() {
                    read(&record.path)?
                } else {
                    None
                };
                let valid = source.as_deref().is_some_and(|s| match record.kind {
                    "settings" => settings_value(s).is_ok(),
                    "codex" => doc(s).is_ok(),
                    _ => false,
                });
                let (target_safe, target_digest) = target_info
                    .get(record.kind)
                    .map(|(safe, digest)| (*safe, digest.clone()))
                    .unwrap_or((false, None));
                let state = restore_state(record.kind, valid, target_safe);
                let source_digest = source.as_deref().map(|s| storage::digest(s.as_bytes()));
                let is_current = source_digest.is_some() && source_digest == target_digest;
                let file_name = record
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("");
                let reason = backup_reason(file_name);
                let (summary, details) =
                    summarize_backup(record.kind, file_name, source.as_deref());
                Ok(json!({
                    "id": storage::digest(record.path.to_string_lossy().as_bytes()),
                    "title": record.title,
                    "reason": reason,
                    "summary": summary,
                    "details": details,
                    "isCurrent": is_current,
                    "path": record.path,
                    "createdAt": record.at,
                    "canRestore": state == "ready",
                    "restoreState": state,
                    "sourceDigest": source_digest,
                    "targetDigest": target_digest
                }))
            })
            .collect::<Result<Vec<Value>>>()
            .map(|rows| json!(rows))
    }
    pub(crate) fn backup_folder(&self, id: &str) -> Result<PathBuf> {
        if id.is_empty() {
            return data_storage::prepare_directory(&self.root, &self.backup_root());
        }
        let record = self
            .backup_records()?
            .into_iter()
            .find(|r| storage::digest(r.path.to_string_lossy().as_bytes()) == id)
            .ok_or("备份已不存在，请刷新列表")?;
        Ok(record.path)
    }
    pub(super) fn restore_backup(&mut self, input: &Value) -> Result<Value> {
        let record = self
            .backup_records()?
            .into_iter()
            .find(|r| storage::digest(r.path.to_string_lossy().as_bytes()) == text(input, "id"))
            .ok_or("备份已不存在，请刷新列表")?;
        let target = self
            .backup_target(record.kind)
            .ok_or("此备份请通过打开位置查看")?;
        if fs::symlink_metadata(&target).is_ok() && !regular(&target) {
            return Err("目标路径包含链接，原配置未修改".into());
        }
        if !same_physical_path(target.parent().ok_or("配置路径无效")?)? {
            return Err("配置目录包含链接，原配置未修改".into());
        }
        let source = read(&record.path)?.ok_or("备份已不存在")?;
        let expected_source = text(input, "sourceDigest");
        if !expected_source.is_empty() && storage::digest(source.as_bytes()) != expected_source {
            return Err("备份文件已变化，请刷新后重试".into());
        }
        let before = read(&target)?;
        let mut next_settings = if record.kind == "settings" {
            Some(settings_value(&source)?)
        } else {
            doc(&source)?;
            None
        };
        let next = if let Some(settings) = next_settings.as_mut() {
            // Live storage handles retain their current data location.
            settings.trace_root = self.settings.trace_root.clone();
            settings.log_root = self.settings.log_root.clone();
            Self::settings_document(settings)?
        } else {
            source.clone()
        };
        let backup = before
            .as_deref()
            .map(|current| {
                self.save_backup(
                    if record.kind == "settings" {
                        "settings-before-restore"
                    } else {
                        "config-backup"
                    },
                    if record.kind == "settings" {
                        "json"
                    } else {
                        "toml"
                    },
                    current,
                )
            })
            .transpose()?;
        if read(&record.path)?.as_deref() != Some(&source) {
            return Err("恢复前备份文件发生变化，原文件和备份均保留".into());
        }
        file_write::retry_external_edit(|| {
            let latest = read(&target)?;
            write_checked(&target, latest.as_deref().unwrap_or(""), &next)
        })?;
        if let Some(settings) = next_settings {
            let snapshot: Value = serde_json::from_str(&next).map_err(err)?;
            self.settings = settings;
            self.settings_problem = None;
            *self.settings_source.lock().map_err(err)? = Some(next);
            *self.settings_intent_snapshot.lock().map_err(err)? = snapshot;
        }
        Ok(json!({"backupPath":backup,"restored":true}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_excludes_live_recovery_journals() {
        for name in [
            "desktop-ledger.json",
            "desktop-recovery.json",
            "claude-desktop-sync-state.json",
            "settings.json",
            "auth.json",
        ] {
            assert!(kind(name).is_none());
        }
        assert_eq!(
            kind("settings-backup-1.json"),
            Some(("应用设置", "settings"))
        );
        assert_eq!(
            kind("config-backup-1.toml"),
            Some(("ChatGPT 配置", "codex"))
        );
    }
    #[test]
    fn old_settings_require_real_configuration_schema() {
        assert!(settings_value("{}").is_err());
        assert!(settings_value(r#"{"providers":{"connections":[],"selected":{}}}"#).is_ok());
        assert!(settings_value(r#"{"connections":[],"selected":{}}"#).is_ok());
    }
    #[test]
    fn restore_reasons_preserve_format_and_target_failures() {
        assert_eq!(restore_state("archive", false, false), "unsupported");
        assert_eq!(restore_state("settings", false, true), "invalid-backup");
        assert_eq!(restore_state("codex", true, false), "unsafe-target");
        assert_eq!(restore_state("settings", true, true), "ready");
        assert_eq!(restore_state("codex", true, true), "ready");
    }

    #[test]
    fn backup_summaries_describe_contents_without_leaking_secrets() {
        let settings_json = r#"{
            "connections": [
                {"id": "p1", "displayName": "Relay", "bearerToken": "sk-secret-123"},
                {"id": "p2", "displayName": "DeepSeek", "bearerToken": "sk-secret-456"}
            ],
            "selected": {"claude": "p1", "codex": "p2"}
        }"#;
        let (summary, details) =
            summarize_backup("settings", "settings-import-1.json", Some(settings_json));
        assert!(summary.contains("Relay"));
        assert!(summary.contains("DeepSeek"));
        assert!(!summary.contains("sk-secret"));
        assert!(details.iter().all(|line| !line.contains("sk-secret")));
        assert_eq!(
            backup_reason("settings-import-1.json"),
            "导入配置前自动备份"
        );

        let codex_toml = r#"
model = "gpt-5.4"
model_provider = "relay"
[model_providers.relay]
name = "公司中转"
base_url = "https://user:pass@relay.example/v1?token=abc"
experimental_bearer_token = "sk-top-secret"
"#;
        let (codex_summary, codex_details) =
            summarize_backup("codex", "config-backup-1.toml", Some(codex_toml));
        assert!(codex_summary.contains("公司中转"));
        assert!(codex_summary.contains("gpt-5.4"));
        assert!(codex_details
            .iter()
            .all(|line| !line.contains("sk-top-secret")));
        assert!(codex_details.iter().all(|line| !line.contains("pass@")));
        assert!(codex_details.iter().all(|line| !line.contains("token=abc")));
    }
}
