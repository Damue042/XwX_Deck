use super::*;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
struct ProposalTarget<'a> {
    client: &'a str,
    merge: bool,
}
#[derive(Clone)]
pub(super) enum Payload {
    Bytes(Arc<[u8]>),
    SourceFile { path: PathBuf, len: u64 },
}
impl Payload {
    pub(super) fn from_vec(bytes: Vec<u8>) -> Self {
        Self::Bytes(Arc::from(bytes))
    }
    pub(super) fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(bytes) => Some(bytes.as_ref()),
            Self::SourceFile { .. } => None,
        }
    }
    pub(super) fn len(&self) -> u64 {
        match self {
            Self::Bytes(bytes) => bytes.len() as u64,
            Self::SourceFile { len, .. } => *len,
        }
    }
    pub(super) fn read_bytes(&self) -> Result<Vec<u8>> {
        match self {
            Self::Bytes(bytes) => Ok(bytes.to_vec()),
            Self::SourceFile { path, .. } => fs::read(path).map_err(err),
        }
    }
    pub(super) fn equals_payload(&self, other: &Self) -> Result<bool> {
        if self.len() != other.len() {
            return Ok(false);
        }
        match (self, other) {
            (Self::Bytes(a), Self::Bytes(b)) => Ok(a.as_ref() == b.as_ref()),
            (Self::SourceFile { path: a, .. }, Self::SourceFile { path: b, .. }) => {
                if a == b {
                    return Ok(true);
                }
                files_equal(a, b)
            }
            (Self::Bytes(a), Self::SourceFile { path: b, .. })
            | (Self::SourceFile { path: b, .. }, Self::Bytes(a)) => bytes_equal_file(a, b),
        }
    }
    pub(super) fn equals_target_file(&self, target: &Path, target_len: u64) -> Result<bool> {
        if self.len() != target_len {
            return Ok(false);
        }
        match self {
            Self::Bytes(expected) => bytes_equal_file(expected, target),
            Self::SourceFile { path: src, .. } => files_equal(src, target),
        }
    }
}
pub(super) fn bytes_equal_file(expected: &[u8], target: &Path) -> Result<bool> {
    let mut file = fs::File::open(target).map_err(err)?;
    let mut buf = [0u8; 65536];
    let mut offset = 0usize;
    loop {
        let n = file.read(&mut buf).map_err(err)?;
        if n == 0 {
            return Ok(offset == expected.len());
        }
        if offset + n > expected.len() || expected[offset..offset + n] != buf[..n] {
            return Ok(false);
        }
        offset += n;
    }
}
fn files_equal(left: &Path, right: &Path) -> Result<bool> {
    let mut a = fs::File::open(left).map_err(err)?;
    let mut b = fs::File::open(right).map_err(err)?;
    let mut buf_a = [0u8; 65536];
    let mut buf_b = [0u8; 65536];
    loop {
        let na = read_chunk(&mut a, &mut buf_a)?;
        let nb = read_chunk(&mut b, &mut buf_b)?;
        if na != nb || buf_a[..na] != buf_b[..nb] {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
    }
}
fn read_chunk(file: &mut fs::File, buf: &mut [u8]) -> Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = file.read(&mut buf[filled..]).map_err(err)?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}
fn check_cancelled(cancel: Option<(&AtomicU64, u64)>) -> Result<()> {
    if let Some((current, expected)) = cancel {
        if current.load(Ordering::Relaxed) != expected {
            return Err("同步预览已由新请求取代".into());
        }
    }
    Ok(())
}
fn worker_count(items: usize) -> usize {
    let available = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    available.clamp(1, 8).min(items.max(1))
}
#[derive(Clone)]
struct Asset {
    resource: String,
    relative: String,
    path: PathBuf,
    flavor: String,
    index: usize,
    payload: Payload,
    package_key: String,
}
impl Asset {
    fn bytes(&self) -> &[u8] {
        self.payload
            .as_bytes()
            .expect("parsed asset must have in-memory bytes")
    }
}
#[derive(Clone)]
pub(super) struct Proposal {
    pub resource: String,
    pub relative: String,
    pub source: PathBuf,
    pub path: PathBuf,
    pub payload: Payload,
    pub index: usize,
    pub priority: usize,
    pub warnings: Vec<String>,
    pub policy_merge: bool,
    pub parent_obstacle: Option<ParentObstacle>,
}
#[derive(Clone)]
pub(super) struct Planned {
    pub proposal: Proposal,
    pub kind: String,
    pub previous: Value,
    pub obstacle: Option<String>,
    pub parent_obstacle: Option<ParentObstacle>,
}
#[derive(Clone)]
pub(super) struct DirLinkProposal {
    pub resource: String,
    pub relative: String,
    pub source: PathBuf,
    pub path: PathBuf,
    pub link_target: PathBuf,
    pub link_target_relative: String,
    pub canonical_dir_prefix: String,
    pub warnings: Vec<String>,
    pub parent_obstacle: Option<ParentObstacle>,
    pub fallback_files: Vec<Proposal>,
}
#[derive(Clone)]
pub(super) enum LinkReplaceKind {
    None,
    ManagedCopyDir(Vec<Value>),
    ManagedLink,
    Obstacle {
        identity: String,
        external_link: bool,
        legacy_entries: Vec<Value>,
    },
}
#[derive(Clone)]
pub(super) struct PlannedLink {
    pub proposal: DirLinkProposal,
    pub kind: String,
    pub replace: LinkReplaceKind,
    pub parent_obstacle: Option<ParentObstacle>,
}
pub(super) struct Plan {
    pub profile: Value,
    pub preview: Value,
    pub all_entries: Vec<Value>,
    pub items: Vec<Planned>,
    pub links: Vec<PlannedLink>,
    pub removals: Vec<Value>,
    pub manifest: Value,
}
pub(super) fn is_skill_package_dir(resource: &str, relative: &str) -> bool {
    if resource != "skills" {
        return false;
    }
    let mut parts = relative.split('/');
    matches!(
        (parts.next(), parts.next(), parts.next(), parts.next()),
        (
            Some(".claude" | ".agents" | ".kiro"),
            Some("skills"),
            Some(name),
            None
        ) if !name.is_empty() && name != "." && name != ".."
    )
}
enum ExistingDirState {
    ManagedByCurrentOnly(Vec<Value>),
    SharedWithOtherProfile,
    HasUnmanagedContent(Vec<Value>),
}
fn inspect_legacy_managed_dir(
    dir: &Path,
    target_root: &Path,
    manifest: &Value,
    manifest_index: &ManifestIndex,
    profile_id: &str,
) -> Result<ExistingDirState> {
    let mut stack = vec![dir.to_path_buf()];
    let mut managed_removals = Vec::new();
    let mut seen_identities = HashSet::new();
    let mut has_other_owner = false;
    let mut has_unmanaged = false;
    while let Some(current) = stack.pop() {
        for entry in fs::read_dir(&current).map_err(err)? {
            let entry = entry.map_err(err)?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).map_err(err)?;
            if super::link::is_dir_link(&path, &meta) {
                has_unmanaged = true;
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            if !meta.is_file() {
                has_unmanaged = true;
                continue;
            }
            let identity = target_identity(&path);
            let (_, prev) = manifest_index.profile_target(manifest, &path, profile_id)?;
            let owned_by_self = prev["profileId"] == profile_id && prev["resource"] == "skills";
            let other_owner =
                manifest_index.has_other_owner(manifest, &identity, profile_id, &json!("skills"));
            if other_owner {
                has_other_owner = true;
            }
            if owned_by_self {
                if seen_identities.insert(identity) {
                    if let Some(rel) = relative_target(&path, target_root) {
                        let mut item = compact_entry(&prev);
                        item["relativePath"] = json!(rel.to_string_lossy().replace('\\', "/"));
                        item["metadataOnly"] = json!(false);
                        managed_removals.push(item);
                    }
                }
            } else {
                has_unmanaged = true;
            }
        }
    }
    if has_other_owner {
        Ok(ExistingDirState::SharedWithOtherProfile)
    } else if has_unmanaged {
        Ok(ExistingDirState::HasUnmanagedContent(managed_removals))
    } else {
        Ok(ExistingDirState::ManagedByCurrentOnly(managed_removals))
    }
}
pub(super) fn target_identity_starts_with(child_identity: &str, dir_identity: &str) -> bool {
    let sep = if cfg!(windows) { '\\' } else { '/' };
    let prefix = dir_identity.trim_end_matches(sep);
    child_identity.len() > prefix.len()
        && child_identity.starts_with(prefix)
        && child_identity.as_bytes().get(prefix.len()) == Some(&(sep as u8))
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
pub(super) struct ManifestIndex {
    by_identity: HashMap<String, Vec<String>>,
    by_path_identity: HashMap<String, Vec<String>>,
}
impl ManifestIndex {
    pub(super) fn build(manifest: &Value) -> Result<Self> {
        let entries = manifest["entries"].as_object().ok_or("同步清单条目无效")?;
        let mut by_identity: HashMap<String, Vec<String>> = HashMap::with_capacity(entries.len());
        let mut by_path_identity: HashMap<String, Vec<String>> =
            HashMap::with_capacity(entries.len());
        for (key, entry) in entries {
            let key_id = target_identity(Path::new(key));
            let path_id = target_identity(Path::new(text(entry, "targetPath")));
            by_identity
                .entry(key_id.clone())
                .or_default()
                .push(key.clone());
            if path_id != key_id {
                by_identity
                    .entry(path_id.clone())
                    .or_default()
                    .push(key.clone());
            }
            by_path_identity
                .entry(path_id)
                .or_default()
                .push(key.clone());
        }
        Ok(Self {
            by_identity,
            by_path_identity,
        })
    }
    pub(super) fn lookup(&self, manifest: &Value, path: &Path) -> Result<(Vec<String>, Value)> {
        let entries = manifest["entries"].as_object().ok_or("同步清单条目无效")?;
        let identity = target_identity(path);
        let Some(indexed_keys) = self.by_identity.get(&identity) else {
            return Ok((Vec::new(), Value::Null));
        };
        let mut keys = Vec::with_capacity(indexed_keys.len());
        let mut selected = Value::Null;
        for key in indexed_keys {
            let Some(entry) = entries.get(key) else {
                continue;
            };
            keys.push(key.clone());
            let path_matches = target_identity(Path::new(text(entry, "targetPath"))) == identity;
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
    pub(super) fn profile_target(
        &self,
        manifest: &Value,
        path: &Path,
        profile: &str,
    ) -> Result<(Vec<String>, Value)> {
        let (keys, fallback) = self.lookup(manifest, path)?;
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
    pub(super) fn has_other_owner(
        &self,
        manifest: &Value,
        identity: &str,
        profile_id: &str,
        resource: &Value,
    ) -> bool {
        let Some(entries) = manifest["entries"].as_object() else {
            return false;
        };
        self.by_path_identity.get(identity).is_some_and(|keys| {
            keys.iter()
                .filter_map(|key| entries.get(key))
                .any(|entry| entry["profileId"] != profile_id || entry["resource"] != *resource)
        })
    }
    fn index_remove(&mut self, key: &str, entry: &Value) {
        let key_id = target_identity(Path::new(key));
        let path_id = target_identity(Path::new(text(entry, "targetPath")));
        if let Some(list) = self.by_identity.get_mut(&key_id) {
            list.retain(|item| item != key);
        }
        if path_id != key_id {
            if let Some(list) = self.by_identity.get_mut(&path_id) {
                list.retain(|item| item != key);
            }
        }
        if let Some(list) = self.by_path_identity.get_mut(&path_id) {
            list.retain(|item| item != key);
        }
    }
    fn index_insert(&mut self, key: String, entry: &Value) {
        let key_id = target_identity(Path::new(&key));
        let path_id = target_identity(Path::new(text(entry, "targetPath")));
        let list = self.by_identity.entry(key_id.clone()).or_default();
        if !list.iter().any(|item| item == &key) {
            list.push(key.clone());
        }
        if path_id != key_id {
            let list = self.by_identity.entry(path_id.clone()).or_default();
            if !list.iter().any(|item| item == &key) {
                list.push(key.clone());
            }
        }
        let path_list = self.by_path_identity.entry(path_id).or_default();
        if !path_list.iter().any(|item| item == &key) {
            path_list.push(key);
        }
    }
    pub(super) fn retire_target(
        &mut self,
        manifest: &mut Value,
        path: &Path,
        profile: &Value,
        resource: &Value,
    ) -> Result<()> {
        let (keys, _) = self.lookup(manifest, path)?;
        for key in keys {
            let matches = manifest["entries"].get(&key).is_some_and(|entry| {
                &entry["profileId"] == profile && &entry["resource"] == resource
            });
            if matches {
                if let Some(removed) = manifest["entries"].as_object_mut().unwrap().remove(&key) {
                    self.index_remove(&key, &removed);
                }
            }
        }
        Ok(())
    }
    pub(super) fn set_target(
        &mut self,
        manifest: &mut Value,
        path: &Path,
        next: Value,
    ) -> Result<()> {
        let (keys, _) = self.lookup(manifest, path)?;
        let canonical = path.to_string_lossy().into_owned();
        for key in keys {
            let Some(entry) = manifest["entries"].get(&key).cloned() else {
                continue;
            };
            if entry["profileId"] == next["profileId"] {
                if let Some(removed) = manifest["entries"].as_object_mut().unwrap().remove(&key) {
                    self.index_remove(&key, &removed);
                }
            } else if key == canonical {
                if let Some(removed) = manifest["entries"].as_object_mut().unwrap().remove(&key) {
                    self.index_remove(&key, &removed);
                }
                let scoped = scoped_key(path, text(&entry, "profileId"));
                let compacted = compact_entry(&entry);
                manifest["entries"][&scoped] = compacted.clone();
                self.index_insert(scoped, &compacted);
            }
        }
        let compacted = compact_entry(&next);
        manifest["entries"][&canonical] = compacted.clone();
        self.index_insert(canonical, &compacted);
        Ok(())
    }
}
// Legacy Windows ledgers used both case-folded keys and literal Path strings.
// Only the paths and reversible field backups matter. Old history is ignored.
#[cfg(all(test, windows))]
pub(super) fn manifest_target(manifest: &Value, path: &Path) -> Result<(Vec<String>, Value)> {
    ManifestIndex::build(manifest)?.lookup(manifest, path)
}
#[cfg(all(test, windows))]
pub(super) fn retire_manifest_target(
    manifest: &mut Value,
    path: &Path,
    profile: &Value,
    resource: &Value,
) -> Result<()> {
    let mut index = ManifestIndex::build(manifest)?;
    index.retire_target(manifest, path, profile, resource)
}
fn scoped_key(path: &Path, profile: &str) -> String {
    format!("{profile}::{}", path.display())
}
#[cfg(test)]
pub(super) fn set_manifest_target(manifest: &mut Value, path: &Path, next: Value) -> Result<()> {
    let mut index = ManifestIndex::build(manifest)?;
    index.set_target(manifest, path, next)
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
pub(super) fn obstacle_from_metadata(path: &Path, metadata: &fs::Metadata) -> Option<String> {
    if !metadata.is_dir() && !metadata.file_type().is_symlink() {
        return None;
    }
    Some(parent_obstacle_identity(path, metadata))
}
// Inspect only the directory entry. Never read through a link or walk a directory.
pub(super) fn obstacle(path: &Path) -> Result<Option<String>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(err(e)),
    };
    Ok(obstacle_from_metadata(path, &metadata))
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
fn read_source_blob(path: &Path, isolated_root: Option<&Path>) -> Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || is_windows_reparse_point(&meta) {
                let canon = match fs::canonicalize(path) {
                    Ok(canon) => canon,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        return Err(broken_symlink_error(path));
                    }
                    Err(e) => return Err(err(e)),
                };
                if isolated_root.is_some_and(|root| !canonical_starts_with(&canon, root)) {
                    return Err("测试同步路径越出隔离目录".into());
                }
                if !fs::metadata(&canon).is_ok_and(|m| m.is_file()) {
                    return Ok(None);
                }
                return fs::read(&canon).map(Some).map_err(err);
            }
            if !meta.is_file() {
                return Ok(None);
            }
            fs::read(path).map(Some).map_err(err)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(err(e)),
    }
}
fn walk_source(
    root: &Path,
    out: &mut Vec<(PathBuf, u64)>,
    isolated_root: Option<&Path>,
) -> Result<()> {
    let root_canon = fs::canonicalize(root).map_err(err)?;
    if isolated_root.is_some_and(|bound| !canonical_starts_with(&root_canon, bound)) {
        return Err("测试同步路径越出隔离目录".into());
    }
    let mut visited_canon = HashSet::new();
    visited_canon.insert(normalize_canonical_key(&root_canon));
    let mut directories = vec![root.to_path_buf()];
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(directory).map_err(err)? {
            let entry = entry.map_err(err)?;
            if ignored(&entry.file_name().to_string_lossy()) {
                continue;
            }
            let path = entry.path();
            let Ok(metadata) = fs::metadata(&path) else {
                // Skip dangling symlinks inside source trees without aborting the entire sync.
                continue;
            };
            let is_link = entry.file_type().is_ok_and(|k| k.is_symlink())
                || is_windows_reparse_point(&metadata);
            if metadata.is_dir() {
                let Ok(canon) = fs::canonicalize(&path) else {
                    continue;
                };
                if isolated_root.is_some_and(|bound| !canonical_starts_with(&canon, bound)) {
                    continue;
                }
                if visited_canon.insert(normalize_canonical_key(&canon)) {
                    directories.push(path);
                }
            } else if metadata.is_file() {
                if is_link && isolated_root.is_some() {
                    let Ok(canon) = fs::canonicalize(&path) else {
                        continue;
                    };
                    if isolated_root.is_some_and(|bound| !canonical_starts_with(&canon, bound)) {
                        continue;
                    }
                }
                out.push((path, metadata.len()));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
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
    json!({"profileId":id,"ready":false,"message":message,"add":0,"update":0,"remove":0,"adopt":0,"unchanged":0,"skipped":0,"blocked":0,"conflicts":0,"resolvable":0,"warnings":0,"warningDetails":[],"entries":[],"truncated":false,"sourceSummaries":[],"parentObstacles":[]})
}
impl Sync {
    fn collect(&self, profile: &Value, cache: &mut PathCache) -> Result<Vec<Asset>> {
        let mut assets = vec![];
        let isolated_root = if self.isolated {
            Some(self.canonical_app_root(Some(cache))?)
        } else {
            None
        };
        for (index, raw) in strings(&profile["sources"]).iter().enumerate() {
            let anchor = self.resolve_anchor(raw, Some(cache))?;
            let root = anchor.root;
            if !root.is_dir() {
                return Err(format!("来源目录不存在：{raw}"));
            }
            let push_bytes = |assets: &mut Vec<Asset>,
                              index: usize,
                              resource: &str,
                              relative: String,
                              path: PathBuf,
                              flavor: &str,
                              package_key: String|
             -> Result<()> {
                if let Some(bytes) = read_source_blob(&path, isolated_root.as_deref())? {
                    assets.push(Asset {
                        resource: resource.into(),
                        relative,
                        path,
                        flavor: flavor.into(),
                        index,
                        payload: Payload::from_vec(bytes),
                        package_key,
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
                    if fs::metadata(&path).is_ok_and(|m| m.is_file()) {
                        push_bytes(
                            &mut assets,
                            index,
                            "instructions",
                            canonical.into(),
                            path,
                            flavor,
                            String::new(),
                        )?;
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
                    if !seen.insert(directory.clone()) {
                        continue;
                    }
                    if !directory.is_dir() {
                        if let Ok(meta) = fs::symlink_metadata(&directory) {
                            if meta.file_type().is_symlink() || is_windows_reparse_point(&meta) {
                                return Err(broken_symlink_error(&directory));
                            }
                        }
                        continue;
                    }
                    let canon_dir = fs::canonicalize(&directory).map_err(err)?;
                    if isolated_root
                        .as_deref()
                        .is_some_and(|bound| !canonical_starts_with(&canon_dir, bound))
                    {
                        return Err("测试同步路径越出隔离目录".into());
                    }
                    if resource == "skills" {
                        let packages = if directory.join("SKILL.md").is_file() {
                            vec![directory.clone()]
                        } else {
                            fs::read_dir(&directory)
                                .map_err(err)?
                                .filter_map(|e| e.ok())
                                .filter(|e| {
                                    let p = e.path();
                                    fs::metadata(&p).is_ok_and(|m| m.is_dir())
                                        && !ignored(&e.file_name().to_string_lossy())
                                        && p.join("SKILL.md").is_file()
                                })
                                .map(|e| e.path())
                                .collect()
                        };
                        for package in packages {
                            let Ok(canon_pkg) = fs::canonicalize(&package) else {
                                continue;
                            };
                            if isolated_root
                                .as_deref()
                                .is_some_and(|bound| !canonical_starts_with(&canon_pkg, bound))
                            {
                                continue;
                            }
                            let package_key = normalize_canonical_key(&canon_pkg);
                            let name = package.file_name().unwrap_or_default().to_string_lossy();
                            let mut files = vec![];
                            walk_source(&package, &mut files, isolated_root.as_deref())?;
                            for (path, len) in files {
                                let tail = path
                                    .strip_prefix(&package)
                                    .map_err(err)?
                                    .to_string_lossy()
                                    .replace('\\', "/");
                                let relative = format!("{name}/{tail}");
                                if tail == "SKILL.md" || tail == "agents/openai.yaml" {
                                    push_bytes(
                                        &mut assets,
                                        index,
                                        resource,
                                        relative,
                                        path,
                                        flavor,
                                        package_key.clone(),
                                    )?;
                                } else {
                                    assets.push(Asset {
                                        resource: resource.into(),
                                        relative,
                                        path: path.clone(),
                                        flavor: flavor.into(),
                                        index,
                                        payload: Payload::SourceFile { path, len },
                                        package_key: package_key.clone(),
                                    });
                                }
                            }
                        }
                    } else {
                        let mut files = vec![];
                        walk_source(&directory, &mut files, isolated_root.as_deref())?;
                        for (path, _) in files {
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
                                let content = read_source_blob(&path, isolated_root.as_deref())?
                                    .unwrap_or_default();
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
                                assets.push(Asset {
                                    resource: resource.into(),
                                    relative,
                                    path,
                                    flavor: actual.into(),
                                    index,
                                    payload: Payload::from_vec(content),
                                    package_key: String::new(),
                                });
                                continue;
                            }
                            push_bytes(
                                &mut assets,
                                index,
                                resource,
                                relative,
                                path,
                                actual,
                                String::new(),
                            )?;
                        }
                    }
                }
            }
        }
        Ok(assets)
    }
    #[allow(clippy::too_many_arguments)]
    fn proposal(
        &self,
        target_anchor: &TargetAnchor,
        cache: &mut PathCache,
        asset: &Asset,
        relative: String,
        payload: Payload,
        warnings: Vec<String>,
        target: ProposalTarget<'_>,
    ) -> Result<Proposal> {
        let ProposalTarget { client, merge } = target;
        if relative.split('/').any(|s| s == ".." || s.is_empty())
            || Path::new(&relative).is_absolute()
        {
            return Err("生成路径不安全".into());
        }
        let rel_path = Path::new(&relative);
        let rel_parent = rel_path.parent().unwrap_or_else(|| Path::new(""));
        let parent_obstacle =
            self.inspect_target_parent(target_anchor, rel_parent, Some(cache), true)?;
        let path = target_anchor.root.join(rel_path);
        if path.file_name().is_none() {
            return Err("目标文件名无效".into());
        }
        Ok(Proposal {
            policy_merge: merge && relative.ends_with("/agents/openai.yaml"),
            resource: asset.resource.clone(),
            relative,
            source: asset.path.clone(),
            path,
            payload,
            index: asset.index,
            priority: if asset.flavor == client { 0 } else { 1 },
            warnings,
            parent_obstacle,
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
    fn model_effort_catalog(
        &self,
        codex_mapping: &adapters::ModelMappingTable,
        claude_mapping: &[adapters::ModelRule],
        parsed_agents: &HashMap<usize, adapters::Agent>,
    ) -> adapters::ModelEffortCatalog {
        fn canonical_levels(raw: impl Iterator<Item = String>) -> Vec<String> {
            let mut out = Vec::new();
            for item in raw {
                let lower = item.trim().to_ascii_lowercase();
                if adapters::CANONICAL_EFFORT_LADDER.contains(&lower.as_str())
                    && !out.contains(&lower)
                {
                    out.push(lower);
                }
            }
            out.sort_by_key(|level| {
                adapters::CANONICAL_EFFORT_LADDER
                    .iter()
                    .position(|known| *known == level.as_str())
                    .unwrap_or(usize::MAX)
            });
            out
        }

        let official_rows = catalog::official_protocol_registry();
        let mut known_codex_ids: HashSet<String> = official_rows
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| {
                row["vendor"] == "OpenAI" && row["codexRecommendedProtocol"] == "responses"
            })
            .filter_map(|row| row["modelId"].as_str())
            .map(str::to_owned)
            .collect();

        let mut supported_efforts: HashMap<String, Vec<String>> = HashMap::new();
        let mut live_empty: HashSet<String> = HashSet::new();

        // 1. Live Codex catalogs already merged by catalog.rs (highest priority).
        let home = Pilot::codex_home_for(&self.root, self.isolated);
        for name in ["models_cache.json", crate::edition::config::CATALOG_FILE] {
            let Some(cache) = read(&home.join(name))
                .ok()
                .flatten()
                .and_then(|source| serde_json::from_str::<Value>(&source).ok())
            else {
                continue;
            };
            for row in cache["models"].as_array().into_iter().flatten() {
                let Some(slug) = row["slug"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                if row["visibility"] == "list" && row["supported_in_api"] != false {
                    known_codex_ids.insert(slug.to_owned());
                }
                if let Some(levels_arr) = row
                    .get("supported_reasoning_levels")
                    .and_then(Value::as_array)
                {
                    let key = slug.to_ascii_lowercase();
                    let parsed = canonical_levels(
                        levels_arr
                            .iter()
                            .filter_map(|item| item["effort"].as_str().map(str::to_owned)),
                    );
                    if !parsed.is_empty() {
                        live_empty.remove(&key);
                        supported_efforts.insert(key, parsed);
                    } else if !supported_efforts.contains_key(&key) {
                        live_empty.insert(key);
                    }
                }
            }
        }

        known_codex_ids.retain(|id| {
            !id.is_empty()
                && id != "codex-auto-review"
                && !catalog::metadata::non_conversational(&json!({"id":id}))
        });

        // 2. Collect every target/source model ID referenced by this sync plan so we can
        // enrich missing live entries from Gemini whitelist, models.dev and official registry.
        let mut candidates: HashSet<String> = known_codex_ids.clone();
        for rule in codex_mapping.rules.iter().chain(claude_mapping.iter()) {
            let target = rule.target.trim();
            if !target.is_empty() && !target.eq_ignore_ascii_case("inherit") {
                candidates.insert(target.to_owned());
            }
        }
        for agent in parsed_agents.values() {
            if let Some(model) = agent.fields["model"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("inherit"))
            {
                candidates.insert(model.to_owned());
            }
        }

        let remote = model_metadata::cached_capabilities_arc(&self.root).ok();
        let ref_index = remote.as_deref().map(model_metadata::ReferenceIndex::new);

        for candidate in candidates {
            let key = candidate.to_ascii_lowercase();
            if supported_efforts.contains_key(&key) {
                continue;
            }
            // Reuse gemini_outbound::thinking_levels (same single source as catalog.rs).
            let bare_gemini = key.strip_prefix("models/").unwrap_or(&key);
            if bare_gemini.starts_with("gemini-") {
                let gemini_levels = gemini_outbound::thinking_levels(bare_gemini);
                if !gemini_levels.is_empty() {
                    supported_efforts
                        .insert(key, gemini_levels.iter().map(|s| (*s).to_owned()).collect());
                    continue;
                }
                if bare_gemini.contains("image")
                    || bare_gemini.contains("embedding")
                    || live_empty.contains(&key)
                {
                    supported_efforts.insert(key, Vec::new());
                    continue;
                }
            }
            // Reuse models.dev owner-first ReferenceIndex.
            if let Some(index) = &ref_index {
                let cap = index.capability(&candidate);
                if cap["reasoning"] == false {
                    supported_efforts.insert(key, Vec::new());
                    continue;
                }
                if let Some(levels_arr) = cap["levels"].as_array() {
                    let parsed = canonical_levels(
                        levels_arr
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned),
                    );
                    if !parsed.is_empty() {
                        supported_efforts.insert(key, parsed);
                        continue;
                    }
                }
            }
            // Reuse bundled official_protocol_registry().
            let official_key = catalog::official_model_key(&candidate);
            if let Some(row) = official_rows.as_array().and_then(|rows| {
                rows.iter().find(|row| {
                    row["modelId"]
                        .as_str()
                        .is_some_and(|id| catalog::official_model_key(id) == official_key)
                })
            }) {
                let cap = &row["capability"];
                if cap["reasoning"] == false {
                    supported_efforts.insert(key, Vec::new());
                    continue;
                }
                if let Some(levels_arr) = cap["levels"].as_array() {
                    let parsed = canonical_levels(
                        levels_arr
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned),
                    );
                    if !parsed.is_empty() {
                        supported_efforts.insert(key, parsed);
                        continue;
                    }
                }
            }
            if live_empty.contains(&key) {
                supported_efforts.insert(key, Vec::new());
            }
        }

        adapters::ModelEffortCatalog {
            known_codex_ids,
            supported_efforts,
        }
    }
    pub(super) fn build_plan(&self, input: &Value) -> Result<Plan> {
        self.build_plan_cancellable(input, None)
    }
    fn build_plan_cancellable(
        &self,
        input: &Value,
        cancel: Option<(&AtomicU64, u64)>,
    ) -> Result<Plan> {
        check_cancelled(cancel)?;
        let config = if input["profiles"].is_array() {
            normalize(input)
        } else {
            self.read_config()?
        };
        let mut path_cache = PathCache::default();
        let claude_mapping = self.effective_claude_model_mapping(&config);
        let mapping = self.effective_model_mapping(&config);
        let kiro_mapping = self.effective_kiro_model_mapping(&config);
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
        self.validate_profile_cached(&profile, &mut path_cache)?;
        let mut manifest = self.manifest_raw()?;
        self.recover(&mut manifest, false)?;
        check_cancelled(cancel)?;
        let id = text(&profile, "id");
        let claude_enabled = profile["targets"]["claude"] == true;
        let codex_enabled = profile["targets"]["codex"] == true;
        let antigravity_enabled = profile["targets"]["antigravity"] == true;
        let kiro_enabled = profile["targets"]["kiro"] == true;
        let agents_dir_enabled = codex_enabled || antigravity_enabled;
        let shared_instructions_enabled = agents_dir_enabled || kiro_enabled;
        let enabled = claude_enabled || shared_instructions_enabled;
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
                links: vec![],
                removals: vec![],
                manifest,
            });
        }
        let target_anchor = self.resolve_anchor(text(&profile, "target"), Some(&mut path_cache))?;
        let target_root = target_anchor.root.clone();
        let assets = if enabled {
            self.collect(&profile, &mut path_cache)?
        } else {
            vec![]
        };
        check_cancelled(cancel)?;
        let mut proposals = vec![];
        let mut blocked = vec![];
        let mut parsed_agents = HashMap::new();
        for (i, a) in assets.iter().enumerate().filter(|(_, a)| {
            a.resource == "agents" && a.flavor != "codex" && a.flavor != "antigravity"
        }) {
            match adapters::parse_claude_agent(a.bytes(), &a.relative) {
                Ok(agent) => {
                    parsed_agents.insert(i, agent);
                }
                Err(e) => {
                    blocked.push(json!({"kind":"blocked","resource":"agents","relativePath":a.relative,"sourcePath":a.path,"detail":e,"reasonCode":"invalid-source","resolvable":false}));
                }
            }
        }
        let has_codex_agents = assets
            .iter()
            .any(|a| a.resource == "agents" && a.flavor == "codex");
        let model_catalog = if (codex_enabled && !parsed_agents.is_empty())
            || (claude_enabled && has_codex_agents)
        {
            self.model_effort_catalog(&mapping, &claude_mapping, &parsed_agents)
        } else {
            adapters::ModelEffortCatalog::default()
        };
        let mut parsed_codex = HashMap::new();
        for (i, asset) in assets
            .iter()
            .enumerate()
            .filter(|(_, a)| a.resource == "agents" && a.flavor == "codex")
        {
            match adapters::codex_agent_with_claude_rules(
                asset.bytes(),
                &asset.relative,
                &claude_mapping,
                &model_catalog,
            ) {
                Ok(converted) => {
                    parsed_codex.insert(i, converted);
                }
                Err(error) => {
                    blocked.push(json!({"kind":"blocked","resource":"agents","relativePath":asset.relative,"sourcePath":asset.path,"detail":error,"reasonCode":"invalid-source","resolvable":false}));
                }
            }
        }
        let mut parsed_antigravity = HashMap::new();
        for (i, asset) in assets
            .iter()
            .enumerate()
            .filter(|(_, a)| a.resource == "agents" && a.flavor == "antigravity")
        {
            match adapters::parse_antigravity_agent(asset.bytes(), &asset.relative) {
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
        let mut ambiguous_kiro_agents = HashSet::new();
        if kiro_enabled {
            for (i, asset) in assets
                .iter()
                .enumerate()
                .filter(|(_, a)| a.resource == "agents")
            {
                if !parsed_agents.contains_key(&i)
                    && !parsed_codex.contains_key(&i)
                    && !parsed_antigravity.contains_key(&i)
                {
                    // Even if parsing failed, a same-name fallback must not replace
                    // the last good output for this source.
                    let stem = Path::new(&asset.relative)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default();
                    let name = stem.strip_suffix(".agent").unwrap_or(stem);
                    ambiguous_kiro_agents.insert((asset.index, adapters::safe_name(name, true)));
                }
            }
        }
        for (flavor, groups, pattern) in [
            ("Claude", &claude_names, ".codex/agents/{file}.toml"),
            ("Codex", &codex_names, ".codex/agents/{file}.toml"),
            (
                "Antigravity",
                &antigravity_names,
                ".agents/agents/{file}.md",
            ),
        ] {
            for ((source_index, name), indices) in
                groups.iter().filter(|(_, indices)| indices.len() > 1)
            {
                let file = if adapters::reserved(name) {
                    format!("_{name}")
                } else {
                    name.clone()
                };
                let relative = if kiro_enabled && !claude_enabled && !agents_dir_enabled {
                    format!(".kiro/agents/{}.md", adapters::safe_name(name, true))
                } else {
                    pattern.replace("{file}", &file)
                };
                blocked.push(json!({"kind":"blocked","resource":"agents","relativePath":relative,"targetPath":target_root.join(&relative),"sourcePath":assets[indices[0]].path,"detail":format!("同一来源中多个 {flavor} Agent 使用 name={name}，请修正重复定义；源和现有目标均已保留"),"reasonCode":"ambiguous-output","resolvable":false}));
                if kiro_enabled {
                    ambiguous_kiro_agents.insert((*source_index, adapters::safe_name(name, true)));
                }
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
                shared_instructions_enabled
            };
            if target_enabled {
                let mut warnings = vec![];
                if client == "codex"
                    && antigravity_enabled
                    && asset.bytes().len() > adapters::ANTIGRAVITY_RULE_BYTE_LIMIT
                {
                    warnings.push(format!(
                        "AGENTS.md 体积为 {} 字节，超过 Antigravity 单文件 24,000 字节上限，超出部分会被按行截断",
                        asset.bytes().len()
                    ));
                }
                proposals.push(
                    self.proposal(
                        &target_anchor,
                        &mut path_cache,
                        asset,
                        if client == "claude" {
                            "CLAUDE.md"
                        } else {
                            "AGENTS.md"
                        }
                        .into(),
                        asset.payload.clone(),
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
        let mode_tag = |mode: adapters::SkillMode| match mode {
            adapters::SkillMode::Codex => 0u8,
            adapters::SkillMode::Portable => 1u8,
        };
        let client_rank = |client: &str, f: &str| {
            if f == client {
                0usize
            } else if f == "portable" {
                1usize
            } else {
                2usize
            }
        };

        let is_root_skill_md = |asset: &Asset| {
            asset
                .relative
                .split_once('/')
                .is_some_and(|(_, tail)| tail == "SKILL.md")
        };
        // Pre-classify each Skill package's SKILL.md once in parallel:
        // universal skills stay byte-identical and eligible for single-source directory linking;
        // only packages using Claude-specific fields/syntax or non-canonical names run conversion.
        let mut check_jobs: Vec<(usize, String)> = Vec::new();
        let mut check_seen = HashSet::<usize>::new();
        for ((_, _, name), indices) in &skill_packages {
            if let Some(&markdown) = indices.iter().find(|i| is_root_skill_md(&assets[**i])) {
                if check_seen.insert(markdown) {
                    check_jobs.push((markdown, name.clone()));
                }
            }
        }
        check_cancelled(cancel)?;
        let skill_conversion_needed: HashMap<usize, Result<bool>> = if check_jobs.len() <= 4 {
            check_jobs
                .into_iter()
                .map(|(markdown, name)| {
                    let res = adapters::skill_needs_conversion(
                        assets[markdown].bytes(),
                        &name,
                        &known_skills,
                    );
                    (markdown, res)
                })
                .collect()
        } else {
            let workers = worker_count(check_jobs.len());
            let chunk_size = check_jobs.len().div_ceil(workers);
            let assets_ref = &assets;
            let known_ref = &known_skills;
            let groups: Vec<_> = std::thread::scope(|scope| {
                let handles: Vec<_> = check_jobs
                    .chunks(chunk_size)
                    .map(|chunk| {
                        scope.spawn(move || {
                            let mut local = Vec::with_capacity(chunk.len());
                            for (markdown, name) in chunk {
                                if check_cancelled(cancel).is_err() {
                                    break;
                                }
                                let res = adapters::skill_needs_conversion(
                                    assets_ref[*markdown].bytes(),
                                    name,
                                    known_ref,
                                );
                                local.push((*markdown, res));
                            }
                            local
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("skill classification worker"))
                    .collect()
            });
            check_cancelled(cancel)?;
            groups.into_iter().flatten().collect()
        };

        // Pre-compute conversions only for Skill packages that actually need conversion.
        let mut conversion_jobs: Vec<(usize, String, adapters::SkillMode)> = vec![];
        let mut conversion_seen = HashSet::<(usize, u8)>::new();
        for ((source_index, flavor, name), indices) in &skill_packages {
            let Some(&markdown) = indices.iter().find(|i| is_root_skill_md(&assets[**i])) else {
                continue;
            };
            if !matches!(skill_conversion_needed.get(&markdown), Some(Ok(true))) {
                continue;
            }
            let canonical = adapters::safe_name(name, true);
            for (client, client_enabled) in [("codex", agents_dir_enabled), ("kiro", kiro_enabled)]
            {
                if !client_enabled {
                    continue;
                }
                let candidates = &package_flavors[&(*source_index, canonical.clone())];
                let best = candidates
                    .iter()
                    .map(|f| client_rank(client, f))
                    .min()
                    .unwrap_or(2);
                if client_rank(client, flavor) != best
                    || candidates
                        .iter()
                        .filter(|f| client_rank(client, f) == best)
                        .count()
                        > 1
                {
                    continue;
                }
                let mode = if client == "kiro" {
                    adapters::SkillMode::Portable
                } else {
                    shared_skill_mode
                };
                if conversion_seen.insert((markdown, mode_tag(mode))) {
                    conversion_jobs.push((markdown, name.clone(), mode));
                }
            }
        }
        check_cancelled(cancel)?;
        type SkillConversion = Result<(Arc<[u8]>, Vec<String>, bool)>;
        let converted_skills: HashMap<(usize, u8), SkillConversion> = if conversion_jobs.len() <= 2
        {
            conversion_jobs
                .into_iter()
                .map(|(markdown, name, mode)| {
                    let res = adapters::skill_with_mode(
                        assets[markdown].bytes(),
                        &name,
                        &known_skills,
                        mode,
                    )
                    .map(|c| (Arc::from(c.content), c.warnings, c.disabled));
                    ((markdown, mode_tag(mode)), res)
                })
                .collect()
        } else {
            let workers = worker_count(conversion_jobs.len());
            let chunk_size = conversion_jobs.len().div_ceil(workers);
            let assets_ref = &assets;
            let known_ref = &known_skills;
            let groups: Vec<_> = std::thread::scope(|scope| {
                let handles: Vec<_> = conversion_jobs
                    .chunks(chunk_size)
                    .map(|chunk| {
                        scope.spawn(move || {
                            let mut local = Vec::with_capacity(chunk.len());
                            for (markdown, name, mode) in chunk {
                                if check_cancelled(cancel).is_err() {
                                    break;
                                }
                                let res = adapters::skill_with_mode(
                                    assets_ref[*markdown].bytes(),
                                    name,
                                    known_ref,
                                    *mode,
                                )
                                .map(|c| (Arc::from(c.content), c.warnings, c.disabled));
                                local.push(((*markdown, mode_tag(*mode)), res));
                            }
                            local
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("skill conversion worker"))
                    .collect()
            });
            check_cancelled(cancel)?;
            groups.into_iter().flatten().collect()
        };

        struct SkillCandidate {
            source_index: usize,
            flavor: String,
            rank: usize,
            markdown: usize,
            package_key: String,
            indices: Vec<usize>,
            needs_conversion: bool,
        }
        let mut skill_candidates =
            BTreeMap::<String, HashMap<&'static str, Vec<SkillCandidate>>>::new();
        let mut ambiguous_packages = HashSet::new();
        for ((source_index, flavor, name), indices) in skill_packages {
            check_cancelled(cancel)?;
            let Some(&markdown) = indices.iter().find(|i| is_root_skill_md(&assets[**i])) else {
                continue;
            };
            let source = &assets[markdown];
            let canonical = adapters::safe_name(&name, true);
            for (client, client_enabled, directory) in [
                ("claude", claude_enabled, ".claude"),
                ("codex", agents_dir_enabled, ".agents"),
                ("kiro", kiro_enabled, ".kiro"),
            ] {
                if !client_enabled {
                    continue;
                }
                let candidates = &package_flavors[&(source_index, canonical.clone())];
                let best = candidates
                    .iter()
                    .map(|f| client_rank(client, f))
                    .min()
                    .unwrap_or(2);
                let rank = client_rank(client, &flavor);
                if rank != best {
                    continue;
                }
                if candidates
                    .iter()
                    .filter(|f| client_rank(client, f) == best)
                    .count()
                    > 1
                {
                    if ambiguous_packages.insert((source_index, client, canonical.clone())) {
                        blocked.push(json!({"kind":"blocked","resource":"skills","relativePath":canonical,"sourcePath":source.path,"detail":"同一来源中存在同优先级的同名 Skill，无法确定版本，请调整源目录","reasonCode":"ambiguous-output","resolvable":false}));
                    }
                    continue;
                }
                let needs_conversion = match skill_conversion_needed.get(&markdown) {
                    Some(Ok(flag)) => *flag,
                    Some(Err(error)) if client != "claude" => {
                        let relative = format!("{directory}/skills/{canonical}/SKILL.md");
                        blocked.push(json!({"kind":"blocked","resource":"skills","relativePath":relative,"sourcePath":source.path,"detail":error,"reasonCode":"invalid-source","resolvable":false}));
                        continue;
                    }
                    // Claude-only raw skills without valid YAML still copy verbatim.
                    Some(Err(_)) | None => true,
                };
                skill_candidates
                    .entry(canonical.clone())
                    .or_default()
                    .entry(client)
                    .or_default()
                    .push(SkillCandidate {
                        source_index,
                        flavor: flavor.clone(),
                        rank,
                        markdown,
                        package_key: source.package_key.clone(),
                        indices: indices.clone(),
                        needs_conversion,
                    });
            }
        }

        let client_directory = |client: &str| match client {
            "claude" => ".claude",
            "codex" => ".agents",
            _ => ".kiro",
        };
        let packages_differ = |a: &SkillCandidate, b: &SkillCandidate| -> Result<bool> {
            let collect_map = |c: &SkillCandidate| -> BTreeMap<&str, &Payload> {
                c.indices
                    .iter()
                    .map(|i| {
                        let asset = &assets[*i];
                        let tail = asset.relative.split_once('/').map(|(_, p)| p).unwrap_or("");
                        (tail, &asset.payload)
                    })
                    .collect()
            };
            let map_a = collect_map(a);
            let map_b = collect_map(b);
            if map_a.len() != map_b.len() {
                return Ok(true);
            }
            for (tail, pa) in map_a {
                let Some(pb) = map_b.get(tail) else {
                    return Ok(true);
                };
                if !pa.equals_payload(pb)? {
                    return Ok(true);
                }
            }
            Ok(false)
        };

        let links_supported = super::link::supports_dir_links(&target_anchor.canonical);
        let mut dir_link_proposals: Vec<DirLinkProposal> = Vec::new();

        for (canonical, mut by_client) in skill_candidates {
            check_cancelled(cancel)?;
            // Pick the winning candidate per client (earliest source_index, then best flavor rank).
            let mut winners: HashMap<&'static str, (SkillCandidate, Vec<String>)> = HashMap::new();
            for (client, mut list) in by_client.drain() {
                list.sort_by_key(|c| (c.source_index, c.rank));
                let winner = list.remove(0);
                let mut multi_warnings = Vec::new();
                for other in &list {
                    if other.source_index != winner.source_index && packages_differ(&winner, other)?
                    {
                        multi_warnings
                            .push("多个来源生成不同内容，已按来源顺序采用第一条来源".into());
                        break;
                    }
                }
                winners.insert(client, (winner, multi_warnings));
            }

            // Group universal (no-conversion) clients that point to the exact same source package.
            let mut universal_groups: HashMap<(usize, String), Vec<&'static str>> = HashMap::new();
            for (&client, (winner, _)) in &winners {
                if !winner.needs_conversion {
                    universal_groups
                        .entry((winner.source_index, winner.package_key.clone()))
                        .or_default()
                        .push(client);
                }
            }

            // Map each linked client -> canonical directory that owns the single physical copy.
            let mut linked_to: HashMap<&'static str, &'static str> = HashMap::new();
            if links_supported {
                for clients in universal_groups.values() {
                    if clients.len() < 2 {
                        continue;
                    }
                    let canonical_client = if clients.contains(&"codex") {
                        "codex"
                    } else if clients.contains(&"claude") {
                        "claude"
                    } else {
                        clients[0]
                    };
                    let canonical_dir = client_directory(canonical_client);
                    for &client in clients {
                        if client != canonical_client {
                            linked_to.insert(client, canonical_dir);
                        }
                    }
                }
            }

            for client in ["codex", "claude", "kiro"] {
                let Some((winner, multi_warnings)) = winners.get(client) else {
                    continue;
                };
                let directory = client_directory(client);
                let skill_target_root = format!("{directory}/skills/{canonical}");
                let source = &assets[winner.markdown];

                if let Some(&canonical_dir) = linked_to.get(client) {
                    let parent_rel = format!("{directory}/skills");
                    let parent_obstacle = self.inspect_target_parent(
                        &target_anchor,
                        Path::new(&parent_rel),
                        Some(&mut path_cache),
                        true,
                    )?;
                    let mut fallback_files = Vec::with_capacity(winner.indices.len());
                    for i in &winner.indices {
                        let a = &assets[*i];
                        let tail = a.relative.split_once('/').map(|(_, p)| p).unwrap_or("");
                        let rel = format!("{skill_target_root}/{tail}");
                        if rel.split('/').any(|s| s == ".." || s.is_empty())
                            || Path::new(&rel).is_absolute()
                        {
                            return Err("生成路径不安全".into());
                        }
                        let path = target_anchor.root.join(&rel);
                        fallback_files.push(Proposal {
                            policy_merge: false,
                            resource: a.resource.clone(),
                            relative: rel,
                            source: a.path.clone(),
                            path,
                            payload: a.payload.clone(),
                            index: a.index,
                            priority: if a.flavor == client { 0 } else { 1 },
                            warnings: if tail == "SKILL.md" {
                                multi_warnings.clone()
                            } else {
                                vec![]
                            },
                            parent_obstacle: parent_obstacle.clone(),
                        });
                    }
                    let link_target_relative = format!("{canonical_dir}/skills/{canonical}");
                    let link_target = target_root.join(&link_target_relative);
                    let canonical_dir_prefix = target_identity(&link_target);
                    dir_link_proposals.push(DirLinkProposal {
                        resource: "skills".into(),
                        relative: skill_target_root.clone(),
                        source: source.path.clone(),
                        path: target_root.join(&skill_target_root),
                        link_target,
                        link_target_relative,
                        canonical_dir_prefix,
                        warnings: multi_warnings.clone(),
                        parent_obstacle,
                        fallback_files,
                    });
                    continue;
                }

                if !winner.needs_conversion {
                    for i in &winner.indices {
                        let a = &assets[*i];
                        let tail = a.relative.split_once('/').map(|(_, p)| p).unwrap_or("");
                        let file_warnings = if tail == "SKILL.md" {
                            multi_warnings.clone()
                        } else {
                            vec![]
                        };
                        proposals.push(self.proposal(
                            &target_anchor,
                            &mut path_cache,
                            a,
                            format!("{skill_target_root}/{tail}"),
                            a.payload.clone(),
                            file_warnings,
                            ProposalTarget {
                                client,
                                merge: false,
                            },
                        )?);
                    }
                    continue;
                }

                // Claude-specific Skill package: retain existing per-client conversion & policy merge.
                let converted = match client {
                    "claude" => None,
                    _ => {
                        let mode = if client == "kiro" {
                            adapters::SkillMode::Portable
                        } else {
                            shared_skill_mode
                        };
                        match converted_skills.get(&(winner.markdown, mode_tag(mode))) {
                            Some(Ok(result)) => Some(result),
                            Some(Err(error)) => {
                                let relative = format!("{skill_target_root}/SKILL.md");
                                blocked.push(json!({"kind":"blocked","resource":"skills","relativePath":relative,"sourcePath":source.path,"detail":error,"reasonCode":"invalid-source","resolvable":false}));
                                continue;
                            }
                            None => continue,
                        }
                    }
                };
                let disabled = client == "codex"
                    && codex_enabled
                    && winner.flavor != "codex"
                    && converted.is_some_and(|(_, _, disabled)| *disabled);
                let policy_asset = winner.indices.iter().map(|i| &assets[*i]).find(|a| {
                    a.relative
                        .split_once('/')
                        .is_some_and(|(_, tail)| tail == "agents/openai.yaml")
                });
                let mut target_policy = None;
                if disabled {
                    let relative = format!("{skill_target_root}/agents/openai.yaml");
                    let path = target_root.join(&relative);
                    let policy_parent_blocked = self
                        .inspect_target_parent(
                            &target_anchor,
                            Path::new(&relative)
                                .parent()
                                .unwrap_or_else(|| Path::new("")),
                            Some(&mut path_cache),
                            true,
                        )?
                        .is_some();
                    let policy = if let Some(asset) = policy_asset {
                        adapters::skill_policy(Some(asset.bytes()), true)
                            .map(|bytes| (bytes, false))
                    } else {
                        let current = if policy_parent_blocked || obstacle(&path)?.is_some() {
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
                for i in &winner.indices {
                    let a = &assets[*i];
                    let tail = a.relative.split_once('/').map(|(_, p)| p).unwrap_or("");
                    if (client == "claude"
                        && winner.flavor == "codex"
                        && tail == "agents/openai.yaml")
                        || (client == "codex" && !codex_enabled && tail == "agents/openai.yaml")
                        || (client == "kiro" && tail == "agents/openai.yaml")
                    {
                        continue;
                    }
                    let (payload, mut warnings, merge) = if (client == "kiro"
                        || (client == "codex" && winner.flavor != "codex"))
                        && tail == "SKILL.md"
                    {
                        let (content, warnings, _) = converted.unwrap();
                        (Payload::Bytes(Arc::clone(content)), warnings.clone(), false)
                    } else if disabled && tail == "agents/openai.yaml" {
                        policy_seen = true;
                        match adapters::skill_policy(Some(a.bytes()), true) {
                            Ok(Some(bytes)) => (Payload::from_vec(bytes), vec![], false),
                            Err(e) => {
                                blocked.push(json!({"kind":"blocked","resource":"skills","relativePath":a.relative,"sourcePath":a.path,"detail":e,"reasonCode":"invalid-source","resolvable":false}));
                                continue;
                            }
                            _ => continue,
                        }
                    } else {
                        (a.payload.clone(), vec![], false)
                    };
                    if tail == "SKILL.md" {
                        warnings.extend(multi_warnings.iter().cloned());
                    }
                    proposals.push(self.proposal(
                        &target_anchor,
                        &mut path_cache,
                        a,
                        format!("{skill_target_root}/{tail}"),
                        payload,
                        warnings,
                        ProposalTarget { client, merge },
                    )?);
                }
                if disabled && !policy_seen {
                    if let Some((relative, bytes, merge)) = target_policy {
                        let mut proposal = self.proposal(
                            &target_anchor,
                            &mut path_cache,
                            source,
                            relative,
                            Payload::from_vec(bytes),
                            vec![],
                            ProposalTarget { client, merge },
                        )?;
                        proposal.policy_merge = true;
                        proposals.push(proposal);
                    }
                }
            }
        }
        check_cancelled(cancel)?;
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
            if kiro_enabled {
                let conversion = if let Some(agent) = parsed_agents.get(&i) {
                    Some((
                        0,
                        adapters::claude_agent_to_kiro_with_rules(agent, &kiro_mapping),
                    ))
                } else if let Some((agent, _)) = parsed_codex.get(&i) {
                    Some((
                        1,
                        adapters::codex_agent_to_kiro_with_rules(agent, &kiro_mapping),
                    ))
                } else {
                    parsed_antigravity.get(&i).map(|agent| {
                        (
                            2,
                            adapters::antigravity_agent_to_kiro_with_rules(agent, &kiro_mapping),
                        )
                    })
                };
                if let Some((priority, converted)) = conversion {
                    match converted {
                        Ok(agent) => {
                            if !ambiguous_kiro_agents.contains(&(asset.index, agent.name.clone())) {
                                let mut proposal = self.proposal(
                                    &target_anchor,
                                    &mut path_cache,
                                    asset,
                                    format!(".kiro/agents/{}.md", agent.name),
                                    Payload::from_vec(agent.content),
                                    agent.warnings,
                                    ProposalTarget {
                                        client: "kiro",
                                        merge: false,
                                    },
                                )?;
                                proposal.priority = priority;
                                proposals.push(proposal);
                            }
                        }
                        Err(error) => {
                            blocked.push(json!({"kind":"blocked","resource":"agents","relativePath":asset.relative,"sourcePath":asset.path,"detail":error,"reasonCode":"invalid-source","resolvable":false}));
                        }
                    }
                }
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
                            &target_anchor,
                            &mut path_cache,
                            asset,
                            format!(".agents/agents/{relative}"),
                            Payload::from_vec(native.content.clone()),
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
                            &target_anchor,
                            &mut path_cache,
                            asset,
                            format!(
                                "{}/agents/{file}",
                                if client == "claude" {
                                    ".claude"
                                } else {
                                    ".codex"
                                }
                            ),
                            Payload::from_vec(c.content.clone()),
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
                            adapters::codex_agent_to_antigravity(asset.bytes(), &asset.relative)?;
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
                            &target_anchor,
                            &mut path_cache,
                            asset,
                            format!(".agents/agents/{file}.md"),
                            Payload::from_vec(converted.content),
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
                        &target_anchor,
                        &mut path_cache,
                        asset,
                        format!(".claude/agents/{relative}"),
                        Payload::from_vec(adapters::apply_claude_model_mapping(
                            agent,
                            &claude_mapping,
                        )?),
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
                        &model_catalog,
                    )?;
                    let file = if adapters::reserved(&agent.name) {
                        format!("_{}", agent.name)
                    } else {
                        agent.name.clone()
                    };
                    proposals.push(self.proposal(
                        &target_anchor,
                        &mut path_cache,
                        asset,
                        format!(".codex/agents/{file}.toml"),
                        Payload::from_vec(c.content),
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
                        &target_anchor,
                        &mut path_cache,
                        asset,
                        format!(".agents/agents/{file}.md"),
                        Payload::from_vec(converted.content),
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
                let path = target_root.join(relative);
                let parent_obstacle = self.inspect_target_parent(
                    &target_anchor,
                    Path::new(".codex"),
                    Some(&mut path_cache),
                    true,
                )?;
                let current = if parent_obstacle.is_some() || obstacle(&path)?.is_some() {
                    Ok(None)
                } else {
                    blob(&path)
                };
                match current.and_then(|bytes| super::project::merge(bytes.as_deref(), required)) {
                    Ok(bytes) => proposals.push(Proposal {
                        policy_merge: false,
                        resource: "agents".into(), relative: relative.into(), source: path.clone(),
                        path, payload: Payload::from_vec(bytes), index: 0, priority: 0,
                        warnings: vec![format!("按 Agent 委派提示安全合并项目 agents.max_depth（至少 {required}），保留更高的已有值")],
                        parent_obstacle,
                    }),
                    Err(e) => blocked.push(json!({"kind":"blocked","resource":"agents","relativePath":relative,"targetPath":path,"detail":e,"reasonCode":"invalid-source","resolvable":false})),
                }
            }
        }
        check_cancelled(cancel)?;
        let manifest_index = ManifestIndex::build(&manifest)?;
        let mut links: Vec<PlannedLink> = Vec::new();
        let mut link_previews: Vec<Value> = Vec::new();
        let mut link_warnings: Vec<Value> = Vec::new();
        let mut link_destinations: HashSet<String> = HashSet::new();
        let mut superseded_by_links: HashSet<String> = HashSet::new();
        let (mut link_add, mut link_update, mut link_adopt, mut link_unchanged, mut link_automatic) =
            (0usize, 0usize, 0usize, 0usize, 0usize);

        let link_entry = |p: &DirLinkProposal, kind: &str, detail: &str| -> Value {
            json!({
                "kind": kind,
                "resource": p.resource,
                "relativePath": p.relative,
                "sourcePath": p.source,
                "targetPath": p.path,
                "detail": detail,
                "warnings": p.warnings,
            })
        };

        for lp in dir_link_proposals {
            check_cancelled(cancel)?;
            let identity = target_identity(&lp.path);
            let (keys, previous) = match manifest_index.profile_target(&manifest, &lp.path, id) {
                Ok(found) => found,
                Err(error) => {
                    link_destinations.insert(identity);
                    link_previews.push(link_entry(&lp, "blocked", &error));
                    continue;
                }
            };
            let foreign = !previous.is_null()
                && (previous["profileId"] != id
                    || previous["resource"] != lp.resource
                    || previous["targetPath"] != json!(lp.path));
            let aliases = keys.len() > 1
                || keys.first().is_some_and(|key| {
                    key.as_str() != lp.path.to_string_lossy().as_ref()
                        && *key != scoped_key(&lp.path, id)
                });
            if !lp.warnings.is_empty() {
                link_warnings.push(json!({"relativePath": lp.relative, "messages": lp.warnings}));
            }
            if let Some(parent_obs) = lp.parent_obstacle.clone() {
                link_destinations.insert(identity);
                let detail = if parent_obs.is_link {
                    match &parent_obs.link_target {
                        Some(dest) => format!(
                            "父目录 {} 为符号链接（指向 {dest}），先完整备份原链接再创建实体目录并链接至 {}",
                            parent_obs.relative, lp.link_target_relative
                        ),
                        None => format!(
                            "父目录 {} 为符号链接，先完整备份原链接再创建实体目录并链接至 {}",
                            parent_obs.relative, lp.link_target_relative
                        ),
                    }
                } else {
                    format!(
                        "父路径 {} 不是目录，先完整备份原对象再创建目录并链接至 {}",
                        parent_obs.relative, lp.link_target_relative
                    )
                };
                let mut e = link_entry(&lp, "update", &detail);
                e["resolvable"] = json!(true);
                link_previews.push(e);
                links.push(PlannedLink {
                    proposal: lp,
                    kind: "update".into(),
                    replace: LinkReplaceKind::None,
                    parent_obstacle: Some(parent_obs),
                });
                link_update += 1;
                link_automatic += 1;
                continue;
            }

            let metadata = match fs::symlink_metadata(&lp.path) {
                Ok(meta) => Some(meta),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(err(e)),
            };

            match metadata {
                None => {
                    link_destinations.insert(identity);
                    let detail = format!("链接至 {}", lp.link_target_relative);
                    link_previews.push(link_entry(&lp, "add", &detail));
                    links.push(PlannedLink {
                        proposal: lp,
                        kind: "add".into(),
                        replace: LinkReplaceKind::None,
                        parent_obstacle: None,
                    });
                    link_add += 1;
                }
                Some(meta) if super::link::is_dir_link(&lp.path, &meta) => {
                    link_destinations.insert(identity.clone());
                    if super::link::dir_link_matches(&lp.path, &lp.link_target) {
                        if previous.is_null()
                            || aliases
                            || foreign
                            || compact_entry(&previous) != previous
                        {
                            let detail = format!("已链接至 {}，纳入管理", lp.link_target_relative);
                            link_previews.push(link_entry(&lp, "adopt", &detail));
                            links.push(PlannedLink {
                                proposal: lp,
                                kind: "adopt".into(),
                                replace: LinkReplaceKind::None,
                                parent_obstacle: None,
                            });
                            link_adopt += 1;
                        } else {
                            link_unchanged += 1;
                        }
                    } else {
                        let owned_by_self = !previous.is_null()
                            && previous["profileId"] == id
                            && previous["resource"] == lp.resource
                            && !manifest_index.has_other_owner(
                                &manifest,
                                &identity,
                                id,
                                &json!("skills"),
                            );
                        if owned_by_self {
                            let detail = format!("更新符号链接至 {}", lp.link_target_relative);
                            link_previews.push(link_entry(&lp, "update", &detail));
                            links.push(PlannedLink {
                                proposal: lp,
                                kind: "update".into(),
                                replace: LinkReplaceKind::ManagedLink,
                                parent_obstacle: None,
                            });
                            link_update += 1;
                        } else {
                            let obs_id = parent_obstacle_identity(&lp.path, &meta);
                            let dest = describe_link_target(&lp.path);
                            let detail = match dest {
                                Some(target_desc) => format!(
                                    "当前符号链接指向 {target_desc}，先完整备份原链接再链接至 {}",
                                    lp.link_target_relative
                                ),
                                None => format!(
                                    "当前位置存在外部符号链接，先完整备份原链接再链接至 {}",
                                    lp.link_target_relative
                                ),
                            };
                            let mut e = link_entry(&lp, "update", &detail);
                            e["resolvable"] = json!(true);
                            link_previews.push(e);
                            links.push(PlannedLink {
                                proposal: lp,
                                kind: "update".into(),
                                replace: LinkReplaceKind::Obstacle {
                                    identity: obs_id,
                                    external_link: true,
                                    legacy_entries: vec![],
                                },
                                parent_obstacle: None,
                            });
                            link_update += 1;
                            link_automatic += 1;
                        }
                    }
                }
                Some(meta) if meta.is_dir() => {
                    match inspect_legacy_managed_dir(
                        &lp.path,
                        &target_root,
                        &manifest,
                        &manifest_index,
                        id,
                    )? {
                        ExistingDirState::SharedWithOtherProfile => {
                            // Another profile still owns files inside this physical directory;
                            // keep writing physical files instead of replacing the directory with a link.
                            proposals.extend(lp.fallback_files);
                        }
                        ExistingDirState::ManagedByCurrentOnly(legacy_files) => {
                            link_destinations.insert(identity);
                            for legacy in &legacy_files {
                                superseded_by_links
                                    .insert(target_identity(Path::new(text(legacy, "targetPath"))));
                            }
                            let detail =
                                format!("替换为符号链接，指向 {}", lp.link_target_relative);
                            link_previews.push(link_entry(&lp, "update", &detail));
                            links.push(PlannedLink {
                                proposal: lp,
                                kind: "update".into(),
                                replace: LinkReplaceKind::ManagedCopyDir(legacy_files),
                                parent_obstacle: None,
                            });
                            link_update += 1;
                        }
                        ExistingDirState::HasUnmanagedContent(legacy_files) => {
                            link_destinations.insert(identity);
                            for legacy in &legacy_files {
                                superseded_by_links
                                    .insert(target_identity(Path::new(text(legacy, "targetPath"))));
                            }
                            let obs_id = parent_obstacle_identity(&lp.path, &meta);
                            let detail =
                                format!("先完整备份当前目录再链接至 {}", lp.link_target_relative);
                            let mut e = link_entry(&lp, "update", &detail);
                            e["resolvable"] = json!(true);
                            link_previews.push(e);
                            links.push(PlannedLink {
                                proposal: lp,
                                kind: "update".into(),
                                replace: LinkReplaceKind::Obstacle {
                                    identity: obs_id,
                                    external_link: false,
                                    legacy_entries: legacy_files,
                                },
                                parent_obstacle: None,
                            });
                            link_update += 1;
                            link_automatic += 1;
                        }
                    }
                }
                Some(meta) => {
                    link_destinations.insert(identity);
                    let obs_id = parent_obstacle_identity(&lp.path, &meta);
                    let detail = format!(
                        "先完整备份当前位置的对象再链接至 {}",
                        lp.link_target_relative
                    );
                    let mut e = link_entry(&lp, "update", &detail);
                    e["resolvable"] = json!(true);
                    link_previews.push(e);
                    links.push(PlannedLink {
                        proposal: lp,
                        kind: "update".into(),
                        replace: LinkReplaceKind::Obstacle {
                            identity: obs_id,
                            external_link: false,
                            legacy_entries: vec![],
                        },
                        parent_obstacle: None,
                    });
                    link_update += 1;
                    link_automatic += 1;
                }
            }
        }

        let mut targets = BTreeMap::<PathBuf, Vec<Proposal>>::new();
        for p in proposals {
            targets.entry(p.path.clone()).or_default().push(p);
        }
        let target_list: Vec<(PathBuf, Vec<Proposal>)> = targets.into_iter().collect();
        struct TargetOutcome {
            identity: String,
            warning: Option<Value>,
            preview: Option<Value>,
            planned: Option<Planned>,
            add: usize,
            update: usize,
            adopt: usize,
            unchanged: usize,
            automatic: usize,
        }
        let evaluate_target =
            |(path, mut variants): (PathBuf, Vec<Proposal>)| -> Result<TargetOutcome> {
                check_cancelled(cancel)?;
                let identity = target_identity(&path);
                variants.sort_by_key(|p| (p.index, p.priority));
                let mut p = variants[0].clone();
                if variants.len() > 1 {
                    for v in &variants[1..] {
                        if v.index == p.index
                            && v.priority == p.priority
                            && !v.payload.equals_payload(&p.payload)?
                        {
                            return Ok(TargetOutcome {
                                identity,
                                warning: None,
                                preview: Some(entry(
                                    &p,
                                    "blocked",
                                    "同一来源生成不兼容的目标内容，未写入",
                                )),
                                planned: None,
                                add: 0,
                                update: 0,
                                adopt: 0,
                                unchanged: 0,
                                automatic: 0,
                            });
                        }
                    }
                    for v in &variants[1..] {
                        if v.index != p.index && !v.payload.equals_payload(&p.payload)? {
                            p.warnings
                                .push("多个来源生成不同内容，已按来源顺序采用第一条来源".into());
                            break;
                        }
                    }
                }
                let warning = (!p.warnings.is_empty())
                    .then(|| json!({"relativePath":p.relative,"messages":p.warnings}));
                let (keys, previous) = match manifest_index.profile_target(&manifest, &path, id) {
                    Ok(found) => found,
                    Err(error) => {
                        return Ok(TargetOutcome {
                            identity,
                            warning,
                            preview: Some(entry(&p, "blocked", &error)),
                            planned: None,
                            add: 0,
                            update: 0,
                            adopt: 0,
                            unchanged: 0,
                            automatic: 0,
                        });
                    }
                };
                let foreign = !previous.is_null()
                    && (previous["profileId"] != id
                        || previous["resource"] != p.resource
                        || previous["targetPath"] != json!(path));
                let aliases = keys.len() > 1
                    || keys.first().is_some_and(|key| {
                        key.as_str() != path.to_string_lossy().as_ref()
                            && *key != scoped_key(&path, id)
                    });
                if let Some(mut parent_obs) = p.parent_obstacle.clone() {
                    if parent_obs.is_link && is_skill_package_dir("skills", &parent_obs.relative) {
                        let obs_id = target_identity(&parent_obs.path);
                        let owned_link = manifest_index
                            .profile_target(&manifest, &parent_obs.path, id)
                            .is_ok_and(|(_, prev)| {
                                prev["profileId"] == id && prev["resource"] == "skills"
                            })
                            && !manifest_index.has_other_owner(
                                &manifest,
                                &obs_id,
                                id,
                                &json!("skills"),
                            );
                        if owned_link {
                            parent_obs.managed_link = true;
                            let detail =
                                format!("将受管符号链接 {} 切换为实体目录", parent_obs.relative);
                            let e = entry(&p, "update", &detail);
                            return Ok(TargetOutcome {
                                identity,
                                warning,
                                preview: Some(e),
                                planned: Some(Planned {
                                    proposal: p,
                                    kind: "update".into(),
                                    previous,
                                    obstacle: None,
                                    parent_obstacle: Some(parent_obs),
                                }),
                                add: 0,
                                update: 1,
                                adopt: 0,
                                unchanged: 0,
                                automatic: 0,
                            });
                        }
                    }
                    let detail = if parent_obs.is_link {
                        match &parent_obs.link_target {
                        Some(dest) => format!(
                            "父目录 {} 为符号链接（指向 {dest}），先完整备份原链接再创建实体目录写入",
                            parent_obs.relative
                        ),
                        None => format!(
                            "父目录 {} 为符号链接，先完整备份原链接再创建实体目录写入",
                            parent_obs.relative
                        ),
                    }
                    } else {
                        format!(
                            "父路径 {} 不是目录，先完整备份原对象再创建目录写入",
                            parent_obs.relative
                        )
                    };
                    let mut e = entry(&p, "update", &detail);
                    e["resolvable"] = json!(true);
                    return Ok(TargetOutcome {
                        identity,
                        warning,
                        preview: Some(e),
                        planned: Some(Planned {
                            proposal: p,
                            kind: "update".into(),
                            previous,
                            obstacle: None,
                            parent_obstacle: Some(parent_obs),
                        }),
                        add: 0,
                        update: 1,
                        adopt: 0,
                        unchanged: 0,
                        automatic: 1,
                    });
                }
                let metadata = match fs::symlink_metadata(&path) {
                    Ok(metadata) => Some(metadata),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(e) => return Err(err(e)),
                };
                if let Some(meta) = &metadata {
                    if let Some(obs_id) = obstacle_from_metadata(&path, meta) {
                        let mut e =
                            entry(&p, "update", "先完整备份当前位置的目录或链接，再写入源文件");
                        e["resolvable"] = json!(true);
                        return Ok(TargetOutcome {
                            identity,
                            warning,
                            preview: Some(e),
                            planned: Some(Planned {
                                proposal: p,
                                kind: "update".into(),
                                previous,
                                obstacle: Some(obs_id),
                                parent_obstacle: None,
                            }),
                            add: 0,
                            update: 1,
                            adopt: 0,
                            unchanged: 0,
                            automatic: 1,
                        });
                    }
                    if !meta.is_file() {
                        let mut e = entry(&p, "blocked", "目标不是普通文件，已保留原位置");
                        e["reasonCode"] = json!("non-regular-target");
                        e["resolvable"] = json!(false);
                        return Ok(TargetOutcome {
                            identity,
                            warning,
                            preview: Some(e),
                            planned: None,
                            add: 0,
                            update: 0,
                            adopt: 0,
                            unchanged: 0,
                            automatic: 0,
                        });
                    }
                }
                let kind = match metadata {
                    None => "add",
                    Some(meta) => {
                        if p.payload.equals_target_file(&path, meta.len())? {
                            if previous.is_null()
                                || aliases
                                || foreign
                                || compact_entry(&previous) != previous
                            {
                                "adopt"
                            } else {
                                "unchanged"
                            }
                        } else {
                            "update"
                        }
                    }
                };
                let (mut add, mut update, mut adopt, mut unchanged) = (0, 0, 0, 0);
                match kind {
                    "add" => add = 1,
                    "update" => update = 1,
                    "adopt" => adopt = 1,
                    _ => {
                        unchanged = 1;
                        return Ok(TargetOutcome {
                            identity,
                            warning,
                            preview: None,
                            planned: None,
                            add,
                            update,
                            adopt,
                            unchanged,
                            automatic: 0,
                        });
                    }
                }
                let preview_item = entry(&p, kind, "");
                Ok(TargetOutcome {
                    identity,
                    warning,
                    preview: Some(preview_item),
                    planned: Some(Planned {
                        proposal: p,
                        kind: kind.into(),
                        previous,
                        obstacle: None,
                        parent_obstacle: None,
                    }),
                    add,
                    update,
                    adopt,
                    unchanged,
                    automatic: 0,
                })
            };
        let outcomes: Vec<TargetOutcome> = if target_list.len() < 16 {
            target_list
                .into_iter()
                .map(evaluate_target)
                .collect::<Result<Vec<_>>>()?
        } else {
            let workers = worker_count(target_list.len());
            let chunk_size = target_list.len().div_ceil(workers);
            let mut batches = Vec::with_capacity(workers);
            let mut iter = target_list.into_iter();
            loop {
                let batch: Vec<_> = iter.by_ref().take(chunk_size).collect();
                if batch.is_empty() {
                    break;
                }
                batches.push(batch);
            }
            let eval_ref = &evaluate_target;
            let results: Vec<Result<Vec<TargetOutcome>>> = std::thread::scope(|scope| {
                let handles: Vec<_> = batches
                    .into_iter()
                    .map(|batch| {
                        scope.spawn(move || {
                            batch.into_iter().map(eval_ref).collect::<Result<Vec<_>>>()
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("sync target comparison worker"))
                    .collect()
            });
            let mut merged = Vec::new();
            for group in results {
                merged.extend(group?);
            }
            merged
        };
        check_cancelled(cancel)?;
        let (mut items, mut previews) = (vec![], blocked);
        let mut automatic = link_automatic;
        let (mut add, mut update, mut adopt, mut unchanged) =
            (link_add, link_update, link_adopt, link_unchanged);
        let mut destinations = HashSet::with_capacity(outcomes.len() + link_destinations.len());
        destinations.extend(link_destinations);
        let mut warnings = link_warnings;
        for outcome in outcomes {
            destinations.insert(outcome.identity);
            add += outcome.add;
            update += outcome.update;
            adopt += outcome.adopt;
            unchanged += outcome.unchanged;
            automatic += outcome.automatic;
            if let Some(warning) = outcome.warning {
                warnings.push(warning);
            }
            if let Some(preview_item) = outcome.preview {
                previews.push(preview_item);
            }
            if let Some(planned) = outcome.planned {
                items.push(planned);
            }
        }
        previews.extend(link_previews);
        let mut removals = vec![];
        let mut seen = HashSet::new();
        if previews.iter().all(|entry| entry["kind"] != "blocked") {
            for (key, old) in manifest["entries"].as_object().unwrap() {
                if old["profileId"] != id {
                    continue;
                }
                let path = Path::new(text(old, "targetPath"));
                let identity = target_identity(path);
                if destinations.contains(&identity)
                    || superseded_by_links.contains(&identity)
                    || !seen.insert(identity.clone())
                {
                    continue;
                }
                if target_identity(Path::new(key)) != identity && *key != scoped_key(path, id) {
                    continue;
                }
                let Some(relative) = relative_target(path, &target_root) else {
                    continue;
                };
                let relative = relative.to_string_lossy().replace('\\', "/");
                let path = target_root.join(&relative);
                let resource = text(old, "resource");
                if !super::transaction::owned_relative(resource, &relative)
                    || relative == ".codex/config.toml"
                {
                    continue;
                }
                let is_pkg_dir = is_skill_package_dir(resource, &relative);
                if is_pkg_dir
                    && destinations
                        .iter()
                        .any(|dest| target_identity_starts_with(dest, &identity))
                {
                    // This managed directory link is being replaced by physical files in Phase 1.
                    continue;
                }
                let parent_blocked = self
                    .inspect_target_parent(
                        &target_anchor,
                        Path::new(&relative)
                            .parent()
                            .unwrap_or_else(|| Path::new("")),
                        Some(&mut path_cache),
                        true,
                    )?
                    .is_some();
                let shared =
                    manifest_index.has_other_owner(&manifest, &identity, id, &old["resource"]);
                let previous = manifest_index.profile_target(&manifest, &path, id)?.1;
                let mut removal = if shared {
                    compact_entry(old)
                } else {
                    compact_entry(&previous)
                };
                removal["relativePath"] = json!(relative);
                let mut non_link_dir_for_link_entry = false;
                let missing = if parent_blocked {
                    true
                } else {
                    match fs::symlink_metadata(&path) {
                        Ok(meta) if is_pkg_dir => {
                            if super::link::is_dir_link(&path, &meta) {
                                false
                            } else {
                                // Never delete a real directory that replaced a managed link.
                                non_link_dir_for_link_entry = true;
                                false
                            }
                        }
                        Ok(meta)
                            if meta.is_dir() || meta.file_type().is_symlink() || meta.is_file() =>
                        {
                            false
                        }
                        Ok(_) => return Err("目标不是普通文件，已保留原位置".into()),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
                        Err(e) => return Err(err(e)),
                    }
                };
                removal["metadataOnly"] =
                    json!(shared || parent_blocked || non_link_dir_for_link_entry);
                let restore = !parent_blocked && removal["mergedPolicyOriginal"]["existed"] == true;
                let detail = if shared {
                    "其他配置仍使用此文件，仅清理当前配置记录"
                } else if parent_blocked {
                    "目标父目录为符号链接，已保留外部目录并仅清理历史记录"
                } else if non_link_dir_for_link_entry {
                    "原链接位置已变为实体目录，保留目录并仅清理路径记录"
                } else if restore {
                    "恢复同步前的配置字段，保留其他内容"
                } else if missing {
                    "目标已不存在，清理路径记录"
                } else if is_pkg_dir {
                    "源中已删除，移除对应符号链接"
                } else {
                    "源中已删除，备份后删除对应目标"
                };
                previews.push(json!({"kind":"remove","resource":old["resource"],"relativePath":relative,"targetPath":path,"detail":detail,"reasonCode":if missing&&!restore {"already-missing"}else{"source-removed"}}));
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
        let mut parent_obstacles_list: Vec<(String, Value)> = Vec::new();
        for obs in items
            .iter()
            .filter_map(|item| item.parent_obstacle.as_ref())
            .chain(
                links
                    .iter()
                    .filter_map(|link| link.parent_obstacle.as_ref()),
            )
            .filter(|obs| !obs.managed_link)
        {
            if !parent_obstacles_list
                .iter()
                .any(|(key, _)| key == &obs.relative)
            {
                let pos = parent_obstacles_list
                    .iter()
                    .position(|(key, _)| key.as_str() > obs.relative.as_str())
                    .unwrap_or(parent_obstacles_list.len());
                parent_obstacles_list.insert(
                    pos,
                    (
                        obs.relative.clone(),
                        json!({
                            "relativePath": obs.relative,
                            "targetPath": obs.path,
                            "isLink": obs.is_link,
                            "linkTarget": obs.link_target,
                        }),
                    ),
                );
            }
        }
        let parent_obstacles: Vec<Value> =
            parent_obstacles_list.into_iter().map(|(_, v)| v).collect();
        let all_entries = previews.clone();
        let warning_count = warnings
            .iter()
            .map(|v| v["messages"].as_array().map(Vec::len).unwrap_or(0))
            .sum::<usize>();
        let warnings_truncated = warnings.len() > 120;
        warnings.truncate(120);
        let truncated = false;
        let preview = json!({"profileId":id,"ready":true,"add":add,"update":update,"adopt":adopt,"remove":removals.len(),"unchanged":unchanged,"skipped":0,"blocked":blocked,"conflicts":0,"resolvable":automatic,"warnings":warning_count,"warningsTruncated":warnings_truncated,"warningDetails":warnings,"entries":previews,"truncated":truncated,"sourceSummaries":source_summaries,"parentObstacles":parent_obstacles});
        Ok(Plan {
            profile,
            all_entries,
            items,
            links,
            removals,
            manifest,
            preview,
        })
    }
    pub async fn preview(&self, input: Value) -> Result<Value> {
        let gen = self.preview_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let _guard = self.op_lock.read().await;
        if self.preview_gen.load(Ordering::Relaxed) != gen {
            return Err("同步预览已由新请求取代".into());
        }
        let this = self.clone();
        let profile_hint = input["profileId"]
            .as_str()
            .or_else(|| input["activeProfileId"].as_str())
            .unwrap_or("")
            .to_owned();
        let result = tokio::task::spawn_blocking(move || {
            this.build_plan_cancellable(&input, Some((&this.preview_gen, gen)))
                .map(|p| p.preview)
        })
        .await
        .map_err(|_| "同步预览任务失败".to_string())?;
        match &result {
            Ok(preview) => {
                if let Some(obstacles) = preview["parentObstacles"]
                    .as_array()
                    .filter(|list| !list.is_empty())
                {
                    self.record_memory_diagnostic(
                        "parent-obstacles-detected",
                        "info",
                        "检测到目标目录包含占位符号链接或非目录父路径",
                        json!({
                            "profileId": preview["profileId"],
                            "parentObstacles": obstacles,
                        }),
                    );
                }
            }
            Err(error) if error != "同步预览已由新请求取代" => {
                self.record_memory_diagnostic(
                    "preview-failed",
                    "error",
                    error,
                    json!({ "profileId": profile_hint }),
                );
            }
            Err(_) => {}
        }
        result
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
