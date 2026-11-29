use super::*;
use std::collections::{BTreeMap, HashMap};
struct ProposalTarget<'a> {
    client: &'a str,
    merge: bool,
}
#[derive(Clone)]
struct Asset {
    resource: String,
    relative: String,
    path: PathBuf,
    flavor: String,
    index: usize,
    bytes: Vec<u8>,
}
#[derive(Clone)]
pub(super) struct Proposal {
    pub resource: String,
    pub relative: String,
    pub source: PathBuf,
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub index: usize,
    pub priority: usize,
    pub warnings: Vec<String>,
    pub policy_merge: bool,
}
#[derive(Clone)]
pub(super) struct Planned {
    pub proposal: Proposal,
    pub kind: String,
    pub previous: Value,
    pub obstacle: Option<String>,
}
pub(super) struct Plan {
    pub profile: Value,
    pub preview: Value,
    pub all_entries: Vec<Value>,
    pub items: Vec<Planned>,
    pub removals: Vec<Value>,
    pub manifest: Value,
}
fn identity_for_platform(path: &Path, windows: bool) -> String {
    let value = path.to_string_lossy();
    if windows {
        value.replace('/', "\\").to_lowercase()
    } else {
        value.into_owned()
    }
}
pub(super) fn target_identity(path: &Path) -> String {
    identity_for_platform(path, cfg!(windows))
}
fn relative_target(path: &Path, root: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    for expected in root.components() {
        let actual = parts.next()?;
        if target_identity(Path::new(actual.as_os_str()))
            != target_identity(Path::new(expected.as_os_str()))
        {
            return None;
        }
    }
    Some(parts.collect())
}
// Legacy Windows ledgers used both case-folded keys and literal Path strings.
// Only the paths and reversible field backups matter. Old history is ignored.
pub(super) fn manifest_target(manifest: &Value, path: &Path) -> Result<(Vec<String>, Value)> {
    let identity = target_identity(path);
    let mut keys = Vec::new();
    let mut selected = Value::Null;
    for (key, entry) in manifest["entries"].as_object().ok_or("同步清单条目无效")? {
        let key_matches = target_identity(Path::new(key)) == identity;
        let path_matches = target_identity(Path::new(text(entry, "targetPath"))) == identity;
        if !key_matches && !path_matches {
            continue;
        }
        keys.push(key.clone());
        if path_matches
            && (selected.is_null()
                || !selected["mergedPolicyOriginal"].is_object()
                    && entry["mergedPolicyOriginal"].is_object())
        {
            selected = entry.clone();
        }
    }
    if !selected.is_null() {
        selected["targetPath"] = json!(path);
    }
    Ok((keys, selected))
}
pub(super) fn retire_manifest_target(
    manifest: &mut Value,
    path: &Path,
    profile: &Value,
    resource: &Value,
) -> Result<()> {
    let (keys, _) = manifest_target(manifest, path)?;
    for key in keys {
        let entry = &manifest["entries"][&key];
        if &entry["profileId"] == profile && &entry["resource"] == resource {
            manifest["entries"].as_object_mut().unwrap().remove(&key);
        }
    }
    Ok(())
}
fn scoped_key(path: &Path, profile: &str) -> String {
    format!("{profile}::{}", path.display())
}
fn profile_target(manifest: &Value, path: &Path, profile: &str) -> Result<(Vec<String>, Value)> {
    let (keys, fallback) = manifest_target(manifest, path)?;
    let keys: Vec<_> = keys
        .into_iter()
        .filter(|key| manifest["entries"][key]["profileId"] == profile)
        .collect();
    let mut selected = fallback;
    for key in &keys {
        let entry = &manifest["entries"][key];
        if selected["profileId"] != profile || entry["mergedPolicyOriginal"].is_object() {
            selected = entry.clone();
        }
    }
    if !selected.is_null() {
        selected["targetPath"] = json!(path);
    }
    Ok((keys, selected))
}
pub(super) fn set_manifest_target(manifest: &mut Value, path: &Path, next: Value) -> Result<()> {
    let (keys, _) = manifest_target(manifest, path)?;
    let canonical = path.to_string_lossy().into_owned();
    for key in keys {
        let entry = manifest["entries"][&key].clone();
        if entry["profileId"] == next["profileId"] {
            manifest["entries"].as_object_mut().unwrap().remove(&key);
        } else if key == canonical {
            manifest["entries"].as_object_mut().unwrap().remove(&key);
            manifest["entries"][scoped_key(path, text(&entry, "profileId"))] =
                compact_entry(&entry);
        }
    }
    manifest["entries"][canonical] = compact_entry(&next);
    Ok(())
}
pub(super) fn compact_entry(entry: &Value) -> Value {
    let mut next = json!({"profileId":entry["profileId"],"resource":entry["resource"],"targetPath":entry["targetPath"]});
    if entry["mergedPolicyOriginal"].is_object() {
        next["mergedPolicyOriginal"] = entry["mergedPolicyOriginal"].clone();
    }
    next
}
pub(super) fn blob(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() || !m.is_file() => {
            Err("目标不是普通文件，已保留原位置".into())
        }
        Ok(_) => fs::read(path).map(Some).map_err(err),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(err(e)),
    }
}
// Inspect only the directory entry. Never read through a link or walk a directory.
pub(super) fn obstacle(path: &Path) -> Result<Option<String>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(err(e)),
    };
    if !metadata.is_dir() && !metadata.file_type().is_symlink() {
        return Ok(None);
    }
    Ok(Some(digest(
        format!(
            "{:?}:{:?}:{}:{:?}:{:?}",
            metadata.created(),
            metadata.modified(),
            metadata.len(),
            metadata.file_type(),
            fs::read_link(path).ok()
        )
        .as_bytes(),
    )))
}
pub(super) fn target_state(path: &Path) -> Result<Option<String>> {
    if let Some(identity) = obstacle(path)? {
        return Ok(Some(format!("object:{identity}")));
    }
    Ok(blob(path)?.map(|bytes| digest(&bytes)))
}
pub(super) fn ignored(name: &str) -> bool {
    [
        ".git",
        "node_modules",
        "dist",
        "release",
        "logs",
        ".cache",
        ".env",
        "auth.json",
        "config.toml",
        "credentials.json",
        "settings.json",
        "settings.local.json",
        "id_rsa",
        "id_ed25519",
    ]
    .contains(&name.to_lowercase().as_str())
}
fn walk(root: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let mut directories = vec![root.to_path_buf()];
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(directory).map_err(err)? {
            let entry = entry.map_err(err)?;
            if ignored(&entry.file_name().to_string_lossy()) {
                continue;
            }
            let kind = entry.file_type().map_err(err)?;
            let path = entry.path();
            if kind.is_symlink() || !same_physical_path(&path)? {
                continue;
            }
            if kind.is_dir() {
                directories.push(path);
            } else if kind.is_file() {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(())
}
fn summary(index: usize, path: &str, assets: &[Asset]) -> Value {
    let mut counts = json!({"claude":{"instructions":0,"skills":0,"agents":0},"codex":{"instructions":0,"skills":0,"agents":0},"antigravity":{"instructions":0,"skills":0,"agents":0},"portable":{"instructions":0,"skills":0,"agents":0}});
    let mut packages = HashSet::new();
    for a in assets.iter().filter(|a| a.index == index) {
        if a.resource == "skills"
            && !packages.insert(format!(
                "{}:{}",
                a.flavor,
                a.relative.split('/').next().unwrap_or("")
            ))
        {
            continue;
        }
        let n = counts[&a.flavor][&a.resource].as_u64().unwrap_or(0);
        counts[&a.flavor][&a.resource] = json!(n + 1);
    }
    let flavors: Vec<_> = ["claude", "codex", "antigravity", "portable"]
        .into_iter()
        .filter(|f| {
            counts[*f]
                .as_object()
                .unwrap()
                .values()
                .any(|v| v.as_u64().unwrap_or(0) > 0)
        })
        .collect();
    json!({"sourceIndex":index,"path":path,"kind":if flavors.is_empty(){"unknown"}else if flavors.len()>1{"mixed"}else{flavors[0]},"claude":counts["claude"],"codex":counts["codex"],"antigravity":counts["antigravity"],"portable":counts["portable"]})
}
fn entry(p: &Proposal, kind: &str, detail: &str) -> Value {
    json!({"kind":kind,"resource":p.resource,"relativePath":p.relative,"sourcePath":p.source,"targetPath":p.path,"detail":detail,"warnings":p.warnings})
}
fn empty(id: &str, message: &str) -> Value {
    json!({"profileId":id,"ready":false,"message":message,"add":0,"update":0,"remove":0,"adopt":0,"unchanged":0,"skipped":0,"blocked":0,"conflicts":0,"resolvable":0,"warnings":0,"warningDetails":[],"entries":[],"truncated":false,"sourceSummaries":[]})
}
impl Sync {
    fn collect(&self, profile: &Value) -> Result<Vec<Asset>> {
        let mut assets = vec![];
        for (index, raw) in strings(&profile["sources"]).iter().enumerate() {
            let root = self.expand(raw)?;
            if !root.is_dir() {
                return Err(format!("来源目录不存在：{raw}"));
            }
            let mut add =
                |resource: &str, relative: String, path: PathBuf, flavor: &str| -> Result<()> {
                    if let Some(bytes) = blob(&path)? {
                        assets.push(Asset {
                            resource: resource.into(),
                            relative,
                            path,
                            flavor: flavor.into(),
                            index,
                            bytes,
                        });
                    }
                    Ok(())
                };
            for (names, canonical, flavor) in [
                (vec!["X3CLAUDE.md", "CLAUDE.md"], "X3CLAUDE.md", "claude"),
                (
                    vec!["X3AGENTS.md", "AGENTS.md", "X3AGENT.md", "AGENT.md"],
                    "X3AGENTS.md",
                    "codex",
                ),
            ] {
                for name in names {
                    let path = root.join(name);
                    if fs::symlink_metadata(&path)
                        .is_ok_and(|m| m.is_file() && !m.file_type().is_symlink())
                    {
                        add("instructions", canonical.into(), path, flavor)?;
                        break;
                    }
                }
            }
            for resource in ["skills", "agents"] {
                let mut roots = vec![
                    (root.join(resource), "portable"),
                    (root.join(".claude").join(resource), "claude"),
                    (
                        root.join(if resource == "skills" {
                            ".agents"
                        } else {
                            ".codex"
                        })
                        .join(resource),
                        "codex",
                    ),
                ];
                if resource == "agents" {
                    roots.push((root.join(".agents").join("agents"), "antigravity"));
                }
                let flavor = if root.components().any(|c| c.as_os_str() == ".claude") {
                    "claude"
                } else if resource == "agents"
                    && root.components().any(|c| c.as_os_str() == ".agents")
                {
                    "antigravity"
                } else if root
                    .components()
                    .any(|c| c.as_os_str() == ".agents" || c.as_os_str() == ".codex")
                {
                    "codex"
                } else {
                    "portable"
                };
                if root
                    .file_name()
                    .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(resource))
                    || (resource == "skills" && root.join("SKILL.md").is_file())
                {
                    roots.push((root.clone(), flavor));
                }
                let mut seen = HashSet::new();
                for (directory, flavor) in roots {
                    if !seen.insert(directory.clone()) || !directory.is_dir() {
                        continue;
                    }
                    self.expand(directory.to_str().ok_or("源路径不是 UTF-8")?)?;
                    if resource == "skills" {
                        let packages = if directory.join("SKILL.md").is_file() {
                            vec![directory.clone()]
                        } else {
                            fs::read_dir(&directory)
                                .map_err(err)?
                                .filter_map(|e| e.ok())
                                .filter(|e| {
                                    e.file_type().is_ok_and(|k| k.is_dir() && !k.is_symlink())
                                        && !ignored(&e.file_name().to_string_lossy())
                                        && e.path().join("SKILL.md").is_file()
                                })
                                .map(|e| e.path())
                                .collect()
                        };
                        for package in packages {
                            let name = package.file_name().unwrap_or_default().to_string_lossy();
                            let mut files = vec![];
                            walk(&package, &mut files)?;
                            for path in files {
                                let relative = format!(
                                    "{name}/{}",
                                    path.strip_prefix(&package)
                                        .map_err(err)?
                                        .to_string_lossy()
                                        .replace('\\', "/")
                                );
                                add(resource, relative, path, flavor)?;
                            }
                        }
                    } else {
                        let mut files = vec![];
                        walk(&directory, &mut files)?;
                        for path in files {
                            let relative = path
                                .strip_prefix(&directory)
                                .map_err(err)?
                                .to_string_lossy()
                                .replace('\\', "/");
                            let ext = path
                                .extension()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_lowercase();
                            let actual = if flavor == "portable" {
                                if ext == "toml" {
                                    "codex"
                                } else {
                                    "claude"
                                }
                            } else {
                                flavor
                            };
                            if (actual == "codex" && ext != "toml")
                                || (actual != "codex" && ext != "md")
                            {
                                continue;
                            }
                            if actual != "codex" && !relative.ends_with(".agent.md") {
                                let content = blob(&path)?.unwrap_or_default();
                                let head = String::from_utf8_lossy(&content);
                                if !head.trim_start_matches('\u{feff}').starts_with("---")
                                    || !head.lines().any(|l| {
                                        [
                                            "name:",
                                            "description:",
                                            "tools:",
                                            "skills:",
                                            "permissionMode:",
                                            "subagent:",
                                            "mainAgent:",
                                        ]
                                        .iter()
                                        .any(|k| l.starts_with(k))
                                    })
                                {
                                    continue;
                                }
                            }
                            add(resource, relative, path, actual)?;
                        }
                    }
                }
            }
        }
        Ok(assets)
    }
    fn proposal(
        &self,
        profile: &Value,
        asset: &Asset,
        relative: String,
        bytes: Vec<u8>,
        warnings: Vec<String>,
        target: ProposalTarget<'_>,
    ) -> Result<Proposal> {
        let ProposalTarget { client, merge } = target;
        if relative.split('/').any(|s| s == ".." || s.is_empty())
            || Path::new(&relative).is_absolute()
        {
            return Err("生成路径不安全".into());
        }
        let root = self.expand(text(profile, "target"))?;
        let path = self.target_leaf(&root.join(&relative))?;
        Ok(Proposal {
            policy_merge: merge && relative.ends_with("/agents/openai.yaml"),
            resource: asset.resource.clone(),
            relative,
            source: asset.path.clone(),
            path,
            bytes,
            index: asset.index,
            priority: if asset.flavor == client { 0 } else { 1 },
            warnings,
        })
    }
    pub(super) fn manifest_raw(&self) -> Result<Value> {
        match read(&self.private(&self.root.join("config-sync-manifest.json"))?)? {
            Some(s) => {
                let v: Value =
                    serde_json::from_str(&s).map_err(|_| "同步所有权账本损坏，未覆盖目标")?;
                if v["version"] != 1 || !v["entries"].is_object() {
                    return Err("同步所有权账本版本不支持，保留原文件".into());
                }
                Ok(v)
            }
            None => Ok(json!({"version":1,"entries":{}})),
        }
    }
    fn codex_model_ids(&self) -> HashSet<String> {
        let bundled = catalog::official_protocol_registry()
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| {
                row["vendor"] == "OpenAI" && row["codexRecommendedProtocol"] == "responses"
            })
            .filter_map(|row| row["modelId"].as_str());
        let mut ids: HashSet<String> = bundled.map(str::to_owned).collect();
        let home = Pilot::codex_home_for(&self.root, self.isolated);
        for name in ["models_cache.json", crate::edition::config::CATALOG_FILE] {
            let Some(cache) = read(&home.join(name))
                .ok()
                .flatten()
                .and_then(|source| serde_json::from_str::<Value>(&source).ok())
            else {
                continue;
            };
            ids.extend(
                cache["models"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|row| row["visibility"] == "list" && row["supported_in_api"] != false)
                    .filter_map(|row| row["slug"].as_str())
                    .map(str::to_owned),
            );
        }
        ids.retain(|id| {
            !id.is_empty()
                && id != "codex-auto-review"
                && !catalog::metadata::non_conversational(&json!({"id":id}))
        });
        ids
    }
    pub(super) fn build_plan(&self, input: &Value) -> Result<Plan> {
        let config = if input["profiles"].is_array() {
            normalize(input)
        } else {
            self.read_config()?
        };
        self.validate(&config)?;
        let mapping = model_mapping(&config);
        let profile = config["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == input["profileId"])
            .or_else(|| {
                config["profiles"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|p| p["id"] == config["activeProfileId"])
            })
            .ok_or("同步配置不存在")?
            .clone();
        let mut manifest = self.manifest_raw()?;
        self.recover(&mut manifest, false)?;
        let id = text(&profile, "id");
        let claude_enabled = profile["targets"]["claude"] == true;
        let codex_enabled = profile["targets"]["codex"] == true;
        let antigravity_enabled = profile["targets"]["antigravity"] == true;
        let agents_dir_enabled = codex_enabled || antigravity_enabled;
        let enabled = claude_enabled || agents_dir_enabled;
        let message = if enabled && strings(&profile["sources"]).is_empty() {
            "选择源目录后显示差异"
        } else if text(&profile, "target").is_empty() {
            "选择目标目录后显示差异"
        } else {
            ""
        };
        if !message.is_empty() {
            let preview = empty(id, message);
            return Ok(Plan {
                profile,
                all_entries: preview["entries"].as_array().cloned().unwrap_or_default(),
                preview,
                items: vec![],
                removals: vec![],
                manifest,
            });
        }
        let assets = if enabled {
            self.collect(&profile)?
        } else {
            vec![]
        };
        let mut proposals = vec![];
        let mut blocked = vec![];
        let mut parsed_agents = HashMap::new();
        for (i, a) in assets.iter().enumerate().filter(|(_, a)| {
            a.resource == "agents" && a.flavor != "codex" && a.flavor != "antigravity"
        }) {
            match adapters::parse_claude_agent(&a.bytes, &a.relative) {
                Ok(agent) => {
                    parsed_agents.insert(i, agent);
                }
                Err(e) => {
                    blocked.push(json!({"kind":"blocked","resource":"agents","relativePath":a.relative,"sourcePath":a.path,"detail":e,"reasonCode":"invalid-source","resolvable":false}));
                }
            }
        }
        let mut parsed_codex = HashMap::new();
        for (i, asset) in assets
            .iter()
            .enumerate()
            .filter(|(_, a)| a.resource == "agents" && a.flavor == "codex")
        {
            match adapters::codex_agent(&asset.bytes, &asset.relative) {
                Ok(converted) => {
                    parsed_codex.insert(i, converted);
                }
                Err(error) => {
                    blocked.push(json!({"kind":"blocked","resource":"agents","relativePath":asset.relative,"sourcePath":asset.path,"detail":error,"reasonCode":"invalid-source","resolvable":false}));
                }
            }
        }
        let codex_model_ids = if codex_enabled && !parsed_agents.is_empty() {
            self.codex_model_ids()
        } else {
            HashSet::new()
        };
        let mut parsed_antigravity = HashMap::new();
        for (i, asset) in assets
            .iter()
            .enumerate()
            .filter(|(_, a)| a.resource == "agents" && a.flavor == "antigravity")
        {
            match adapters::parse_antigravity_agent(&asset.bytes, &asset.relative) {
                Ok(converted) => {
                    parsed_antigravity.insert(i, converted);
                }
                Err(error) => {
                    blocked.push(json!({"kind":"blocked","resource":"agents","relativePath":asset.relative,"sourcePath":asset.path,"detail":error,"reasonCode":"invalid-source","resolvable":false}));
                }
            }
        }
        // Names are unique within one source and client flavor, even when the
        // duplicate bytes happen to match. Ambiguity must not publish native
        // files or silently fall back to converting the other client flavor.
        let mut claude_names = HashMap::<(usize, String), Vec<usize>>::new();
        let mut codex_names = HashMap::<(usize, String), Vec<usize>>::new();
        let mut antigravity_names = HashMap::<(usize, String), Vec<usize>>::new();
        for (i, agent) in &parsed_agents {
            claude_names
                .entry((assets[*i].index, agent.name.clone()))
                .or_default()
                .push(*i);
        }
        for (i, (native, _)) in &parsed_codex {
            codex_names
                .entry((assets[*i].index, native.name.clone()))
                .or_default()
                .push(*i);
        }
        for (i, native) in &parsed_antigravity {
            antigravity_names
                .entry((assets[*i].index, native.name.clone()))
                .or_default()
                .push(*i);
        }
        let mut ambiguous_agents = HashSet::new();
        for (flavor, groups, pattern) in [
            ("Claude", &claude_names, ".codex/agents/{file}.toml"),
            ("Codex", &codex_names, ".codex/agents/{file}.toml"),
            (
                "Antigravity",
                &antigravity_names,
                ".agents/agents/{file}.md",
            ),
        ] {
            for ((_, name), indices) in groups.iter().filter(|(_, indices)| indices.len() > 1) {
                let file = if adapters::reserved(name) {
                    format!("_{name}")
                } else {
                    name.clone()
                };
                let relative = pattern.replace("{file}", &file);
                blocked.push(json!({"kind":"blocked","resource":"agents","relativePath":relative,"targetPath":self.expand(text(&profile,"target"))?.join(&relative),"sourcePath":assets[indices[0]].path,"detail":format!("同一来源中多个 {flavor} Agent 使用 name={name}，请修正重复定义；源和现有目标均已保留"),"reasonCode":"ambiguous-output","resolvable":false}));
                for i in indices {
                    ambiguous_agents.insert(*i);
                }
            }
        }
        let mut skill_packages = HashMap::<(usize, String, String), Vec<usize>>::new();
        for (i, a) in assets
            .iter()
            .enumerate()
            .filter(|(_, a)| a.resource == "skills")
        {
            let name = a.relative.split('/').next().unwrap_or("").to_owned();
            skill_packages
                .entry((a.index, a.flavor.clone(), name))
                .or_default()
                .push(i);
        }
        let known_skills = skill_packages
            .keys()
            .map(|(_, _, name)| name.clone())
            .collect::<Vec<_>>();
        for asset in assets.iter().filter(|a| a.resource == "instructions") {
            let client = if asset.relative == "X3CLAUDE.md" {
                "claude"
            } else {
                "codex"
            };
            let target_enabled = if client == "claude" {
                claude_enabled
            } else {
                agents_dir_enabled
            };
            if target_enabled {
                let mut warnings = vec![];
                if client == "codex"
                    && antigravity_enabled
                    && asset.bytes.len() > adapters::ANTIGRAVITY_RULE_BYTE_LIMIT
                {
                    warnings.push(format!(
                        "AGENTS.md 体积为 {} 字节，超过 Antigravity 单文件 24,000 字节上限，超出部分会被按行截断",
                        asset.bytes.len()
                    ));
                }
                proposals.push(
                    self.proposal(
                        &profile,
                        asset,
                        if client == "claude" {
                            "CLAUDE.md"
                        } else {
                            "AGENTS.md"
                        }
                        .into(),
                        asset.bytes.clone(),
                        warnings,
                        ProposalTarget {
                            client,
                            merge: false,
                        },
                    )?,
                );
            }
        }
        let mut package_flavors = HashMap::<(usize, String), Vec<String>>::new();
        for (index, flavor, name) in skill_packages.keys() {
            package_flavors
                .entry((*index, adapters::safe_name(name, true)))
                .or_default()
                .push(flavor.clone());
        }
        let shared_skill_mode = if antigravity_enabled {
            adapters::SkillMode::Portable
        } else {
            adapters::SkillMode::Codex
        };
        let mut ambiguous_packages = HashSet::new();
        for ((source_index, flavor, name), indices) in skill_packages {
            let Some(&markdown) = indices
                .iter()
                .find(|i| assets[**i].relative.ends_with("/SKILL.md"))
            else {
                continue;
            };
            let source = &assets[markdown];
            let converted =
                adapters::skill_with_mode(&source.bytes, &name, &known_skills, shared_skill_mode);
            let canonical = adapters::safe_name(&name, true);
            for client in ["claude", "codex"] {
                let client_enabled = if client == "claude" {
                    claude_enabled
                } else {
                    agents_dir_enabled
                };
                if !client_enabled {
                    continue;
                }
                let rank = |f: &str| {
                    if f == client {
                        0
                    } else if f == "portable" {
                        1
                    } else {
                        2
                    }
                };
                let candidates = &package_flavors[&(source_index, canonical.clone())];
                let best = candidates
                    .iter()
                    .map(|flavor| rank(flavor))
                    .min()
                    .unwrap_or(2);
                if rank(&flavor) != best {
                    continue;
                }
                if candidates
                    .iter()
                    .filter(|flavor| rank(flavor) == best)
                    .count()
                    > 1
                {
                    if ambiguous_packages.insert((source_index, client, canonical.clone())) {
                        blocked.push(json!({"kind":"blocked","resource":"skills","relativePath":canonical,"sourcePath":source.path,"detail":"同一来源中存在同优先级的同名 Skill，无法确定版本，请调整源目录","reasonCode":"ambiguous-output","resolvable":false}));
                    }
                    continue;
                }
                if client == "codex" && converted.is_err() {
                    let e = converted.as_ref().err().unwrap();
                    blocked.push(json!({"kind":"blocked","resource":"skills","relativePath":source.relative,"sourcePath":source.path,"detail":e,"reasonCode":"invalid-source","resolvable":false}));
                    continue;
                }
                let target_name = &canonical;
                let target_root = format!(
                    "{}/skills/{target_name}",
                    if client == "claude" {
                        ".claude"
                    } else {
                        ".agents"
                    }
                );
                let disabled = client == "codex"
                    && codex_enabled
                    && flavor != "codex"
                    && converted.as_ref().is_ok_and(|c| c.disabled);
                let policy_asset = indices.iter().map(|i| &assets[*i]).find(|a| {
                    a.relative
                        .split_once('/')
                        .is_some_and(|(_, tail)| tail == "agents/openai.yaml")
                });
                let mut target_policy = None;
                if disabled {
                    let relative = format!("{target_root}/agents/openai.yaml");
                    let path = self.expand(text(&profile, "target"))?.join(&relative);
                    let policy = if let Some(asset) = policy_asset {
                        adapters::skill_policy(Some(&asset.bytes), true).map(|bytes| (bytes, false))
                    } else {
                        let current = if obstacle(&path)?.is_some() {
                            None
                        } else {
                            blob(&path)?
                        };
                        match adapters::skill_policy(current.as_deref(), true) {
                            Ok(bytes) => Ok((bytes, true)),
                            Err(e) if e.starts_with("openai.yaml 显式") => {
                                adapters::skill_policy_candidate(current.as_deref(), true)
                                    .map(|bytes| (bytes, true))
                            }
                            Err(e) => Err(e),
                        }
                    };
                    match policy {
                        Ok((Some(bytes), merge)) if policy_asset.is_none() => {
                            target_policy = Some((relative, bytes, merge))
                        }
                        Ok(_) => {}
                        Err(e) => {
                            blocked.push(json!({"kind":"blocked","resource":"skills","relativePath":relative,"targetPath":path,"sourcePath":policy_asset.map(|a|&a.path).unwrap_or(&source.path),"detail":e,"reasonCode":"invalid-source","resolvable":false}));
                            continue;
                        }
                    }
                }
                let mut policy_seen = false;
                for i in &indices {
                    let a = &assets[*i];
                    let tail = a.relative.split_once('/').map(|(_, p)| p).unwrap_or("");
                    if (client == "claude" && flavor == "codex" && tail == "agents/openai.yaml")
                        || (client == "codex" && !codex_enabled && tail == "agents/openai.yaml")
                    {
                        continue;
                    }
                    let (bytes, warnings, merge) = if client == "codex"
                        && flavor != "codex"
                        && tail == "SKILL.md"
                    {
                        let c = converted.as_ref().unwrap();
                        (c.content.clone(), c.warnings.clone(), false)
                    } else if disabled && tail == "agents/openai.yaml" {
                        policy_seen = true;
                        match adapters::skill_policy(Some(&a.bytes), true) {
                            Ok(Some(bytes)) => (bytes, vec![], false),
                            Err(e) => {
                                blocked.push(json!({"kind":"blocked","resource":"skills","relativePath":a.relative,"sourcePath":a.path,"detail":e,"reasonCode":"invalid-source","resolvable":false}));
                                continue;
                            }
                            _ => continue,
                        }
                    } else {
                        (a.bytes.clone(), vec![], false)
                    };
                    proposals.push(self.proposal(
                        &profile,
                        a,
                        format!("{target_root}/{tail}"),
                        bytes,
                        warnings,
                        ProposalTarget { client, merge },
                    )?);
                }
                if disabled && !policy_seen {
                    if let Some((relative, bytes, merge)) = target_policy {
                        let mut proposal = self.proposal(
                            &profile,
                            source,
                            relative,
                            bytes,
                            vec![],
                            ProposalTarget { client, merge },
                        )?;
                        proposal.policy_merge = true;
                        proposals.push(proposal);
                    }
                }
            }
        }
        let mut antigravity_renamed = HashMap::<usize, HashMap<String, String>>::new();
        if antigravity_enabled {
            for (index, agent) in &parsed_agents {
                if ambiguous_agents.contains(index) {
                    continue;
                }
                let source_index = assets[*index].index;
                if antigravity_names.contains_key(&(source_index, agent.name.clone())) {
                    continue;
                }
                let (mapped, renamed) = adapters::antigravity_agent_name(&agent.name);
                if renamed {
                    antigravity_renamed
                        .entry(source_index)
                        .or_default()
                        .insert(agent.name.clone(), mapped);
                }
            }
        }
        for (i, asset) in assets
            .iter()
            .enumerate()
            .filter(|(_, a)| a.resource == "agents")
        {
            if ambiguous_agents.contains(&i) {
                continue;
            }
            if asset.flavor == "antigravity" {
                if antigravity_enabled {
                    if let Some(native) = parsed_antigravity.get(&i) {
                        let relative = asset
                            .relative
                            .strip_suffix(".agent.md")
                            .map(|s| format!("{s}.md"))
                            .unwrap_or(asset.relative.clone());
                        proposals.push(self.proposal(
                            &profile,
                            asset,
                            format!(".agents/agents/{relative}"),
                            native.content.clone(),
                            native.warnings.clone(),
                            ProposalTarget {
                                client: "antigravity",
                                merge: false,
                            },
                        )?);
                    }
                }
            } else if asset.flavor == "codex" {
                if let Some((native, claude)) = parsed_codex.get(&i) {
                    for (client, c) in [("codex", native), ("claude", claude)] {
                        if profile["targets"][client] != true {
                            continue;
                        }
                        if client == "claude"
                            && claude_names.contains_key(&(asset.index, native.name.clone()))
                        {
                            continue;
                        }
                        if c.name.contains(['/', '\\']) || c.name == ".." || c.name.is_empty() {
                            return Err("Agent 名称不能安全用于文件路径，请修正源文件".into());
                        }
                        let file = if client == "codex" {
                            format!(
                                "{}.toml",
                                if adapters::reserved(&c.name) {
                                    format!("_{}", c.name)
                                } else {
                                    c.name.clone()
                                }
                            )
                        } else {
                            format!("{}.md", c.name)
                        };
                        proposals.push(self.proposal(
                            &profile,
                            asset,
                            format!(
                                "{}/agents/{file}",
                                if client == "claude" {
                                    ".claude"
                                } else {
                                    ".codex"
                                }
                            ),
                            c.content.clone(),
                            c.warnings.clone(),
                            ProposalTarget {
                                client,
                                merge: false,
                            },
                        )?);
                    }
                    if antigravity_enabled
                        && !antigravity_names.contains_key(&(asset.index, native.name.clone()))
                        && !claude_names.contains_key(&(asset.index, native.name.clone()))
                    {
                        let converted =
                            adapters::codex_agent_to_antigravity(&asset.bytes, &asset.relative)?;
                        if converted.name.contains(['/', '\\'])
                            || converted.name == ".."
                            || converted.name.is_empty()
                        {
                            return Err("Agent 名称不能安全用于文件路径，请修正源文件".into());
                        }
                        let file = if adapters::reserved(&converted.name) {
                            format!("_{}", converted.name)
                        } else {
                            converted.name.clone()
                        };
                        let mut proposal = self.proposal(
                            &profile,
                            asset,
                            format!(".agents/agents/{file}.md"),
                            converted.content,
                            converted.warnings,
                            ProposalTarget {
                                client: "antigravity",
                                merge: false,
                            },
                        )?;
                        proposal.priority = 2;
                        proposals.push(proposal);
                    }
                }
            } else if let Some(agent) = parsed_agents.get(&i) {
                if claude_enabled {
                    let relative = asset
                        .relative
                        .strip_suffix(".agent.md")
                        .map(|s| format!("{s}.md"))
                        .unwrap_or(asset.relative.clone());
                    proposals.push(self.proposal(
                        &profile,
                        asset,
                        format!(".claude/agents/{relative}"),
                        agent.original.clone(),
                        agent.warnings.clone(),
                        ProposalTarget {
                            client: "claude",
                            merge: false,
                        },
                    )?);
                }
                if codex_enabled && !codex_names.contains_key(&(asset.index, agent.name.clone())) {
                    let known: HashSet<_> = parsed_agents
                        .iter()
                        .filter(|(index, candidate)| {
                            assets[**index].index == asset.index
                                && !ambiguous_agents.contains(*index)
                                && !codex_names.contains_key(&(asset.index, candidate.name.clone()))
                        })
                        .map(|(_, agent)| agent.name.clone())
                        .chain(
                            parsed_codex
                                .iter()
                                .filter(|(index, _)| {
                                    assets[**index].index == asset.index
                                        && !ambiguous_agents.contains(*index)
                                })
                                .map(|(_, (native, _))| native.name.clone()),
                        )
                        .collect();
                    let c = adapters::claude_agent_with_mapping(
                        agent,
                        &known,
                        &mapping,
                        &codex_model_ids,
                    )?;
                    let file = if adapters::reserved(&agent.name) {
                        format!("_{}", agent.name)
                    } else {
                        agent.name.clone()
                    };
                    proposals.push(self.proposal(
                        &profile,
                        asset,
                        format!(".codex/agents/{file}.toml"),
                        c.content,
                        c.warnings,
                        ProposalTarget {
                            client: "codex",
                            merge: false,
                        },
                    )?);
                }
                if antigravity_enabled
                    && !antigravity_names.contains_key(&(asset.index, agent.name.clone()))
                {
                    let known: HashSet<_> = parsed_agents
                        .iter()
                        .filter(|(index, candidate)| {
                            assets[**index].index == asset.index
                                && !ambiguous_agents.contains(*index)
                                && !antigravity_names
                                    .contains_key(&(asset.index, candidate.name.clone()))
                        })
                        .map(|(_, agent)| agent.name.clone())
                        .chain(
                            parsed_antigravity
                                .iter()
                                .filter(|(index, _)| {
                                    assets[**index].index == asset.index
                                        && !ambiguous_agents.contains(*index)
                                })
                                .map(|(_, native)| native.name.clone()),
                        )
                        .chain(
                            parsed_codex
                                .iter()
                                .filter(|(index, (native, _))| {
                                    assets[**index].index == asset.index
                                        && !ambiguous_agents.contains(*index)
                                        && !antigravity_names
                                            .contains_key(&(asset.index, native.name.clone()))
                                        && !claude_names
                                            .contains_key(&(asset.index, native.name.clone()))
                                })
                                .map(|(_, (native, _))| native.name.clone()),
                        )
                        .collect();
                    let empty_renamed = HashMap::new();
                    let renamed = antigravity_renamed
                        .get(&asset.index)
                        .unwrap_or(&empty_renamed);
                    let converted = adapters::claude_agent_to_antigravity(agent, &known, renamed)?;
                    let file = if adapters::reserved(&converted.name) {
                        format!("_{}", converted.name)
                    } else {
                        converted.name.clone()
                    };
                    proposals.push(self.proposal(
                        &profile,
                        asset,
                        format!(".agents/agents/{file}.md"),
                        converted.content,
                        converted.warnings,
                        ProposalTarget {
                            client: "antigravity",
                            merge: false,
                        },
                    )?);
                }
            }
        }
        if profile["targets"]["codex"] == true {
            let required = (0..strings(&profile["sources"]).len())
                .filter_map(|index| {
                    super::project::depth(
                        parsed_agents
                            .iter()
                            .filter(|(i, agent)| {
                                assets[**i].index == index
                                    && !ambiguous_agents.contains(*i)
                                    && !codex_names.contains_key(&(index, agent.name.clone()))
                            })
                            .map(|(_, a)| a.clone()),
                    )
                })
                .max();
            if let Some(required) = required {
                let relative = ".codex/config.toml";
                let path = self.expand(text(&profile, "target"))?.join(relative);
                let current = if obstacle(&path)?.is_some() {
                    Ok(None)
                } else {
                    blob(&path)
                };
                match current.and_then(|bytes| super::project::merge(bytes.as_deref(), required)) {
                    Ok(bytes) => proposals.push(Proposal {
                        policy_merge: false,
                        resource: "agents".into(), relative: relative.into(), source: path.clone(),
                        path, bytes, index: 0, priority: 0,
                        warnings: vec![format!("按 Agent 委派提示安全合并项目 agents.max_depth（至少 {required}），保留更高的已有值")],
                    }),
                    Err(e) => blocked.push(json!({"kind":"blocked","resource":"agents","relativePath":relative,"targetPath":path,"detail":e,"reasonCode":"invalid-source","resolvable":false})),
                }
            }
        }
        let mut targets = BTreeMap::<PathBuf, Vec<Proposal>>::new();
        for p in proposals {
            targets.entry(p.path.clone()).or_default().push(p);
        }
        let (mut items, mut previews) = (vec![], blocked);
        let mut automatic = 0;
        let (mut add, mut update, mut adopt, mut unchanged) = (0, 0, 0, 0);
        let mut destinations = HashSet::new();
        let mut warnings = vec![];
        for (path, mut variants) in targets {
            destinations.insert(target_identity(&path));
            variants.sort_by_key(|p| (p.index, p.priority));
            let p = variants[0].clone();
            if variants
                .iter()
                .filter(|v| v.index == p.index && v.priority == p.priority)
                .any(|v| v.bytes != p.bytes)
            {
                previews.push(entry(&p, "blocked", "同一来源生成不兼容的目标内容，未写入"));
                continue;
            }
            let mut p = p;
            if variants
                .iter()
                .any(|v| v.index != p.index && v.bytes != p.bytes)
            {
                p.warnings
                    .push("多个来源生成不同内容，已按来源顺序采用第一条来源".into());
            }
            if !p.warnings.is_empty() {
                warnings.push(json!({"relativePath":p.relative,"messages":p.warnings}));
            }
            let (keys, previous) = match profile_target(&manifest, &path, id) {
                Ok(found) => found,
                Err(error) => {
                    previews.push(entry(&p, "blocked", &error));
                    continue;
                }
            };
            let foreign = !previous.is_null()
                && (previous["profileId"] != id
                    || previous["resource"] != p.resource
                    || previous["targetPath"] != json!(path));
            let aliases = keys.len() > 1
                || keys.first().is_some_and(|key| {
                    key.as_str() != path.to_string_lossy().as_ref() && *key != scoped_key(&path, id)
                });
            if let Some(identity) = obstacle(&path)? {
                let mut e = entry(&p, "update", "先完整备份当前位置的目录或链接，再写入源文件");
                e["resolvable"] = json!(true);
                previews.push(e);
                items.push(Planned {
                    proposal: p,
                    kind: "update".into(),
                    previous,
                    obstacle: Some(identity),
                });
                update += 1;
                automatic += 1;
                continue;
            }
            let current = match blob(&path) {
                Ok(v) => v,
                Err(e) => {
                    let mut e = entry(&p, "blocked", &e);
                    e["reasonCode"] = json!("non-regular-target");
                    e["resolvable"] = json!(false);
                    previews.push(e);
                    continue;
                }
            };
            let kind = if current.is_none() {
                "add"
            } else if current.as_deref() == Some(p.bytes.as_slice()) {
                if previous.is_null() || aliases || foreign || compact_entry(&previous) != previous
                {
                    "adopt"
                } else {
                    "unchanged"
                }
            } else {
                "update"
            };
            match kind {
                "add" => add += 1,
                "update" => update += 1,
                "adopt" => adopt += 1,
                _ => {
                    unchanged += 1;
                    continue;
                }
            }
            previews.push(entry(&p, kind, ""));
            items.push(Planned {
                proposal: p,
                kind: kind.into(),
                previous,
                obstacle: None,
            });
        }
        let mut removals = vec![];
        let target = self.expand(text(&profile, "target"))?;
        let mut seen = HashSet::new();
        if previews.iter().all(|entry| entry["kind"] != "blocked") {
            for (key, old) in manifest["entries"].as_object().unwrap() {
                if old["profileId"] != id {
                    continue;
                }
                let path = Path::new(text(old, "targetPath"));
                let identity = target_identity(path);
                if destinations.contains(&identity) || !seen.insert(identity.clone()) {
                    continue;
                }
                if target_identity(Path::new(key)) != identity && *key != scoped_key(path, id) {
                    continue;
                }
                let Some(relative) = relative_target(path, &target) else {
                    continue;
                };
                let relative = relative.to_string_lossy().replace('\\', "/");
                let path = target.join(&relative);
                if !super::transaction::owned_relative(text(old, "resource"), &relative)
                    || relative == ".codex/config.toml"
                {
                    continue;
                }
                let shared = manifest["entries"]
                    .as_object()
                    .unwrap()
                    .values()
                    .any(|entry| {
                        target_identity(Path::new(text(entry, "targetPath"))) == identity
                            && (entry["profileId"] != id || entry["resource"] != old["resource"])
                    });
                let previous = profile_target(&manifest, &path, id)?.1;
                let mut removal = if shared {
                    compact_entry(old)
                } else {
                    compact_entry(&previous)
                };
                removal["relativePath"] = json!(relative);
                removal["metadataOnly"] = json!(shared);
                let missing = target_state(&path)?.is_none();
                let restore = removal["mergedPolicyOriginal"]["existed"] == true;
                previews.push(json!({"kind":"remove","resource":old["resource"],"relativePath":relative,"targetPath":path,"detail":if shared {"其他配置仍使用此文件，仅清理当前配置记录"}else if restore {"恢复同步前的配置字段，保留其他内容"}else if missing {"目标已不存在，清理路径记录"}else{"源中已删除，备份后删除对应目标"},"reasonCode":if missing&&!restore {"already-missing"}else{"source-removed"}}));
                removals.push(removal);
            }
        }
        let blocked = previews.iter().filter(|v| v["kind"] == "blocked").count();
        let sources = strings(&profile["sources"]);
        let source_summaries = sources
            .iter()
            .enumerate()
            .map(|(i, p)| summary(i, p, &assets))
            .collect::<Vec<_>>();
        let all_entries = previews.clone();
        let warning_count = warnings
            .iter()
            .map(|v| v["messages"].as_array().map(Vec::len).unwrap_or(0))
            .sum::<usize>();
        let warnings_truncated = warnings.len() > 120;
        warnings.truncate(120);
        let truncated = false;
        let preview = json!({"profileId":id,"ready":true,"add":add,"update":update,"adopt":adopt,"remove":removals.len(),"unchanged":unchanged,"skipped":0,"blocked":blocked,"conflicts":0,"resolvable":automatic,"warnings":warning_count,"warningsTruncated":warnings_truncated,"warningDetails":warnings,"entries":previews,"truncated":truncated,"sourceSummaries":source_summaries});
        Ok(Plan {
            profile,
            preview,
            all_entries,
            items,
            removals,
            manifest,
        })
    }
    pub async fn preview(&self, input: Value) -> Result<Value> {
        let _guard = self.queue.lock().await;
        let this = self.clone();
        tokio::task::spawn_blocking(move || this.build_plan(&input).map(|p| p.preview))
            .await
            .map_err(|_| "同步预览任务失败".to_string())?
    }
}

#[cfg(test)]
mod manifest_alias_tests {
    use super::*;
    #[test]
    fn platform_identity_only_folds_windows_case_and_separators() {
        assert_eq!(
            identity_for_platform(Path::new("C:/Work/SKILL.md"), true),
            identity_for_platform(Path::new("c:\\work\\skill.md"), true)
        );
        assert_ne!(
            identity_for_platform(Path::new("/work/SKILL.md"), false),
            identity_for_platform(Path::new("/work/skill.md"), false)
        );
        assert_ne!(
            identity_for_platform(Path::new("/work/a\\b"), false),
            identity_for_platform(Path::new("/work/a/b"), false)
        );
    }
    #[cfg(windows)]
    fn fixture() -> (Value, PathBuf, String, String) {
        let path = PathBuf::from("C:\\Work\\.claude/skills/example/SKILL.md");
        let key = path.to_string_lossy().into_owned();
        let alias = target_identity(&path);
        let entry = json!({"profileId":"p","resource":"skills","sourceKey":"source::skills/example/SKILL.md","sourceHash":"s","targetHash":"t","targetPath":path,"converterVersion":8,"writtenAt":1});
        let mut second = entry.clone();
        second["targetPath"] = json!(alias);
        second["writtenAt"] = json!(2);
        let mut manifest = json!({"version":1,"entries":{}});
        manifest["entries"][&key] = entry;
        manifest["entries"][&alias] = second;
        (manifest, path, key, alias)
    }
    #[test]
    #[cfg(windows)]
    fn equivalent_aliases_share_lookup_and_are_retired_together() {
        let (mut manifest, path, _, _) = fixture();
        let (keys, entry) = manifest_target(&manifest, &path).unwrap();
        assert_eq!(keys.len(), 2);
        assert_eq!(entry["targetPath"], json!(path));
        retire_manifest_target(&mut manifest, &path, &json!("p"), &json!("skills")).unwrap();
        assert!(manifest["entries"].as_object().unwrap().is_empty());
    }
    #[test]
    #[cfg(windows)]
    fn historical_fingerprints_do_not_veto_the_explicit_target() {
        for field in [
            "profileId",
            "resource",
            "sourceKey",
            "sourceHash",
            "targetHash",
            "converterVersion",
            "localKeptSourceHash",
            "mergedPolicyOriginal",
        ] {
            let (mut manifest, path, _, alias) = fixture();
            manifest["entries"][&alias][field] = json!("different");
            let (keys, selected) = manifest_target(&manifest, &path).unwrap();
            assert_eq!(keys.len(), 2, "{field}");
            assert_eq!(selected["targetPath"], json!(path), "{field}");
            let next =
                json!({"profileId":"p","resource":"skills","targetPath":path,"targetHash":"new"});
            set_manifest_target(&mut manifest, &path, next.clone()).unwrap();
            assert_eq!(
                manifest["entries"].as_object().unwrap().len(),
                if field == "profileId" { 2 } else { 1 }
            );
            assert_eq!(
                manifest["entries"][path.to_string_lossy().as_ref()],
                compact_entry(&next)
            );
        }
    }
    #[test]
    #[cfg(windows)]
    fn mismatched_key_or_foreign_profile_cannot_erase_records() {
        let (mut manifest, path, key, _) = fixture();
        let before = manifest.clone();
        retire_manifest_target(&mut manifest, &path, &json!("foreign"), &json!("skills")).unwrap();
        assert_eq!(manifest, before);
        manifest["entries"][&key]["targetPath"] = json!("C:\\elsewhere\\SKILL.md");
        let (keys, selected) = manifest_target(&manifest, &path).unwrap();
        assert_eq!(keys.len(), 2);
        assert_eq!(selected["targetPath"], json!(path));
    }
}
