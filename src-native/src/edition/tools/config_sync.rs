//! Sync selected directories. Keep only managed target paths and reversible field backups.
//! The journal verifies interrupted writes; previews never write client files.
use super::*;
#[path = "sync_adapters.rs"]
mod adapters;
#[path = "sync_link.rs"]
mod link;
#[path = "sync_plan.rs"]
mod plan;
#[path = "sync_project.rs"]
mod project;
#[path = "sync_transaction.rs"]
mod transaction;
#[path = "sync_workspace.rs"]
mod workspace;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicU64;
#[derive(Clone)]
pub struct Sync {
    root: PathBuf,
    isolated: bool,
    diagnostics: Option<app_diagnostics::Log>,
    recent_diagnostics: Arc<std::sync::Mutex<Vec<Value>>>,
    config_lock: Arc<tokio::sync::Mutex<()>>,
    op_lock: Arc<tokio::sync::RwLock<()>>,
    preview_gen: Arc<AtomicU64>,
    progress: Arc<std::sync::Mutex<Value>>,
    wake: Arc<tokio::sync::Notify>,
}
#[derive(Clone, Debug)]
pub(super) struct TargetAnchor {
    pub root: PathBuf,
    pub canonical: PathBuf,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ParentObstacle {
    pub path: PathBuf,
    pub relative: String,
    pub identity: String,
    pub is_link: bool,
    pub link_target: Option<String>,
    pub managed_link: bool,
}
#[derive(Default)]
pub(super) struct PathCache {
    home: Option<PathBuf>,
    app_canonical_root: Option<PathBuf>,
    anchors: Vec<(String, TargetAnchor)>,
    verified_existing: HashSet<PathBuf>,
    verified_missing: HashSet<PathBuf>,
    parent_obstacles: Vec<(PathBuf, ParentObstacle)>,
}
impl PathCache {
    pub(super) fn clear_missing(&mut self) {
        self.verified_missing.clear();
    }
    pub(super) fn clear_under(&mut self, prefix: &Path) {
        self.verified_existing.retain(|p| !p.starts_with(prefix));
        self.verified_missing.retain(|p| !p.starts_with(prefix));
        self.parent_obstacles
            .retain(|(p, _)| !p.starts_with(prefix));
    }
}
pub(super) fn is_windows_reparse_point(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        (metadata.file_attributes() & 0x0400) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}
#[cfg(windows)]
fn strip_win_verbatim(path: &Path, keep_volume: bool) -> String {
    let raw = path.to_string_lossy().replace('/', "\\");
    if let Some(rest) = raw
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| raw.strip_prefix(r"\\?\unc\"))
    {
        format!(r"\\{rest}")
    } else if keep_volume && (raw.starts_with(r"\\?\Volume{") || raw.starts_with(r"\\?\volume{")) {
        raw
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw
    }
}
pub(super) fn normalize_canonical_key(path: &Path) -> String {
    #[cfg(windows)]
    {
        let lower = strip_win_verbatim(path, false).to_ascii_lowercase();
        if lower.len() > 3 && lower.ends_with('\\') {
            lower.trim_end_matches('\\').to_owned()
        } else {
            lower
        }
    }
    #[cfg(not(windows))]
    {
        let raw = path.to_string_lossy();
        let trimmed = if raw.len() > 1 {
            raw.trim_end_matches('/')
        } else {
            raw.as_ref()
        };
        #[cfg(target_os = "macos")]
        {
            trimmed.to_ascii_lowercase()
        }
        #[cfg(not(target_os = "macos"))]
        {
            trimmed.to_owned()
        }
    }
}
pub(super) fn canonical_paths_equal(a: &Path, b: &Path) -> bool {
    normalize_canonical_key(a) == normalize_canonical_key(b)
}
pub(super) fn canonical_starts_with(path: &Path, prefix: &Path) -> bool {
    let p = normalize_canonical_key(path);
    let pre = normalize_canonical_key(prefix);
    if p == pre {
        return true;
    }
    #[cfg(windows)]
    {
        if pre.ends_with('\\') {
            p.starts_with(&pre)
        } else {
            p.starts_with(&pre) && p.as_bytes().get(pre.len()) == Some(&b'\\')
        }
    }
    #[cfg(not(windows))]
    {
        if pre == "/" {
            p.starts_with('/')
        } else {
            p.starts_with(&pre) && p.as_bytes().get(pre.len()) == Some(&b'/')
        }
    }
}
pub(super) fn paths_overlap(a: &Path, b: &Path) -> bool {
    canonical_paths_equal(a, b) || canonical_starts_with(a, b) || canonical_starts_with(b, a)
}
pub(super) fn display_resolved_path(path: &Path) -> String {
    #[cfg(windows)]
    {
        strip_win_verbatim(path, true)
    }
    #[cfg(not(windows))]
    {
        path.display().to_string()
    }
}
pub(super) fn describe_link_target(path: &Path) -> Option<String> {
    fs::read_link(path)
        .ok()
        .map(|target| display_resolved_path(&target))
}
fn format_link_error(prefix: &str, path: &Path, label: &str, target: Option<&str>) -> String {
    match target {
        Some(dest) => format!("{prefix}{}（{label} {dest}）", path.display()),
        None => format!("{prefix}{}", path.display()),
    }
}
pub(super) fn broken_symlink_error(path: &Path) -> String {
    let target = describe_link_target(path);
    format_link_error("符号链接目标不存在：", path, "指向", target.as_deref())
}
pub(super) fn symlink_path_error(path: &Path, resolved: Option<&Path>) -> String {
    if let Some(actual) = resolved {
        let dest = display_resolved_path(actual);
        return format_link_error("同步目录不能经过符号链接：", path, "实际指向", Some(&dest));
    }
    let target = describe_link_target(path);
    format_link_error(
        "同步目录不能经过符号链接：",
        path,
        "指向",
        target.as_deref(),
    )
}
pub(super) fn parent_obstacle_identity(path: &Path, metadata: &fs::Metadata) -> String {
    digest(
        format!(
            "{:?}:{:?}:{}:{:?}:{:?}",
            metadata.created(),
            metadata.modified(),
            metadata.len(),
            metadata.file_type(),
            fs::read_link(path).ok()
        )
        .as_bytes(),
    )
}
pub(super) fn resolve_canonical_existing_or_ancestor(
    path: &Path,
    require_dir: bool,
) -> Result<PathBuf> {
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(meta) => match fs::canonicalize(ancestor) {
                Ok(canonical) => {
                    if require_dir && !fs::metadata(&canonical).is_ok_and(|m| m.is_dir()) {
                        return Err(format!("同步路径不是目录：{}", ancestor.display()));
                    }
                    let tail = path
                        .strip_prefix(ancestor)
                        .unwrap_or_else(|_| Path::new(""));
                    return Ok(if tail.as_os_str().is_empty() {
                        canonical
                    } else {
                        canonical.join(tail)
                    });
                }
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound
                        && (meta.file_type().is_symlink() || is_windows_reparse_point(&meta)) =>
                {
                    return Err(broken_symlink_error(ancestor));
                }
                Err(error) => {
                    return Err(format!("无法访问目录 {}：{}", ancestor.display(), error));
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("无法访问目录 {}：{}", ancestor.display(), error)),
        }
    }
    Err(format!("无法定位目录：{}", path.display()))
}
pub(super) fn verify_physical_descendant(
    root: &Path,
    canonical_root: &Path,
    path: &Path,
) -> Result<()> {
    let rel = path
        .strip_prefix(root)
        .map_err(|_| "同步操作记录越出数据目录".to_owned())?;
    let mut prefix = PathBuf::new();
    for component in rel.components() {
        prefix.push(component);
        let step = root.join(&prefix);
        match fs::symlink_metadata(&step) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    let resolved = fs::canonicalize(&step).ok();
                    return Err(symlink_path_error(&step, resolved.as_deref()));
                }
                let expected = canonical_root.join(&prefix);
                match fs::canonicalize(&step) {
                    Ok(actual) => {
                        if !canonical_paths_equal(&actual, &expected) {
                            return Err(symlink_path_error(&step, Some(&actual)));
                        }
                    }
                    Err(error)
                        if error.kind() == std::io::ErrorKind::NotFound
                            && is_windows_reparse_point(&meta) =>
                    {
                        return Err(symlink_path_error(&step, None));
                    }
                    Err(error) => {
                        return Err(format!("无法访问目录 {}：{}", step.display(), error));
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(error) => return Err(format!("无法访问目录 {}：{}", step.display(), error)),
        }
    }
    Ok(())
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
            let mut sources = strings(&item["sources"]);
            let mut target = if input["version"] != 5 && item["scope"] == "user" {
                target_migration(text(item, "target"))
            } else {
                text(item, "target").trim().into()
            };
            let raw_name = text(item, "name").trim();
            let unresolved = sources
                .iter()
                .any(|s| s.to_lowercase().contains("{workspace}"))
                || target.to_lowercase().contains("{workspace}");
            if unresolved {
                sources.clear();
                target.clear();
            }
            let empty_default = sources.is_empty()
                && target.is_empty()
                && (raw_name.starts_with("配置 ")
                    || ["{WorkSpace}", "{WorkSpace}-Client"].contains(&raw_name));
            let name = if raw_name.is_empty() || unresolved || empty_default {
                "新配置".to_string()
            } else {
                raw_name.to_owned()
            };
            let mut targets = json!({"claude":item["targets"]["claude"]!=false,"codex":item["targets"]["codex"]!=false});
            for client in ["antigravity", "kiro"] {
                if item["targets"][client] == true {
                    targets[client] = json!(true);
                }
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
    if let Some(rules) = adapters::parse_model_rules(&input["claudeModelMapping"]) {
        config["claudeModelMapping"] = json!(rules);
    }
    if let Some(table) = adapters::ModelMappingTable::from_value(&input["modelMapping"]) {
        config["modelMapping"] = json!(table);
    }
    if let Some(rules) = adapters::parse_model_rules(&input["kiroModelMapping"]) {
        config["kiroModelMapping"] = json!(rules);
    }
    config
}
/// Adds the shipped mapping for display. It is never written back as a user choice.
#[cfg(test)]
pub fn with_defaults(mut config: Value) -> Value {
    config["defaultClaudeModelMapping"] = json!(adapters::default_claude_model_mapping());
    config["defaultModelMapping"] = json!(adapters::default_model_mapping());
    config["defaultKiroModelMapping"] = json!(adapters::default_kiro_model_mapping());
    config["defaultModelMappingMeta"] = json!({"source": "bundled"});
    config
}
#[cfg(test)]
pub fn model_mapping(config: &Value) -> adapters::ModelMappingTable {
    adapters::ModelMappingTable::from_value(&config["modelMapping"])
        .unwrap_or_else(|| adapters::default_model_mapping().clone())
}
impl Sync {
    pub fn new(root: PathBuf, isolated: bool) -> Self {
        Self {
            root,
            isolated,
            diagnostics: None,
            recent_diagnostics: Arc::new(std::sync::Mutex::new(Vec::with_capacity(16))),
            config_lock: Arc::new(tokio::sync::Mutex::new(())),
            op_lock: Arc::new(tokio::sync::RwLock::new(())),
            preview_gen: Arc::new(AtomicU64::new(0)),
            progress: Arc::new(std::sync::Mutex::new(Value::Null)),
            wake: Arc::new(tokio::sync::Notify::new()),
        }
    }
    pub fn with_diagnostics(&self, log: app_diagnostics::Log) -> Self {
        let mut next = self.clone();
        next.diagnostics = Some(log);
        next
    }
    #[allow(dead_code)]
    pub fn recent_diagnostics(&self) -> Vec<Value> {
        self.recent_diagnostics
            .lock()
            .map(|ring| ring.clone())
            .unwrap_or_default()
    }
    pub(super) fn record_memory_diagnostic(
        &self,
        event: &str,
        level: &str,
        summary: &str,
        detail: Value,
    ) {
        let entry = json!({
            "at": storage::iso(millis()),
            "category": "config-sync",
            "event": event,
            "level": level,
            "summary": app_diagnostics::redact_text(summary),
            "detail": app_diagnostics::redact_value(detail),
        });
        if let Ok(mut ring) = self.recent_diagnostics.lock() {
            if ring.len() >= 16 {
                ring.remove(0);
            }
            ring.push(entry);
        }
    }
    pub(super) fn record_diagnostic(&self, event: &str, level: &str, summary: &str, detail: Value) {
        self.record_memory_diagnostic(event, level, summary, detail.clone());
        if let Some(log) = &self.diagnostics {
            log.record("config-sync", event, level, summary, detail);
        }
    }
    /// Adds bundled default mappings for display.
    /// These read-only fields are stripped by `normalize` and never stored as user choices.
    pub fn with_defaults(&self, mut config: Value) -> Value {
        config["defaultClaudeModelMapping"] = json!(adapters::default_claude_model_mapping());
        config["defaultModelMapping"] = json!(adapters::default_model_mapping());
        config["defaultKiroModelMapping"] = json!(adapters::default_kiro_model_mapping());
        config["defaultModelMappingMeta"] = json!({"source": "bundled"});
        config
    }
    pub fn effective_claude_model_mapping(&self, config: &Value) -> Vec<adapters::ModelRule> {
        adapters::parse_model_rules(&config["claudeModelMapping"])
            .unwrap_or_else(|| adapters::default_claude_model_mapping().to_vec())
    }
    pub fn effective_model_mapping(&self, config: &Value) -> adapters::ModelMappingTable {
        adapters::ModelMappingTable::from_value(&config["modelMapping"])
            .unwrap_or_else(|| adapters::default_model_mapping().clone())
    }
    pub fn effective_kiro_model_mapping(&self, config: &Value) -> Vec<adapters::ModelRule> {
        adapters::parse_model_rules(&config["kiroModelMapping"])
            .unwrap_or_else(|| adapters::default_kiro_model_mapping().to_vec())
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
        *progress = json!({
            "profileId": profile,
            "progressId": token,
            "phase": phase,
            "completed": completed,
            "total": total,
        });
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
    fn resolve_home(&self, cache: Option<&mut PathCache>) -> Result<PathBuf> {
        if let Some(cache) = cache {
            if let Some(home) = &cache.home {
                return Ok(home.clone());
            }
            let home = self.resolve_home(None)?;
            cache.home = Some(home.clone());
            return Ok(home);
        }
        if self.isolated {
            Ok(self.root.join("home"))
        } else {
            Ok(PathBuf::from(
                std::env::var("HOME")
                    .or_else(|_| std::env::var("USERPROFILE"))
                    .map_err(|_| "无法确定用户目录")?,
            ))
        }
    }
    fn normalize_raw_path(&self, raw: &str, cache: Option<&mut PathCache>) -> Result<PathBuf> {
        let home = self.resolve_home(cache)?;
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
        Ok(path.components().collect())
    }
    pub(super) fn canonical_app_root(&self, cache: Option<&mut PathCache>) -> Result<PathBuf> {
        if let Some(cache) = cache {
            if let Some(root) = &cache.app_canonical_root {
                return Ok(root.clone());
            }
            let resolved = resolve_canonical_existing_or_ancestor(&self.root, true)?;
            cache.app_canonical_root = Some(resolved.clone());
            return Ok(resolved);
        }
        resolve_canonical_existing_or_ancestor(&self.root, true)
    }
    pub(super) fn resolve_canonical_root(
        &self,
        path: &Path,
        require_dir: bool,
        cache: Option<&mut PathCache>,
    ) -> Result<PathBuf> {
        let canonical = resolve_canonical_existing_or_ancestor(path, require_dir)?;
        if self.isolated {
            let app_canon = self.canonical_app_root(cache)?;
            if !canonical_starts_with(&canonical, &app_canon) {
                return Err("测试同步路径越出隔离目录".into());
            }
        }
        Ok(canonical)
    }
    pub(super) fn resolve_anchor(
        &self,
        raw: &str,
        mut cache: Option<&mut PathCache>,
    ) -> Result<TargetAnchor> {
        if let Some(cache) = cache.as_deref() {
            if let Some((_, anchor)) = cache.anchors.iter().find(|(k, _)| k == raw) {
                return Ok(anchor.clone());
            }
        }
        let root = self.normalize_raw_path(raw, cache.as_deref_mut())?;
        let canonical = self.resolve_canonical_root(&root, true, cache.as_deref_mut())?;
        let anchor = TargetAnchor { root, canonical };
        if let Some(cache) = cache {
            cache.anchors.push((raw.to_owned(), anchor.clone()));
        }
        Ok(anchor)
    }
    pub(super) fn verify_private_path(
        &self,
        path: &Path,
        cache: Option<&mut PathCache>,
    ) -> Result<()> {
        if !path.is_absolute()
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err("同步路径必须为绝对路径，不能包含上级目录".into());
        }
        let canonical_root = self.canonical_app_root(cache)?;
        verify_physical_descendant(&self.root, &canonical_root, path)
    }
    /// Walks each existing component strictly inside `anchor.root` along `relative_parent`.
    /// Returns the shallowest symlink, junction, mount redirect, or non-directory obstacle
    /// without ever traversing through it.
    pub(super) fn inspect_target_parent(
        &self,
        anchor: &TargetAnchor,
        relative_parent: &Path,
        mut cache: Option<&mut PathCache>,
        allow_missing_cache: bool,
    ) -> Result<Option<ParentObstacle>> {
        if relative_parent.as_os_str().is_empty() {
            return Ok(None);
        }
        let mut prefix = PathBuf::new();
        for component in relative_parent.components() {
            if !matches!(component, std::path::Component::Normal(_)) {
                return Err("生成路径不安全".into());
            }
            prefix.push(component);
            let step_path = anchor.root.join(&prefix);
            if let Some(cache) = cache.as_deref() {
                if cache.verified_existing.contains(&step_path) {
                    continue;
                }
                if let Some((_, obs)) = cache.parent_obstacles.iter().find(|(p, _)| *p == step_path)
                {
                    return Ok(Some(obs.clone()));
                }
                if allow_missing_cache && cache.verified_missing.contains(&step_path) {
                    return Ok(None);
                }
            }
            match fs::symlink_metadata(&step_path) {
                Ok(meta) => {
                    let is_symlink = meta.file_type().is_symlink();
                    let mut is_redirect = is_symlink;
                    let mut redirected_target = None;
                    if !is_redirect && meta.is_dir() {
                        let expected_canon = anchor.canonical.join(&prefix);
                        match fs::canonicalize(&step_path) {
                            Ok(actual) => {
                                if !canonical_paths_equal(&actual, &expected_canon) {
                                    is_redirect = true;
                                    redirected_target = Some(display_resolved_path(&actual));
                                }
                            }
                            Err(error)
                                if error.kind() == std::io::ErrorKind::NotFound
                                    && is_windows_reparse_point(&meta) =>
                            {
                                is_redirect = true;
                            }
                            Err(error) => {
                                return Err(format!(
                                    "无法访问目标目录 {}：{}",
                                    step_path.display(),
                                    error
                                ));
                            }
                        }
                    }
                    if is_redirect || !meta.is_dir() {
                        let obstacle = ParentObstacle {
                            path: step_path.clone(),
                            relative: prefix.to_string_lossy().replace('\\', "/"),
                            identity: parent_obstacle_identity(&step_path, &meta),
                            is_link: is_redirect,
                            link_target: describe_link_target(&step_path).or(redirected_target),
                            managed_link: false,
                        };
                        if let Some(cache) = cache.as_deref_mut() {
                            cache.parent_obstacles.push((step_path, obstacle.clone()));
                        }
                        return Ok(Some(obstacle));
                    }
                    if let Some(cache) = cache.as_deref_mut() {
                        cache.verified_existing.insert(step_path);
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    if allow_missing_cache {
                        if let Some(cache) = cache.as_deref_mut() {
                            cache.verified_missing.insert(step_path);
                        }
                    }
                    return Ok(None);
                }
                Err(error) => {
                    return Err(format!(
                        "无法访问目标目录 {}：{}",
                        step_path.display(),
                        error
                    ));
                }
            }
        }
        Ok(None)
    }
    pub(super) fn verify_target_parent(
        &self,
        anchor: &TargetAnchor,
        parent: &Path,
        cache: Option<&mut PathCache>,
        allow_missing_cache: bool,
    ) -> Result<()> {
        if !parent.is_absolute()
            || parent
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err("同步路径必须为绝对路径，不能包含上级目录".into());
        }
        if self.isolated && !parent.starts_with(&self.root) {
            return Err("测试同步路径越出隔离目录".into());
        }
        let rel = parent
            .strip_prefix(&anchor.root)
            .map_err(|_| "同步目标与配置目录不一致".to_owned())?;
        if let Some(obs) = self.inspect_target_parent(anchor, rel, cache, allow_missing_cache)? {
            if obs.is_link {
                return Err(format_link_error(
                    "同步目录不能经过符号链接：",
                    &obs.path,
                    "实际指向",
                    obs.link_target.as_deref(),
                ));
            }
            return Err(format!("同步路径不是目录：{}", obs.path.display()));
        }
        Ok(())
    }
    pub(super) fn validate_profile_cached(
        &self,
        profile: &Value,
        cache: &mut PathCache,
    ) -> Result<()> {
        let target = text(profile, "target");
        if target.is_empty() {
            return Ok(());
        }
        let target_anchor = self.resolve_anchor(target, Some(cache))?;
        let raw_sources = strings(&profile["sources"]);
        let sources = raw_sources
            .iter()
            .map(|s| self.resolve_anchor(s, Some(cache)))
            .collect::<Result<Vec<_>>>()?;
        let mut enabled_leaves: Vec<(PathBuf, PathBuf)> = Vec::new();
        for (client, leaves) in [
            ("claude", &[".claude", "CLAUDE.md"][..]),
            ("codex", &[".agents", ".codex", "AGENTS.md"][..]),
            ("antigravity", &[".agents", "AGENTS.md"][..]),
            ("kiro", &[".kiro/agents", ".kiro/skills", "AGENTS.md"][..]),
        ] {
            if profile["targets"][client] != true {
                continue;
            }
            for leaf in leaves {
                enabled_leaves.push((
                    target_anchor.root.join(leaf),
                    target_anchor.canonical.join(leaf),
                ));
            }
        }
        for (raw_source, src) in raw_sources.iter().zip(&sources) {
            for (logical_leaf, canonical_leaf) in &enabled_leaves {
                if src.root == target_anchor.root
                    || canonical_paths_equal(&src.canonical, &target_anchor.canonical)
                    || paths_overlap(&src.root, logical_leaf)
                    || paths_overlap(&src.canonical, canonical_leaf)
                {
                    return Err(format!("来源目录不能与实际写入目录重叠：{raw_source}"));
                }
            }
            // Guard against a source subdirectory symlink redirecting into a managed output directory.
            for sub in [
                "skills",
                "agents",
                ".claude/skills",
                ".claude/agents",
                ".agents/skills",
                ".agents/agents",
                ".codex/agents",
            ] {
                let candidate = src.root.join(sub);
                if let Ok(actual) = fs::canonicalize(&candidate) {
                    for (_, canonical_leaf) in &enabled_leaves {
                        if paths_overlap(&actual, canonical_leaf) {
                            return Err(format!(
                                "来源目录不能与实际写入目录重叠：{}（实际指向 {}）",
                                candidate.display(),
                                display_resolved_path(&actual)
                            ));
                        }
                    }
                }
            }
        }
        Ok(())
    }
    fn validate_save(&self, previous: Option<&Value>, config: &Value) -> Result<()> {
        let mut cache = PathCache::default();
        let prev_profiles = previous.and_then(|v| v["profiles"].as_array());
        for profile in config["profiles"].as_array().unwrap() {
            let id = text(profile, "id");
            let changed = match prev_profiles {
                None => true,
                Some(list) => match list.iter().find(|old| text(old, "id") == id) {
                    None => true,
                    Some(old) => {
                        old["target"] != profile["target"]
                            || old["sources"] != profile["sources"]
                            || old["targets"] != profile["targets"]
                    }
                },
            };
            if changed {
                self.validate_profile_cached(profile, &mut cache)?;
            }
        }
        Ok(())
    }
    pub async fn save(&self, input: Value) -> Result<Value> {
        let _guard = self.config_lock.lock().await;
        let config = normalize(&input);
        let source = read(&self.path())?;
        let previous = source
            .as_deref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .map(|v| normalize(&v));
        if let Err(error) = self.validate_save(previous.as_ref(), &config) {
            self.record_diagnostic(
                "save-failed",
                "error",
                &error,
                json!({
                    "activeProfileId": config["activeProfileId"],
                    "profileCount": config["profiles"].as_array().map(Vec::len).unwrap_or(0),
                }),
            );
            return Err(error);
        }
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
        self.wake.notify_one();
        Ok(self.with_defaults(config))
    }
    pub fn open_path(&self, input: &Value) -> Result<PathBuf> {
        let config = self.read_config()?;
        let profile = config["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == input["profileId"])
            .ok_or("同步配置不存在")?;
        let path = self.normalize_raw_path(text(input, "filePath"), None)?;
        let mut cache = PathCache::default();
        let mut allowed_roots = Vec::new();
        for s in strings(&profile["sources"]) {
            if let Ok(anchor) = self.resolve_anchor(&s, Some(&mut cache)) {
                allowed_roots.push(anchor);
            }
        }
        let target_raw = text(profile, "target");
        if !target_raw.is_empty() {
            if let Ok(anchor) = self.resolve_anchor(target_raw, Some(&mut cache)) {
                allowed_roots.push(anchor);
            }
        }
        let logical_match = allowed_roots
            .iter()
            .any(|anchor| canonical_starts_with(&path, &anchor.root));
        if !logical_match || !path.exists() {
            return Err("只能打开当前配置中存在的源文件或目标文件".into());
        }
        if self.isolated {
            let canon = fs::canonicalize(&path).map_err(err)?;
            let app_canon = self.canonical_app_root(Some(&mut cache))?;
            if !canonical_starts_with(&canon, &app_canon) {
                return Err("测试同步路径越出隔离目录".into());
            }
        }
        Ok(path)
    }
    fn read_target_diff_bytes(
        &self,
        target_anchor: &TargetAnchor,
        path: &Path,
        cache: &mut PathCache,
        allow_non_regular_as_none: bool,
    ) -> Result<Option<(Vec<u8>, bool)>> {
        let rel = path
            .strip_prefix(&target_anchor.root)
            .map_err(|_| "只能查看当前配置范围内的本地文件差异".to_owned())?;
        let rel_parent = rel.parent().unwrap_or_else(|| Path::new(""));
        if let Some(obs) =
            self.inspect_target_parent(target_anchor, rel_parent, Some(cache), false)?
        {
            if allow_non_regular_as_none {
                return Ok(None);
            }
            if obs.is_link {
                return Err("目标路径经过符号链接，已拒绝读取".into());
            }
            return Err("目标父路径不是目录，无法读取差异".into());
        }
        match fs::symlink_metadata(path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || is_windows_reparse_point(&meta) {
                    if allow_non_regular_as_none {
                        return Ok(None);
                    }
                    return Err("目标文件为符号链接，已拒绝读取".into());
                }
                if !meta.is_file() {
                    return Ok(None);
                }
                if self.isolated {
                    let canon = fs::canonicalize(path).map_err(err)?;
                    let app_canon = self.canonical_app_root(Some(cache))?;
                    if !canonical_starts_with(&canon, &app_canon) {
                        return Err("测试同步路径越出隔离目录".into());
                    }
                }
                read_bytes_limited(path, DIFF_MAX_BYTES).map(Some)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(err(e)),
        }
    }
    fn read_source_diff_bytes(
        &self,
        source_anchors: &[TargetAnchor],
        path: &Path,
        cache: &mut PathCache,
    ) -> Result<Option<(Vec<u8>, bool)>> {
        if !source_anchors
            .iter()
            .any(|anchor| canonical_starts_with(path, &anchor.root))
        {
            return Err("只能查看当前配置范围内的源文件差异".into());
        }
        match fs::symlink_metadata(path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || is_windows_reparse_point(&meta) {
                    let canon = fs::canonicalize(path).map_err(|_| broken_symlink_error(path))?;
                    if self.isolated {
                        let app_canon = self.canonical_app_root(Some(cache))?;
                        if !canonical_starts_with(&canon, &app_canon) {
                            return Err("测试同步路径越出隔离目录".into());
                        }
                    }
                    if !source_anchors
                        .iter()
                        .any(|anchor| canonical_starts_with(&canon, &anchor.canonical))
                    {
                        return Err("源文件符号链接越出源目录范围，已拒绝读取".into());
                    }
                    if !fs::metadata(&canon).is_ok_and(|m| m.is_file()) {
                        return Ok(None);
                    }
                    return read_bytes_limited(&canon, DIFF_MAX_BYTES).map(Some);
                }
                if !meta.is_file() {
                    return Ok(None);
                }
                read_bytes_limited(path, DIFF_MAX_BYTES).map(Some)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(err(e)),
        }
    }
    pub fn preview_diff(&self, input: &Value) -> Result<Value> {
        let relative_path = text(input, "relativePath").trim().replace('\\', "/");
        if relative_path.is_empty()
            || Path::new(&relative_path).is_absolute()
            || relative_path
                .split('/')
                .any(|seg| seg.is_empty() || seg == "." || seg == "..")
            || Path::new(&relative_path)
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err("待比较的相对路径不安全".into());
        }

        let config = if input["profiles"].is_array() {
            normalize(input)
        } else {
            self.read_config()?
        };
        let requested_profile_id = text(input, "profileId").trim();
        let profiles = config["profiles"].as_array().ok_or("同步配置不存在")?;
        let profile = if !requested_profile_id.is_empty() {
            profiles
                .iter()
                .find(|p| text(p, "id") == requested_profile_id)
        } else {
            profiles
                .iter()
                .find(|p| p["id"] == config["activeProfileId"])
        }
        .ok_or("同步配置不存在")?
        .clone();

        let mut cache = PathCache::default();
        let mut source_anchors = Vec::new();
        for s in strings(&profile["sources"]) {
            if let Ok(anchor) = self.resolve_anchor(&s, Some(&mut cache)) {
                source_anchors.push(anchor);
            }
        }
        let target_raw = text(&profile, "target");
        let target_anchor = if target_raw.is_empty() {
            None
        } else {
            Some(self.resolve_anchor(target_raw, Some(&mut cache))?)
        };

        let requested_source_raw = text(input, "sourcePath").trim();
        let requested_source = if requested_source_raw.is_empty() {
            None
        } else {
            let path = self.normalize_raw_path(requested_source_raw, Some(&mut cache))?;
            let in_sources = source_anchors
                .iter()
                .any(|anchor| canonical_starts_with(&path, &anchor.root));
            let in_merged_target = relative_path == ".codex/config.toml"
                && target_anchor
                    .as_ref()
                    .is_some_and(|anchor| canonical_starts_with(&path, &anchor.root));
            if !in_sources && !in_merged_target {
                return Err("只能查看当前配置范围内的源文件差异".into());
            }
            Some(path)
        };

        let requested_target_raw = text(input, "targetPath").trim();
        let requested_target = if requested_target_raw.is_empty() {
            None
        } else {
            let path = self.normalize_raw_path(requested_target_raw, Some(&mut cache))?;
            let in_target = target_anchor
                .as_ref()
                .is_some_and(|anchor| canonical_starts_with(&path, &anchor.root));
            if !in_target {
                return Err("只能查看当前配置范围内的本地文件差异".into());
            }
            Some(path)
        };

        let requested_kind = text(input, "kind").trim();
        let plan_input = if input["profiles"].is_array() {
            input.clone()
        } else {
            json!({ "profileId": text(&profile, "id") })
        };
        let plan_opt = self.build_plan(&plan_input).ok();

        let mut effective_kind = if requested_kind.is_empty() {
            "update".to_owned()
        } else {
            requested_kind.to_owned()
        };
        let mut source_data: Option<(Vec<u8>, bool)> = None;
        let mut target_data: Option<(Vec<u8>, bool)> = None;
        let mut resolved_source_path: Option<PathBuf> = None;
        let mut resolved_target_path: Option<PathBuf> = None;
        let mut identical_override: Option<bool> = None;
        let mut matched_in_plan = false;

        if let Some(plan) = &plan_opt {
            if let Some(item) = plan.items.iter().find(|item| {
                item.proposal.relative == relative_path
                    && requested_target.as_ref().is_none_or(|rt| {
                        plan::target_identity(&item.proposal.path) == plan::target_identity(rt)
                    })
            }) {
                matched_in_plan = true;
                effective_kind = item.kind.clone();
                source_data = Some(read_payload_limited(
                    &item.proposal.payload,
                    DIFF_MAX_BYTES,
                )?);
                if item.parent_obstacle.is_none() && item.obstacle.is_none() {
                    if let Some(anchor) = &target_anchor {
                        target_data = self.read_target_diff_bytes(
                            anchor,
                            &item.proposal.path,
                            &mut cache,
                            false,
                        )?;
                    }
                }
                if item.proposal.source != item.proposal.path && item.proposal.source.exists() {
                    resolved_source_path = Some(item.proposal.source.clone());
                }
                if fs::symlink_metadata(&item.proposal.path).is_ok() {
                    resolved_target_path = Some(item.proposal.path.clone());
                }
            } else if let Some(link) = plan
                .links
                .iter()
                .find(|link| link.proposal.relative == relative_path)
            {
                matched_in_plan = true;
                effective_kind = link.kind.clone();
                identical_override = Some(link.kind == "adopt");
                if link.proposal.source.exists() {
                    resolved_source_path = Some(link.proposal.source.clone());
                }
                if fs::symlink_metadata(&link.proposal.path).is_ok() {
                    resolved_target_path = Some(link.proposal.path.clone());
                }
            } else if let Some(rem) = plan
                .removals
                .iter()
                .find(|rem| text(rem, "relativePath") == relative_path)
            {
                matched_in_plan = true;
                effective_kind = "remove".to_owned();
                let target_path = PathBuf::from(text(rem, "targetPath"));
                let metadata_only = rem["metadataOnly"] == true;
                let is_pkg_dir = plan::is_skill_package_dir(text(rem, "resource"), &relative_path);
                if !metadata_only && !is_pkg_dir {
                    if let Some(anchor) = &target_anchor {
                        target_data =
                            self.read_target_diff_bytes(anchor, &target_path, &mut cache, false)?;
                    }
                }
                if fs::symlink_metadata(&target_path).is_ok() {
                    resolved_target_path = Some(target_path);
                }
            }
        }

        if !matched_in_plan {
            let fallback_target = requested_target.clone().or_else(|| {
                target_anchor
                    .as_ref()
                    .map(|anchor| anchor.root.join(&relative_path))
            });
            if let (Some(anchor), Some(tp)) = (&target_anchor, &fallback_target) {
                target_data = self.read_target_diff_bytes(anchor, tp, &mut cache, false)?;
            }
            if let Some(sp) = &requested_source {
                if source_anchors
                    .iter()
                    .any(|anchor| canonical_starts_with(sp, &anchor.root))
                {
                    source_data = self.read_source_diff_bytes(&source_anchors, sp, &mut cache)?;
                }
            }
            if let Some(sp) = requested_source {
                if sp.exists()
                    && fallback_target
                        .as_ref()
                        .is_none_or(|tp| !canonical_paths_equal(&sp, tp))
                {
                    resolved_source_path = Some(sp);
                }
            }
            if let Some(tp) = fallback_target {
                if fs::symlink_metadata(&tp).is_ok() {
                    resolved_target_path = Some(tp);
                }
            }
        }

        let mut truncated = false;
        let mut binary = false;
        let mut source_text: Option<String> = None;
        let mut target_text: Option<String> = None;
        let mut raw_source_bytes: Option<Vec<u8>> = None;
        let mut raw_target_bytes: Option<Vec<u8>> = None;

        if let Some((bytes, is_trunc)) = source_data {
            truncated |= is_trunc;
            let (decoded, is_bin) = decode_diff_bytes(&bytes, is_trunc);
            if is_bin {
                binary = true;
            } else {
                source_text = decoded;
                raw_source_bytes = Some(bytes);
            }
        }
        if let Some((bytes, is_trunc)) = target_data {
            truncated |= is_trunc;
            let (decoded, is_bin) = decode_diff_bytes(&bytes, is_trunc);
            if is_bin {
                binary = true;
            } else {
                target_text = decoded;
                raw_target_bytes = Some(bytes);
            }
        }
        if binary {
            source_text = None;
            target_text = None;
            truncated = false;
        }

        let identical = if let Some(flag) = identical_override {
            flag
        } else if binary {
            effective_kind == "adopt" || effective_kind == "unchanged"
        } else {
            match (&raw_source_bytes, &raw_target_bytes) {
                (Some(src), Some(tgt)) => {
                    if truncated {
                        effective_kind == "adopt" || effective_kind == "unchanged"
                    } else {
                        src == tgt
                    }
                }
                _ => false,
            }
        };

        Ok(json!({
            "relativePath": relative_path,
            "kind": effective_kind,
            "sourceText": source_text,
            "targetText": target_text,
            "sourcePath": resolved_source_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            "targetPath": resolved_target_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            "binary": binary,
            "truncated": truncated,
            "identical": identical,
        }))
    }
    pub async fn preview_diff_async(&self, input: Value) -> Result<Value> {
        let _guard = self.op_lock.read().await;
        let this = self.clone();
        tokio::task::spawn_blocking(move || this.preview_diff(&input))
            .await
            .map_err(|_| "同步差异读取任务失败".to_string())?
    }
}

const DIFF_MAX_BYTES: usize = 256 * 1024;

fn read_bytes_limited(path: &Path, limit: usize) -> Result<(Vec<u8>, bool)> {
    use std::io::Read;
    let mut file = fs::File::open(path).map_err(err)?;
    let mut buf = Vec::new();
    let max_read = (limit as u64).saturating_add(1);
    file.by_ref()
        .take(max_read)
        .read_to_end(&mut buf)
        .map_err(err)?;
    let truncated = buf.len() > limit;
    if truncated {
        buf.truncate(limit);
    }
    Ok((buf, truncated))
}

fn read_payload_limited(payload: &plan::Payload, limit: usize) -> Result<(Vec<u8>, bool)> {
    match payload {
        plan::Payload::Bytes(bytes) => {
            if bytes.len() > limit {
                Ok((bytes[..limit].to_vec(), true))
            } else {
                Ok((bytes.to_vec(), false))
            }
        }
        plan::Payload::SourceFile { path, .. } => read_bytes_limited(path, limit),
    }
}

fn decode_diff_bytes(bytes: &[u8], truncated: bool) -> (Option<String>, bool) {
    if bytes.contains(&0) {
        return (None, true);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => (Some(text.to_owned()), false),
        Err(error) => {
            if truncated && error.error_len().is_none() && bytes.len() - error.valid_up_to() < 4 {
                if let Ok(text) = std::str::from_utf8(&bytes[..error.valid_up_to()]) {
                    return (Some(text.to_owned()), false);
                }
            }
            (None, true)
        }
    }
}
/// Path, size and modification time of every file the planner would read.
/// Only directories and instruction files that `plan::collect` inspects are walked,
/// avoiding unrelated workspace trees (such as knowledge bases or build output).
fn source_signature(sources: &[PathBuf], isolated_root: Option<&Path>) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let entry_hash = |path: &Path, len: u64, modified: Option<std::time::SystemTime>| {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        (path, len, modified).hash(&mut hash);
        hash.finish()
    };
    let mut total = 0u64;
    let mut pending = vec![];
    let mut seen_canon_dirs = HashSet::new();
    let mut push_dir = |dir: PathBuf, pending: &mut Vec<PathBuf>| {
        let Ok(canon) = fs::canonicalize(&dir) else {
            return;
        };
        if isolated_root.is_some_and(|root| !canonical_starts_with(&canon, root)) {
            return;
        }
        if seen_canon_dirs.insert(normalize_canonical_key(&canon)) {
            pending.push(dir);
        }
    };
    for source in sources {
        if !source.is_dir() {
            total = total.wrapping_add(entry_hash(source, u64::MAX, None));
            continue;
        }
        for name in [
            "X3CLAUDE.md",
            "CLAUDE.md",
            "X3AGENTS.md",
            "AGENTS.md",
            "X3AGENT.md",
            "AGENT.md",
        ] {
            let file = source.join(name);
            if let Ok(metadata) = fs::metadata(&file) {
                if metadata.is_file() {
                    if let Ok(canon) = fs::canonicalize(&file) {
                        if isolated_root.is_none_or(|root| canonical_starts_with(&canon, root)) {
                            total = total.wrapping_add(entry_hash(
                                &file,
                                metadata.len(),
                                metadata.modified().ok(),
                            ));
                        }
                    }
                }
            }
        }
        let direct_resource = source.file_name().is_some_and(|n| {
            let s = n.to_string_lossy();
            s.eq_ignore_ascii_case("skills") || s.eq_ignore_ascii_case("agents")
        }) || source.join("SKILL.md").is_file();
        if direct_resource {
            push_dir(source.clone(), &mut pending);
        }
        for sub in [
            "skills",
            "agents",
            ".claude/skills",
            ".claude/agents",
            ".agents/skills",
            ".agents/agents",
            ".codex/agents",
        ] {
            let dir = source.join(sub);
            if fs::metadata(&dir).is_ok_and(|m| m.is_dir()) {
                push_dir(dir, &mut pending);
            }
        }
    }
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).ok()?.flatten() {
            if plan::ignored(&entry.file_name().to_string_lossy()) {
                continue;
            }
            let path = entry.path();
            let Ok(metadata) = fs::metadata(&path) else {
                continue;
            };
            if metadata.is_dir() {
                push_dir(path, &mut pending);
            } else if metadata.is_file() {
                if let Ok(canon) = fs::canonicalize(&path) {
                    if isolated_root.is_none_or(|root| canonical_starts_with(&canon, root)) {
                        total = total.wrapping_add(entry_hash(
                            &path,
                            metadata.len(),
                            metadata.modified().ok(),
                        ));
                    }
                }
            }
        }
    }
    Some(total)
}
impl Sync {
    fn profile_mapping_signature(&self, config: &Value, profile: &Value) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        if profile["targets"]["claude"] == true {
            serde_json::to_string(&self.effective_claude_model_mapping(config))
                .unwrap_or_default()
                .hash(&mut hash);
        }
        if profile["targets"]["codex"] == true {
            serde_json::to_string(&self.effective_model_mapping(config))
                .unwrap_or_default()
                .hash(&mut hash);
        }
        if profile["targets"]["kiro"] == true {
            serde_json::to_string(&self.effective_kiro_model_mapping(config))
                .unwrap_or_default()
                .hash(&mut hash);
        }
        hash.finish()
    }
    /// Signatures of profiles that can sync now, keyed by profile and source list.
    fn auto_signatures(&self) -> HashMap<String, u64> {
        let Ok(config) = self.read_config() else {
            return HashMap::new();
        };
        if config["autoSync"] == false {
            return HashMap::new();
        }
        let mut cache = PathCache::default();
        let isolated_root = if self.isolated {
            self.canonical_app_root(Some(&mut cache)).ok()
        } else {
            None
        };
        config["profiles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|profile| {
                !text(profile, "target").is_empty()
                    && (profile["targets"]["claude"] == true
                        || profile["targets"]["codex"] == true
                        || profile["targets"]["antigravity"] == true
                        || profile["targets"]["kiro"] == true)
            })
            .filter_map(|profile| {
                let sources = strings(&profile["sources"]);
                let paths = sources
                    .iter()
                    .map(|source| {
                        self.resolve_anchor(source, Some(&mut cache))
                            .map(|anchor| anchor.root)
                    })
                    .collect::<Result<Vec<_>>>()
                    .ok()
                    .filter(|paths| !paths.is_empty())?;
                let key = format!(
                    "{}\n{}\n{}",
                    text(profile, "id"),
                    sources.join("\n"),
                    text(profile, "target")
                );
                let signature = source_signature(&paths, isolated_root.as_deref())?
                    .wrapping_add(self.profile_mapping_signature(&config, profile));
                Some((key, signature))
            })
            .collect()
    }
    /// Syncs a profile after its sources change and stay unchanged for one more check.
    pub fn start_auto_sync(&self, notify: Arc<dyn Fn(Value) + Send + std::marker::Sync>) {
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut known: HashMap<String, u64> = HashMap::new();
            let mut changed: HashMap<String, u64> = HashMap::new();
            let mut idle_sleep = false;
            let mut poll_secs: u64 = 2;
            loop {
                if idle_sleep {
                    this.wake.notified().await;
                    idle_sleep = false;
                    poll_secs = 2;
                } else {
                    let wake = this.wake.notified();
                    tokio::select! {
                        _ = tokio::time::sleep(std::time::Duration::from_secs(poll_secs)) => {},
                        _ = wake => { poll_secs = 2; },
                    }
                }
                // Skip polling while a manual preview or sync run is actively working.
                if this.op_lock.try_write().is_err() {
                    continue;
                }
                let reader = this.clone();
                let Ok(current) =
                    tokio::task::spawn_blocking(move || reader.auto_signatures()).await
                else {
                    continue;
                };
                if current.is_empty() {
                    known.clear();
                    changed.clear();
                    idle_sleep = true;
                    poll_secs = 2;
                    continue;
                }
                let mut had_activity = false;
                for (key, signature) in &current {
                    match known.get(key) {
                        // Startup, enabling the switch and edited profiles also sync
                        // once, so existing differences do not wait for a later edit.
                        Some(previous) if previous == signature => {
                            if changed
                                .remove(key)
                                .is_some_and(|pending| pending == *signature)
                            {
                                had_activity = true;
                                let profile_id = key.split('\n').next().unwrap_or("").to_owned();
                                let result =
                                    this.run(json!({"profileId":profile_id,"auto":true})).await;
                                notify(match result {
                                    Ok(result) => json!({"profileId":profile_id,"result":result}),
                                    Err(error) => json!({"profileId":profile_id,"error":error}),
                                });
                            }
                        }
                        _ => {
                            had_activity = true;
                            changed.insert(key.clone(), *signature);
                        }
                    }
                }
                changed.retain(|key, _| current.contains_key(key));
                known = current;
                poll_secs = if had_activity || !changed.is_empty() {
                    2
                } else {
                    (poll_secs * 2).min(10)
                };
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
        let first = source_signature(std::slice::from_ref(&root), None).unwrap();
        assert_eq!(
            first,
            source_signature(std::slice::from_ref(&root), None).unwrap()
        );
        fs::write(root.join("skills/a/SKILL.md"), "one").unwrap();
        let second = source_signature(std::slice::from_ref(&root), None).unwrap();
        assert_ne!(first, second);
        fs::create_dir_all(root.join("unrelated/deep")).unwrap();
        fs::write(root.join("unrelated/deep/ignored.txt"), "noise").unwrap();
        assert_eq!(
            second,
            source_signature(std::slice::from_ref(&root), None).unwrap()
        );
        fs::remove_file(root.join("skills/a/SKILL.md")).unwrap();
        assert_ne!(
            second,
            source_signature(std::slice::from_ref(&root), None).unwrap()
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
    #[test]
    fn canonical_path_normalization_handles_platform_prefixes() {
        #[cfg(windows)]
        {
            assert!(canonical_paths_equal(
                Path::new(r"\\?\UNC\server\share\Client"),
                Path::new(r"\\server\share\client\")
            ));
            assert!(canonical_paths_equal(
                Path::new(r"\\?\G:\OBT-GI\Program\Client"),
                Path::new("g:/obt-gi/program/client")
            ));
            assert!(canonical_starts_with(
                Path::new(r"\\?\UNC\server\share\Client\.claude\skills"),
                Path::new(r"\\server\share\Client")
            ));
            assert_eq!(
                display_resolved_path(Path::new(r"\\?\UNC\server\share\Client")),
                r"\\server\share\Client"
            );
            assert_eq!(
                display_resolved_path(Path::new(r"\\?\Volume{1234}\Program\Client")),
                r"\\?\Volume{1234}\Program\Client"
            );
        }
        #[cfg(not(windows))]
        {
            assert!(canonical_starts_with(
                Path::new("/tmp/project/.claude/skills"),
                Path::new("/tmp/project")
            ));
            assert!(!canonical_starts_with(
                Path::new("/tmp/project-other/.claude"),
                Path::new("/tmp/project")
            ));
        }
    }
    #[test]
    fn preview_diff_covers_converted_update_add_remove_binary_truncation_and_bounds() {
        let root = std::env::temp_dir().join(format!(
            "xwx-preview-diff-test-{}-{}",
            std::process::id(),
            millis()
        ));
        let _ = fs::remove_dir_all(&root);
        let data_root = root.join("data");
        let source_root = root.join("source");
        let target_root = root.join("target");
        let outside_root = root.join("outside");
        fs::create_dir_all(&data_root).unwrap();
        fs::create_dir_all(source_root.join("agents")).unwrap();
        fs::create_dir_all(source_root.join("skills/demo/assets")).unwrap();
        fs::create_dir_all(target_root.join(".codex/agents")).unwrap();
        fs::create_dir_all(&outside_root).unwrap();

        fs::write(
            source_root.join("CLAUDE.md"),
            "# New Rule\nKeep it clean.\n",
        )
        .unwrap();
        fs::write(
            source_root.join("agents/reviewer.md"),
            "---\nname: reviewer\ndescription: Review code changes\nmodel: opus\n---\n\nCheck memory and determinism.\n",
        )
        .unwrap();
        fs::write(
            source_root.join("skills/demo/SKILL.md"),
            "---\nname: demo\ndescription: Demo skill\n---\n\nBody.\n",
        )
        .unwrap();
        fs::write(
            source_root.join("skills/demo/assets/icon.bin"),
            [0x89u8, 0x50, 0x4E, 0x47, 0x00, 0xFF, 0xFE],
        )
        .unwrap();
        let big_utf8 = "中文配置行示例\n".repeat(15_000);
        assert!(big_utf8.len() > DIFF_MAX_BYTES);
        fs::write(source_root.join("skills/demo/assets/large.txt"), &big_utf8).unwrap();

        // Outdated converted Codex agent on disk to test update diff against planned TOML.
        fs::write(
            target_root.join(".codex/agents/reviewer.toml"),
            "name = \"reviewer\"\nmodel = \"old-model\"\n",
        )
        .unwrap();
        // Secret file strictly outside profile roots.
        let secret = outside_root.join("secret.txt");
        fs::write(&secret, "TOP_SECRET").unwrap();

        let sync = Sync::new(data_root.clone(), false);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let profile_cfg = json!({
            "version": 5,
            "activeProfileId": "p1",
            "profiles": [{
                "id": "p1",
                "name": "测试配置",
                "sources": [source_root.to_string_lossy()],
                "target": target_root.to_string_lossy(),
                "targets": { "claude": true, "codex": true }
            }]
        });
        rt.block_on(sync.save(profile_cfg)).unwrap();

        // 1. Update with conversion: planned Codex TOML vs existing local TOML.
        let update_diff = sync
            .preview_diff(&json!({
                "profileId": "p1",
                "relativePath": ".codex/agents/reviewer.toml"
            }))
            .unwrap();
        assert_eq!(update_diff["kind"], "update");
        assert_eq!(update_diff["binary"], false);
        assert_eq!(update_diff["truncated"], false);
        assert_eq!(update_diff["identical"], false);
        let planned_toml = update_diff["sourceText"].as_str().unwrap();
        assert!(
            planned_toml.contains("developer_instructions"),
            "sourceText should reflect converted Codex TOML, got: {planned_toml}"
        );
        assert!(!planned_toml.starts_with("---"));
        assert_eq!(
            update_diff["targetText"].as_str().unwrap(),
            "name = \"reviewer\"\nmodel = \"old-model\"\n"
        );
        assert!(update_diff["sourcePath"].as_str().is_some());
        assert!(update_diff["targetPath"].as_str().is_some());

        // 2. Added file: planned content present, local target absent.
        let add_diff = sync
            .preview_diff(&json!({
                "profileId": "p1",
                "relativePath": "CLAUDE.md"
            }))
            .unwrap();
        assert_eq!(add_diff["kind"], "add");
        assert_eq!(
            add_diff["sourceText"].as_str().unwrap(),
            "# New Rule\nKeep it clean.\n"
        );
        assert!(add_diff["targetText"].is_null());
        assert!(add_diff["sourcePath"].as_str().is_some());
        assert!(add_diff["targetPath"].is_null());
        assert_eq!(add_diff["binary"], false);
        assert_eq!(add_diff["identical"], false);

        // 3. Binary file detection (NUL / non-UTF8 bytes).
        let bin_diff = sync
            .preview_diff(&json!({
                "profileId": "p1",
                "relativePath": ".agents/skills/demo/assets/icon.bin"
            }))
            .unwrap();
        assert_eq!(bin_diff["binary"], true);
        assert!(bin_diff["sourceText"].is_null());
        assert!(bin_diff["targetText"].is_null());

        // 4. Oversized UTF-8 file (> 256 KB) cleanly truncates on a UTF-8 boundary without false binary.
        let large_diff = sync
            .preview_diff(&json!({
                "profileId": "p1",
                "relativePath": ".agents/skills/demo/assets/large.txt"
            }))
            .unwrap();
        assert_eq!(large_diff["binary"], false);
        assert_eq!(large_diff["truncated"], true);
        let large_text = large_diff["sourceText"].as_str().unwrap();
        assert!(!large_text.is_empty());
        assert!(large_text.len() <= DIFF_MAX_BYTES);

        // 5. Deleted file: run sync, delete source file, verify remove diff reads current disk target.
        let run_res = rt.block_on(sync.run(json!({ "profileId": "p1" }))).unwrap();
        assert_eq!(run_res["status"], "completed");
        fs::remove_file(source_root.join("CLAUDE.md")).unwrap();
        let remove_diff = sync
            .preview_diff(&json!({
                "profileId": "p1",
                "relativePath": "CLAUDE.md"
            }))
            .unwrap();
        assert_eq!(remove_diff["kind"], "remove");
        assert!(remove_diff["sourceText"].is_null());
        assert!(remove_diff["sourcePath"].is_null());
        assert_eq!(
            remove_diff["targetText"].as_str().unwrap(),
            "# New Rule\nKeep it clean.\n"
        );
        assert!(remove_diff["targetPath"].as_str().is_some());
        assert_eq!(remove_diff["binary"], false);

        // 6. Out-of-bounds path rejections.
        assert!(sync
            .preview_diff(&json!({
                "profileId": "p1",
                "relativePath": "../outside/secret.txt"
            }))
            .is_err());
        assert!(sync
            .preview_diff(&json!({
                "profileId": "p1",
                "relativePath": "CLAUDE.md",
                "sourcePath": secret.to_string_lossy()
            }))
            .is_err());
        assert!(sync
            .preview_diff(&json!({
                "profileId": "p1",
                "relativePath": "CLAUDE.md",
                "targetPath": secret.to_string_lossy()
            }))
            .is_err());
        assert!(sync
            .preview_diff(&json!({
                "profileId": "nonexistent",
                "relativePath": "CLAUDE.md"
            }))
            .is_err());

        // 7. Symlink in target pointing outside must never leak external file contents.
        let escape_link = target_root.join("escape.md");
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&secret, &escape_link).is_ok();
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&secret, &escape_link).is_ok();
        if linked {
            let escape_res = sync.preview_diff(&json!({
                "profileId": "p1",
                "relativePath": "escape.md",
                "targetPath": escape_link.to_string_lossy()
            }));
            assert!(
                escape_res.is_err(),
                "target symlink escape must be rejected, got: {escape_res:?}"
            );
        }

        let _ = fs::remove_dir_all(&root);
    }
}
