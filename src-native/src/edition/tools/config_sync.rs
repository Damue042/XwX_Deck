//! Sync selected directories. Keep only managed target paths and reversible field backups.
//! The journal verifies interrupted writes; previews never write client files.
use super::*;
#[path = "sync_adapters.rs"]
mod adapters;
#[path = "sync_plan.rs"]
mod plan;
#[path = "sync_project.rs"]
mod project;
#[path = "sync_transaction.rs"]
mod transaction;
#[path = "sync_workspace.rs"]
mod workspace;
use std::collections::{HashMap, HashSet};
#[derive(Clone)]
pub struct Sync {
    root: PathBuf,
    isolated: bool,
    queue: Arc<tokio::sync::Mutex<()>>,
    progress: Arc<std::sync::Mutex<Value>>,
}
fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}
fn strings(v: &Value) -> Vec<String> {
    let mut seen = HashSet::new();
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| seen.insert((*s).to_owned()))
        .map(str::to_owned)
        .collect()
}
fn target_migration(raw: &str) -> String {
    let clean = raw.trim().trim_end_matches(['/', '\\']);
    let lower = clean.to_lowercase();
    if [
        "/.claude",
        "/.codex",
        "/.agents",
        "\\.claude",
        "\\.codex",
        "\\.agents",
    ]
    .iter()
    .any(|suffix| lower.ends_with(suffix))
    {
        return clean
            .rsplit_once(['/', '\\'])
            .map(|(parent, _)| {
                if parent.is_empty() {
                    "~".to_string()
                } else {
                    parent.to_string()
                }
            })
            .unwrap_or_else(|| "~".into());
    }
    if clean.starts_with('~') || clean.starts_with("%USERPROFILE%") || clean.starts_with("${HOME}")
    {
        clean.into()
    } else {
        "~".into()
    }
}
fn profile_id(item: &Value, index: usize) -> String {
    format!(
        "migrated-{}",
        &digest(format!("{index}:{}", item).as_bytes())[..20]
    )
}
fn normalize(input: &Value) -> Value {
    let mut profiles = vec![];
    let mut seen = HashSet::new();
    if input["profiles"].as_array().is_none() && input["targets"].is_array() {
        for (i, t) in input["targets"].as_array().unwrap().iter().enumerate() {
            if t["enabled"] == false || text(t, "path").trim().is_empty() {
                continue;
            }
            let client = if t["client"] == "claude" {
                "claude"
            } else {
                "codex"
            };
            let target = text(t, "path");
            let target = if target.starts_with('~')
                || target.contains(".claude")
                || target.contains(".codex")
                || target.contains(".agents")
            {
                target_migration(target)
            } else {
                target.into()
            };
            profiles.push(json!({"id":profile_id(t,i),"name":if client=="claude"{"Claude"}else{"ChatGPT"},"sources":strings(&input["sources"]),"target":target,"targets":{"claude":client=="claude","codex":client=="codex"}}));
        }
    } else {
        for (i, item) in input["profiles"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if !item.is_object() {
                continue;
            }
            let raw_id = text(item, "id").trim();
            let id = if raw_id.is_empty() || !seen.insert(raw_id.to_string()) {
                profile_id(item, i)
            } else {
                raw_id.into()
            };
            seen.insert(id.clone());
            let sources = strings(&item["sources"]);
            let target = if input["version"] != 5 && item["scope"] == "user" {
                target_migration(text(item, "target"))
            } else {
                text(item, "target").trim().to_owned()
            };
            let name = text(item, "name").trim();
            let name = if name.is_empty() { "新配置" } else { name };
            let mut targets = json!({"claude":item["targets"]["claude"]!=false,"codex":item["targets"]["codex"]!=false});
            if item["targets"]["antigravity"] == true {
                targets["antigravity"] = json!(true);
            }
            profiles.push(
                json!({"id":id,"name":name,"sources":sources,"target":target,"targets":targets}),
            );
        }
    }
    if profiles.is_empty() {
        profiles.push(json!({"id":"default","name":"新配置","sources":[],"target":"","targets":{"claude":true,"codex":true}}));
    }
    let active = text(input, "activeProfileId");
    let selected = profiles
        .iter()
        .find(|p| p["id"] == active)
        .unwrap_or(&profiles[0])["id"]
        .clone();
    let mut config = json!({"version":5,"activeProfileId":selected,"profiles":profiles,"autoSync":input["autoSync"] != false});
    // An absent table follows the shipped defaults; only an explicit user table is stored.
    if let Some(table) = adapters::ModelMappingTable::from_value(&input["modelMapping"]) {
        config["modelMapping"] = json!(table);
    }
    config
}
/// Adds the shipped mapping for display. It is never written back as a user choice.
pub fn with_defaults(mut config: Value) -> Value {
    config["defaultModelMapping"] = json!(adapters::default_model_mapping());
    config
}
pub fn model_mapping(config: &Value) -> adapters::ModelMappingTable {
    adapters::ModelMappingTable::from_value(&config["modelMapping"])
        .unwrap_or_else(|| adapters::default_model_mapping().clone())
}
impl Sync {
    pub fn new(root: PathBuf, isolated: bool) -> Self {
        Self {
            root,
            isolated,
            queue: Arc::new(tokio::sync::Mutex::new(())),
            progress: Arc::new(std::sync::Mutex::new(Value::Null)),
        }
    }
    pub fn progress(&self) -> Value {
        self.progress.lock().unwrap().clone()
    }
    fn report_progress(
        &self,
        phase: &str,
        profile: &str,
        token: &Value,
        completed: usize,
        total: usize,
    ) {
        let mut progress = self.progress.lock().unwrap();
        if phase == "planning" {
            *progress = json!({"profileId":profile,"progressId":token,"entries":{}});
        }
        progress["phase"] = json!(phase);
        progress["completed"] = json!(completed);
        progress["total"] = json!(total);
    }
    fn report_entry_progress(&self, path: &Path, state: &str) {
        self.progress.lock().unwrap()["entries"][path.to_string_lossy().as_ref()] = json!(state);
    }
    pub fn path(&self) -> PathBuf {
        self.root.join("config-sync.json")
    }
    pub fn read_config(&self) -> Result<Value> {
        let source = read(&self.path())?;
        let value = match source.as_ref() {
            Some(s) => {
                serde_json::from_str::<Value>(s).map_err(|_| "同步配置损坏，原文件已保留")?
            }
            None => Value::Null,
        };
        Ok(normalize(&value))
    }
    fn expand(&self, raw: &str) -> Result<PathBuf> {
        let home = if self.isolated {
            self.root.join("home")
        } else {
            PathBuf::from(
                std::env::var("HOME")
                    .or_else(|_| std::env::var("USERPROFILE"))
                    .map_err(|_| "无法确定用户目录")?,
            )
        };
        let path = if raw == "~" || raw == "%USERPROFILE%" || raw == "${HOME}" {
            home
        } else if let Some(suffix) = raw
            .strip_prefix("~/")
            .or_else(|| raw.strip_prefix("${HOME}/"))
            .or_else(|| raw.strip_prefix("%USERPROFILE%/"))
        {
            home.join(suffix)
        } else {
            PathBuf::from(raw)
        };
        if !path.is_absolute()
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err("同步路径必须为绝对路径，不能包含上级目录".into());
        }
        if self.isolated && !path.starts_with(&self.root) {
            return Err("测试同步路径越出隔离目录".into());
        }
        let path: PathBuf = path.components().collect();
        // Resolve the nearest existing ancestor once. Its complete physical
        // path detects redirects anywhere above it, including Windows junctions.
        // Missing descendants have no filesystem links to inspect yet.
        for parent in path.ancestors() {
            match fs::symlink_metadata(parent) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() || !same_physical_path(parent)? {
                        return Err("同步目录不能经过符号链接".into());
                    }
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(err(error)),
            }
        }
        Ok(path)
    }
    fn validate(&self, config: &Value) -> Result<()> {
        for profile in config["profiles"].as_array().unwrap() {
            let target = text(profile, "target");
            if target.is_empty() {
                continue;
            }
            let root = self.expand(target)?;
            let sources = strings(&profile["sources"])
                .into_iter()
                .map(|s| self.expand(&s))
                .collect::<Result<Vec<_>>>()?;
            for (client, leaves) in [
                ("claude", vec![".claude", "CLAUDE.md"]),
                ("codex", vec![".agents", ".codex", "AGENTS.md"]),
                ("antigravity", vec![".agents", "AGENTS.md"]),
            ] {
                if profile["targets"][client] != true {
                    continue;
                }
                for leaf in leaves {
                    let path = root.join(leaf);
                    if sources
                        .iter()
                        .any(|s| s == &root || s.starts_with(&path) || path.starts_with(s))
                    {
                        return Err("来源目录不能与实际写入目录重叠".into());
                    }
                }
            }
        }
        Ok(())
    }
    pub async fn save(&self, input: Value) -> Result<Value> {
        let _guard = self.queue.lock().await;
        let config = normalize(&input);
        self.validate(&config)?;
        let source = read(&self.path())?;
        if let Some(ref source) = source {
            if !self.root.join("config-sync-before-native.json").exists() {
                write(&self.root.join("config-sync-before-native.json"), source)?;
            }
        }
        write_checked(
            &self.path(),
            source.as_deref().unwrap_or(""),
            &serde_json::to_string_pretty(&config).map_err(err)?,
        )?;
        Ok(with_defaults(config))
    }
    pub fn open_path(&self, input: &Value) -> Result<PathBuf> {
        let config = self.read_config()?;
        let profile = config["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == input["profileId"])
            .ok_or("同步配置不存在")?;
        let path = self.expand(text(input, "filePath"))?;
        let roots = strings(&profile["sources"])
            .into_iter()
            .chain([text(profile, "target").to_owned()])
            .filter(|s| !s.is_empty())
            .map(|s| self.expand(&s))
            .collect::<Result<Vec<_>>>()?;
        if !roots.iter().any(|root| path.starts_with(root)) || !path.exists() {
            return Err("只能打开当前配置中存在的源文件或目标文件".into());
        }
        Ok(path)
    }
}
/// Path, size and modification time of every file the planner would read.
/// Directory entries already carry this metadata on Windows, so a scan makes
/// one listing call per directory. Entry hashes are added, so listing order
/// does not matter and nothing is sorted.
fn source_signature(sources: &[PathBuf]) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let entry_hash = |path: &Path, len: u64, modified: Option<std::time::SystemTime>| {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        (path, len, modified).hash(&mut hash);
        hash.finish()
    };
    let mut total = 0u64;
    let mut pending = vec![];
    for source in sources {
        if source.is_dir() {
            pending.push(source.clone());
        } else {
            total = total.wrapping_add(entry_hash(source, u64::MAX, None));
        }
    }
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).ok()?.flatten() {
            if plan::ignored(&entry.file_name().to_string_lossy()) {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.file_type().is_symlink() {
                continue;
            }
            if metadata.is_dir() {
                pending.push(entry.path());
            } else if metadata.is_file() {
                total = total.wrapping_add(entry_hash(
                    &entry.path(),
                    metadata.len(),
                    metadata.modified().ok(),
                ));
            }
        }
    }
    Some(total)
}
impl Sync {
    /// Signatures of profiles that can sync now, keyed by profile and source list.
    fn auto_signatures(&self) -> HashMap<String, u64> {
        let Ok(config) = self.read_config() else {
            return HashMap::new();
        };
        if config["autoSync"] == false {
            return HashMap::new();
        }
        config["profiles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|profile| {
                !text(profile, "target").is_empty()
                    && (profile["targets"]["claude"] == true
                        || profile["targets"]["codex"] == true
                        || profile["targets"]["antigravity"] == true)
            })
            .filter_map(|profile| {
                let sources = strings(&profile["sources"]);
                let paths = sources
                    .iter()
                    .map(|source| self.expand(source))
                    .collect::<Result<Vec<_>>>()
                    .ok()
                    .filter(|paths| !paths.is_empty())?;
                let key = format!(
                    "{}\n{}\n{}",
                    text(profile, "id"),
                    sources.join("\n"),
                    text(profile, "target")
                );
                Some((key, source_signature(&paths)?))
            })
            .collect()
    }
    /// Syncs a profile after its sources change and stay unchanged for one more check.
    pub fn start_auto_sync(&self, notify: Arc<dyn Fn(Value) + Send + std::marker::Sync>) {
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut known: HashMap<String, u64> = HashMap::new();
            let mut changed: HashMap<String, u64> = HashMap::new();
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                let reader = this.clone();
                let Ok(current) =
                    tokio::task::spawn_blocking(move || reader.auto_signatures()).await
                else {
                    continue;
                };
                for (key, signature) in &current {
                    match known.get(key) {
                        // Startup, enabling the switch and edited profiles also sync
                        // once, so existing differences do not wait for a later edit.
                        Some(previous) if previous == signature => {
                            if changed
                                .remove(key)
                                .is_some_and(|pending| pending == *signature)
                            {
                                let profile_id = key.split('\n').next().unwrap_or("").to_owned();
                                let result = this.run(json!({"profileId":profile_id})).await;
                                notify(match result {
                                    Ok(result) => json!({"profileId":profile_id,"result":result}),
                                    Err(error) => json!({"profileId":profile_id,"error":error}),
                                });
                            }
                        }
                        _ => {
                            changed.insert(key.clone(), *signature);
                        }
                    }
                }
                changed.retain(|key, _| current.contains_key(key));
                known = current;
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_mapping_and_auto_sync_follow_the_latest_explicit_choice() {
        let plain = normalize(&json!({"version":5,"profiles":[]}));
        assert_eq!(plain["autoSync"], true);
        assert!(plain.get("modelMapping").is_none());
        assert_eq!(model_mapping(&plain), *adapters::default_model_mapping());
        let custom = normalize(
            &json!({"autoSync":false,"modelMapping":{"defaultReasoningEffort":"low","rules":[{"source":"x-*","target":"y"}]}}),
        );
        assert_eq!(custom["autoSync"], false);
        assert_eq!(custom, normalize(&custom));
        let table = model_mapping(&custom);
        assert_eq!(table.default_reasoning_effort, "low");
        assert_eq!(table.rules.len(), 1);
        let cleared =
            normalize(&json!({"modelMapping":{"defaultReasoningEffort":"high","rules":[]}}));
        assert!(model_mapping(&cleared).rules.is_empty());
        assert!(with_defaults(plain)["defaultModelMapping"]["rules"].is_array());
    }
    #[test]
    fn source_signature_changes_with_files() {
        let root = std::env::temp_dir().join(format!("xwx-auto-sync-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("skills/a")).unwrap();
        let first = source_signature(std::slice::from_ref(&root)).unwrap();
        assert_eq!(
            first,
            source_signature(std::slice::from_ref(&root)).unwrap()
        );
        fs::write(root.join("skills/a/SKILL.md"), "one").unwrap();
        let second = source_signature(std::slice::from_ref(&root)).unwrap();
        assert_ne!(first, second);
        fs::remove_file(root.join("skills/a/SKILL.md")).unwrap();
        assert_ne!(
            second,
            source_signature(std::slice::from_ref(&root)).unwrap()
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn migration_is_repeatable() {
        let old = json!({"version":1,"sources":["/source","/source"],"targets":[{"path":"/target","client":"codex"}]});
        let one = normalize(&old);
        assert_eq!(one, normalize(&old));
        assert_eq!(one, normalize(&one));
        assert_eq!(one["profiles"][0]["targets"]["claude"], false);
        assert_eq!(one["profiles"][0]["sources"], json!(["/source"]));
    }
    #[test]
    fn explicit_names_paths_and_disabling_survive() {
        let old = json!({"version":4,"activeProfileId":"keep","profiles":[{"id":"keep","name":"同步我的资料","sources":["/source"],"scope":"user","target":"~/.claude","targets":{"claude":false,"codex":true}}]});
        let new = normalize(&old);
        assert_eq!(new["profiles"][0]["target"], "~");
        assert_eq!(new["profiles"][0]["name"], "同步我的资料");
        assert_eq!(new["profiles"][0]["targets"]["claude"], false);
        assert!(new["profiles"][0]["targets"].get("antigravity").is_none());
        let explicit = normalize(
            &json!({"version":5,"activeProfileId":"ag","profiles":[{"id":"ag","name":"Antigravity","sources":["/source"],"target":"/target","targets":{"claude":false,"codex":false,"antigravity":true}}]}),
        );
        assert_eq!(explicit["profiles"][0]["targets"]["antigravity"], true);
        assert_eq!(explicit["profiles"][0]["targets"]["codex"], false);
        let disabled = normalize(
            &json!({"version":5,"activeProfileId":"ag","profiles":[{"id":"ag","name":"Antigravity","sources":["/source"],"target":"/target","targets":{"claude":true,"codex":true,"antigravity":false}}]}),
        );
        assert!(disabled["profiles"][0]["targets"]
            .get("antigravity")
            .is_none());
    }
}
