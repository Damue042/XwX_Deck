use super::*;
use futures_util::StreamExt;
#[path = "edition/update-source.rs"]
mod source;
use sha2::{Digest, Sha256};
#[derive(Clone)]
pub(crate) struct Updates {
    inner: Arc<std::sync::Mutex<Update>>,
    events: tokio::sync::watch::Sender<Value>,
    root: PathBuf,
}
struct Update {
    state: Value,
    artifact: Value,
    manifest: Value,
    generation: u64,
    installing: bool,
    declined_version: Option<String>,
}
#[cfg(target_os = "macos")]
pub(crate) struct InstallLease(Updates);
#[cfg(target_os = "macos")]
impl Drop for InstallLease {
    fn drop(&mut self) {
        if let Ok(mut inner) = self.0.inner.lock() {
            inner.installing = false;
        }
    }
}
fn version(s: &str) -> Option<Vec<u64>> {
    let s = s.strip_prefix('v').unwrap_or(s);
    let parts = s
        .split('.')
        .map(str::parse)
        .collect::<std::result::Result<Vec<u64>, _>>()
        .ok()?;
    if parts.len() != 3 {
        return None;
    }
    Some(parts)
}
fn validate_url(value: &str) -> Result<reqwest::Url> {
    let url = reqwest::Url::parse(value).map_err(|_| "更新地址无效")?;
    if !url.username().is_empty()
        || url.password().is_some()
        || !crate::edition::config::allow_update_url(&url)
    {
        return Err("更新地址不符合当前版本的来源规则".into());
    }
    Ok(url)
}
fn windows_installer(name: &str) -> bool {
    name == "XwX Deck Setup.exe" || name.ends_with("-setup.exe")
}
fn current_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}
fn current_arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    }
}
fn artifact_identity(manifest: &Value, portable: bool) -> Option<Value> {
    if !source::release_supported(manifest) {
        return None;
    }
    let platform = current_platform();
    let arch = current_arch();
    let artifact = manifest["files"].as_array()?.iter().find(|f| {
        f["platform"] == platform
            && f["arch"] == arch
            && artifact_extension_matches(text(f, "name"), platform, portable)
    })?;
    let parsed = reqwest::Url::parse(text(artifact, "url")).ok()?;
    Some(json!({
        "version": manifest["version"],
        "name": artifact["name"],
        "size": artifact["size"],
        "sha256": artifact["sha256"].as_str().map(str::to_lowercase),
        "fileId": artifact["fileId"],
        "path": parsed.path(),
        "query": parsed.query(),
    }))
}
fn same_selected_artifact(latest: &Value, selected: &Value, portable: bool) -> bool {
    match (
        artifact_identity(latest, portable),
        artifact_identity(selected, portable),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}
fn artifact_extension_matches(name: &str, platform: &str, portable: bool) -> bool {
    if platform == "windows" {
        if portable {
            name.ends_with(".exe") && !windows_installer(name)
        } else {
            windows_installer(name)
        }
    } else {
        name.ends_with(".dmg")
    }
}
fn busy(update: &Update) -> bool {
    update.installing
        || ["downloading", "installing", "ready"].contains(&text(&update.state, "status"))
        || update.state["downloadPath"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
}
/// Remove finished update files and every old program backup beside the
/// running executable. Files still in use are skipped and retried next start.
fn remove_leftovers(updates: &Path, executable: &Path) {
    for entry in fs::read_dir(updates).into_iter().flatten().flatten() {
        let path = entry.path();
        match fs::symlink_metadata(&path) {
            Ok(info) if info.is_dir() => {
                let _ = fs::remove_dir_all(&path);
            }
            Ok(_) => {
                let _ = fs::remove_file(&path);
            }
            Err(_) => {}
        }
    }
    let (Some(directory), Some(name)) = (
        executable.parent(),
        executable.file_name().and_then(|n| n.to_str()),
    ) else {
        return;
    };
    let prefix = format!("{name}.previous-");
    for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with(&prefix))
            && entry.file_type().is_ok_and(|t| t.is_file())
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}
impl Updates {
    pub fn new(root: PathBuf) -> Self {
        #[cfg(target_os = "windows")]
        let portable = !crate::windows_setup::is_registered();
        #[cfg(not(target_os = "windows"))]
        let portable = false;
        #[allow(unused_mut)]
        let mut state = json!({"status":"idle","currentVersion":env!("CARGO_PKG_VERSION"),"channel":"release","portable":portable,"installMode":if cfg!(target_os="macos"){"manual-dmg"}else{"automatic"},"supported":cfg!(any(target_os="macos",target_os="windows")),"updateAvailable":false});
        #[cfg(target_os = "windows")]
        let state = {
            let mut state = state;
            if let Some(error) = crate::windows_setup::previous_error(&root)
                .or_else(|| crate::portable_update::previous_error(&root))
            {
                state["status"] = json!("error");
                state["error"] = json!(error);
                state["lastInstallError"] = json!(error);
            }
            state
        };
        #[cfg(target_os = "macos")]
        {
            if crate::edition::config::AUTOMATIC_MACOS_UPDATES && crate::macos_update::available() {
                state["installMode"] = json!("automatic");
                if let Some(version) = crate::macos_update::current_version() {
                    state["currentVersion"] = json!(version);
                }
            }
            if let Ok(bytes) = fs::read(root.join("updates/macos-install-result.json")) {
                if let Ok(result) = serde_json::from_slice::<Value>(&bytes) {
                    if result["status"] == "error" {
                        state["status"] = json!("error");
                        state["error"] = result["error"].clone();
                    }
                    state["lastInstall"] = result;
                }
            }
        }
        let declined_version = read(&root.join("declined-update.json"))
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v["version"].as_str().map(str::to_owned));
        let (events, _) = tokio::sync::watch::channel(state.clone());
        Self {
            root,
            events,
            inner: Arc::new(std::sync::Mutex::new(Update {
                state,
                artifact: Value::Null,
                manifest: Value::Null,
                generation: 0,
                installing: false,
                declined_version,
            })),
        }
    }
    pub fn state(&self) -> Value {
        self.inner.lock().unwrap().state.clone()
    }
    pub fn is_declined(&self, version: &str) -> bool {
        !version.is_empty()
            && self
                .inner
                .lock()
                .ok()
                .and_then(|inner| inner.declined_version.clone())
                .as_deref()
                == Some(version)
    }
    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<Value> {
        self.events.subscribe()
    }
    fn notify(&self, state: &Value) {
        if state["status"] == "error" {
            let msg = state["error"].as_str().unwrap_or("更新流程发生错误");
            let _ = crate::core::app_diagnostics::Log::new(self.root.clone()).record(
                "updates",
                "update_error",
                "error",
                &crate::core::app_diagnostics::redact_text(msg),
                json!({
                    "channel": state["channel"],
                    "targetVersion": state["latestVersion"],
                    "installMode": state["installMode"],
                }),
            );
        }
        let _ = self.events.send(state.clone());
    }
    #[cfg(target_os = "macos")]
    pub fn claim_install(&self) -> Result<InstallLease> {
        let mut inner = self.inner.lock().map_err(err)?;
        if inner.installing {
            return Err("更新正在安装，请等待完成".into());
        }
        inner.installing = true;
        Ok(InstallLease(self.clone()))
    }
    pub(super) fn clear_idle_cache(&self) -> Result<Option<u64>> {
        // Hold the updater lock through removal. A new download cannot move
        // from available to downloading while its directory is being cleared.
        let inner = self.inner.lock().map_err(err)?;
        if busy(&inner) {
            return Ok(None);
        }
        application_repair::remove_cache(&self.root.join("updates"))
    }
    /// Called after the running version has started successfully.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn remove_leftovers(&self, executable: &Path) {
        let Ok(inner) = self.inner.lock() else {
            return;
        };
        if !busy(&inner) {
            remove_leftovers(&self.root.join("updates"), executable);
        }
    }
    async fn manifest(&self) -> Result<Value> {
        source::manifest(&self.root).await
    }
    fn begin_check(&self, background: bool) -> Option<u64> {
        let mut inner = self.inner.lock().unwrap();
        if inner.installing
            || inner.state["status"] == "downloading"
            || (background
                && [Some("ready"), Some("checking")].contains(&inner.state["status"].as_str()))
        {
            return None;
        }
        inner.generation += 1;
        // A background read must not prevent an explicit download of an
        // already offered version. Its generation will then supersede this read.
        if !background || inner.state["status"] != "available" {
            inner.state["status"] = json!("checking");
        }
        Some(inner.generation)
    }
    pub async fn check(&self) -> Result<Value> {
        self.check_inner(false).await
    }
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    pub async fn check_background(&self) -> Result<Value> {
        self.check_inner(true).await
    }
    /// Used only after automatic install retries for the current `ready`
    /// artifact are exhausted: checks whether a newer/replaced release has been
    /// published without disturbing a valid matching `ready` download.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    pub async fn check_newer_if_ready(&self) -> Result<Value> {
        let (selected, portable, generation) = {
            let inner = self.inner.lock().unwrap();
            if inner.installing || inner.state["status"] != "ready" {
                return Ok(inner.state.clone());
            }
            (
                inner.manifest.clone(),
                inner.state["portable"] == true,
                inner.generation,
            )
        };
        let Ok(latest) = self.manifest().await else {
            return Ok(self.state());
        };
        if same_selected_artifact(&latest, &selected, portable) {
            return Ok(self.state());
        }
        {
            let inner = self.inner.lock().unwrap();
            if inner.installing
                || inner.generation != generation
                || inner.state["status"] != "ready"
            {
                return Ok(inner.state.clone());
            }
        }
        self.check_inner(false).await
    }
    fn clear_download_fields(state: &mut Value) {
        if let Some(obj) = state.as_object_mut() {
            for key in [
                "downloadPath",
                "percent",
                "transferred",
                "total",
                "bytesPerSecond",
                "background",
            ] {
                obj.remove(key);
            }
        }
    }
    async fn check_inner(&self, background: bool) -> Result<Value> {
        let Some(generation) = self.begin_check(background) else {
            return Ok(self.state());
        };
        let fetched = self.manifest().await;
        let mut inner = self.inner.lock().unwrap();
        if inner.installing || inner.generation != generation {
            return Ok(inner.state.clone());
        }
        let manifest = match fetched {
            Ok(v) => v,
            Err(e) => {
                inner.state["status"] = json!("error");
                inner.state["error"] = json!(e);
                inner.state["updateAvailable"] = json!(false);
                Self::clear_download_fields(&mut inner.state);
                inner.artifact = Value::Null;
                let next = inner.state.clone();
                drop(inner);
                self.notify(&next);
                return Ok(next);
            }
        };
        let platform = current_platform();
        let arch = current_arch();
        let newer = source::release_supported(&manifest)
            && version(text(&manifest, "version")) > version(text(&inner.state, "currentVersion"));
        let artifact = manifest["files"]
            .as_array()
            .and_then(|files| {
                files.iter().find(|f| {
                    f["platform"] == platform
                        && f["arch"] == arch
                        && artifact_extension_matches(
                            text(f, "name"),
                            platform,
                            inner.state["portable"] == true,
                        )
                })
            })
            .cloned()
            .unwrap_or(Value::Null);
        if newer
            && (artifact.is_null()
                || artifact["size"]
                    .as_u64()
                    .is_none_or(|n| n == 0 || n > 1024 * 1024 * 1024)
                || !text(&artifact, "sha256")
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit())
                || text(&artifact, "sha256").len() != 64
                || validate_url(text(&artifact, "url")).is_err()
                || !artifact_extension_matches(
                    text(&artifact, "name"),
                    platform,
                    inner.state["portable"] == true,
                )
                || text(&artifact, "name").contains(['/', '\\']))
        {
            inner.state["status"] = json!("error");
            inner.state["error"] = json!("缺少当前平台可校验的制品");
            Self::clear_download_fields(&mut inner.state);
            let next = inner.state.clone();
            drop(inner);
            self.notify(&next);
            return Ok(next);
        }
        inner.state["status"] = json!(if newer { "available" } else { "up-to-date" });
        inner.state["updateAvailable"] = json!(newer);
        inner.state["targetVersion"] = manifest["version"].clone();
        inner.state["releaseNotes"] = manifest["changelog"].clone();
        inner.state["releaseDate"] = manifest["publishedAt"].clone();
        inner.state["size"] = artifact["size"].clone();
        inner.state["sha256"] = artifact["sha256"].clone();
        inner.state.as_object_mut().unwrap().remove("error");
        Self::clear_download_fields(&mut inner.state);
        inner.artifact = artifact;
        inner.manifest = manifest;
        let next = inner.state.clone();
        drop(inner);
        self.notify(&next);
        Ok(next)
    }
    pub fn cancel(&self) -> Result<Value> {
        let mut inner = self.inner.lock().unwrap();
        if inner.installing {
            return Err("更新正在安装，请等待完成".into());
        }
        inner.generation += 1;
        let declined = inner.state["targetVersion"].clone();
        write(
            &self.root.join("declined-update.json"),
            &json!({"version":declined}).to_string(),
        )?;
        inner.declined_version = declined.as_str().map(str::to_owned);
        inner.state["status"] = json!(if inner.state["updateAvailable"] == true {
            "available"
        } else {
            "idle"
        });
        Self::clear_download_fields(&mut inner.state);
        let next = inner.state.clone();
        drop(inner);
        self.notify(&next);
        Ok(next)
    }
    pub fn download(&self) -> Result<Value> {
        self.download_with(false)
    }
    pub fn download_with(&self, background: bool) -> Result<Value> {
        let (artifact, generation, target, selected) = {
            let mut inner = self.inner.lock().unwrap();
            if inner.installing {
                return Err("更新正在安装，请等待完成".into());
            }
            if inner.state["status"] == "downloading" {
                if !background {
                    inner.state.as_object_mut().unwrap().remove("background");
                }
                return Ok(inner.state.clone());
            }
            if ![Some("available"), Some("ready")].contains(&inner.state["status"].as_str())
                || inner.state["updateAvailable"] != true
                || inner.artifact.is_null()
            {
                return Err("请先检查并选择有效更新".into());
            }
            inner.generation += 1;
            inner.state["status"] = json!("downloading");
            inner.state["percent"] = json!(0);
            if background {
                inner.state["background"] = json!(true);
            } else {
                inner.state.as_object_mut().unwrap().remove("background");
                if inner.declined_version.as_deref() == Some(text(&inner.state, "targetVersion")) {
                    inner.declined_version = None;
                    let _ = fs::remove_file(self.root.join("declined-update.json"));
                }
            }
            (
                inner.artifact.clone(),
                inner.generation,
                text(&inner.state, "targetVersion").to_string(),
                inner.manifest.clone(),
            )
        };
        let this = self.clone();
        this.notify(&this.state());
        let portable = this.state()["portable"] == true;
        tokio::spawn(async move {
            let directory = this.root.join("updates");
            let temp = directory.join(format!("download-{generation}.part"));
            let result = async {
                let latest = this.manifest().await?;
                if !same_selected_artifact(&latest, &selected, portable) {
                    return Err("更新源或版本已更改，请重新检查；未继续下载".into());
                }
                if this.inner.lock().unwrap().generation != generation {
                    return Err("下载已取消".into());
                }
                fs::create_dir_all(&directory).map_err(err)?;
                let _ = fs::remove_file(&temp);
                let url = validate_url(text(&artifact, "url"))?;
                let response = source::download(url, &selected)
                    .await?
                    .error_for_status()
                    .map_err(|_| "更新下载 HTTP 错误".to_string())?;
                validate_url(response.url().as_str())?;
                let mut stream = response.bytes_stream();
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&temp)
                    .map_err(err)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    file.set_permissions(fs::Permissions::from_mode(0o600))
                        .map_err(err)?;
                }
                let mut hash = Sha256::new();
                let mut size = 0u64;
                let expected = artifact["size"].as_u64().ok_or("无效更新大小")?;
                let start = millis();
                let mut last_notify = 0u128;
                while let Some(chunk) = stream.next().await {
                    let chunk = chunk.map_err(|_| "更新下载中断".to_string())?;
                    if this.inner.lock().unwrap().generation != generation {
                        return Err("下载已取消".into());
                    }
                    size += chunk.len() as u64;
                    if size > expected {
                        return Err("下载大小不匹配".into());
                    }
                    use std::io::Write;
                    file.write_all(&chunk).map_err(err)?;
                    hash.update(&chunk);
                    let now = millis();
                    let snapshot = {
                        let mut inner = this.inner.lock().unwrap();
                        inner.state["transferred"] = json!(size);
                        inner.state["total"] = json!(expected);
                        inner.state["percent"] = json!(100.0 * size as f64 / expected as f64);
                        inner.state["bytesPerSecond"] =
                            json!(size as f64 / (now.saturating_sub(start).max(1) as f64 / 1000.0));
                        (now.saturating_sub(last_notify) >= 150 || size == expected)
                            .then(|| inner.state.clone())
                    };
                    if let Some(snapshot) = snapshot {
                        last_notify = now;
                        this.notify(&snapshot);
                    }
                }
                let digest = format!("{:x}", hash.finalize());
                if size != expected || digest != text(&artifact, "sha256").to_lowercase() {
                    return Err("下载 SHA-256 或大小校验失败".into());
                }
                file.sync_all().map_err(err)?;
                drop(file);
                let path = directory.join(format!(
                    "XwX-Deck-{target}{}",
                    if cfg!(target_os = "macos") {
                        ".dmg"
                    } else if windows_installer(text(&artifact, "name")) {
                        "-setup.exe"
                    } else {
                        ".exe"
                    }
                ));
                let next = {
                    let mut inner = this.inner.lock().unwrap();
                    if inner.generation != generation {
                        return Err("下载已取消".into());
                    }
                    fs::rename(&temp, &path).map_err(err)?;
                    inner.state["status"] = json!("ready");
                    inner.state["downloadPath"] = json!(path);
                    inner.state.clone()
                };
                this.notify(&next);
                Ok::<_, String>(())
            }
            .await;
            if let Err(e) = result {
                let _ = fs::remove_file(&temp);
                let next = {
                    let mut inner = this.inner.lock().unwrap();
                    if inner.generation == generation {
                        inner.state["status"] = json!("error");
                        inner.state["error"] = json!(e);
                        Some(inner.state.clone())
                    } else {
                        None
                    }
                };
                if let Some(next) = next {
                    this.notify(&next);
                }
            }
        });
        Ok(self.state())
    }
    /// Resets a broken/quarantined local `ready` download back to `available`
    /// so automatic updates can cleanly re-download on the next retry.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    pub fn reset_ready_to_available(&self) {
        let next = {
            let mut inner = self.inner.lock().unwrap();
            if inner.installing || inner.state["status"] != "ready" {
                return;
            }
            inner.state["status"] = json!("available");
            Self::clear_download_fields(&mut inner.state);
            inner.state.clone()
        };
        self.notify(&next);
    }
    pub async fn installer(&self) -> Result<PathBuf> {
        let (path, selected, artifact, portable) = {
            let inner = self.inner.lock().unwrap();
            if inner.state["status"] != "ready" {
                return Err("请先下载并校验更新".into());
            }
            (
                PathBuf::from(text(&inner.state, "downloadPath")),
                inner.manifest.clone(),
                inner.artifact.clone(),
                inner.state["portable"] == true,
            )
        };
        let latest = self.manifest().await?;
        if !same_selected_artifact(&latest, &selected, portable) {
            self.check().await?;
            return Err("更新版本已变化，请重新确认并下载".into());
        }
        let updates_dir = self.root.join("updates");
        let expected_sha = text(&artifact, "sha256").to_lowercase();
        let expected_size = artifact["size"].as_u64().unwrap_or(0);
        let expected_version = text(&selected, "version").to_owned();
        let verified_path = path.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            if verified_path.parent() != Some(updates_dir.as_path()) {
                return Err("安装包路径不匹配".into());
            }
            let metadata = fs::symlink_metadata(&verified_path).map_err(err)?;
            if metadata.file_type().is_symlink() {
                return Err("安装包不允许符号链接".into());
            }
            let mut hash = Sha256::new();
            use std::io::Read;
            let mut file = fs::File::open(&verified_path).map_err(err)?;
            let mut buffer = [0u8; 65536];
            loop {
                let n = file.read(&mut buffer).map_err(err)?;
                if n == 0 {
                    break;
                }
                hash.update(&buffer[..n]);
            }
            if format!("{:x}", hash.finalize()) != expected_sha || metadata.len() != expected_size {
                return Err("安装包已被修改，未打开".into());
            }
            #[cfg(target_os = "windows")]
            if !portable {
                crate::windows_setup::validate(&verified_path, &expected_version)?;
            }
            #[cfg(not(target_os = "windows"))]
            let _ = expected_version;
            Ok(())
        })
        .await
        .map_err(err)??;
        Ok(path)
    }
}

#[cfg(test)]
mod update_check_tests {
    use super::*;
    fn fixture() -> Updates {
        Updates::new(
            std::env::temp_dir().join(format!("update-check-fixture-{}", std::process::id())),
        )
    }
    #[test]
    fn background_check_keeps_ready_downloading_and_inflight_selection() {
        for status in ["ready", "downloading", "checking"] {
            let updates = fixture();
            let before = json!({"status":status,"targetVersion":"9.8.7","downloadPath":"keep-current-selection"});
            {
                let mut inner = updates.inner.lock().unwrap();
                inner.state = before.clone();
                inner.generation = 7;
            }
            assert!(updates.begin_check(true).is_none());
            assert_eq!(updates.state(), before);
            assert_eq!(updates.inner.lock().unwrap().generation, 7);
        }
    }
    #[test]
    fn background_check_leaves_available_version_downloadable() {
        let updates = fixture();
        updates.inner.lock().unwrap().state = json!({"status":"available","targetVersion":"9.8.7"});
        assert!(updates.begin_check(true).is_some());
        assert_eq!(updates.state()["status"], "available");
    }
    #[test]
    fn newer_explicit_check_supersedes_the_previous_generation() {
        let updates = fixture();
        let first = updates.begin_check(false).unwrap();
        let second = updates.begin_check(false).unwrap();
        assert!(second > first);
        assert_ne!(updates.inner.lock().unwrap().generation, first);
        assert_eq!(updates.inner.lock().unwrap().generation, second);
    }
    #[test]
    fn startup_cleanup_removes_update_leftovers_and_old_backups_only() {
        let root = std::env::temp_dir().join(format!("update-leftovers-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let install = root.join("install");
        let updates = root.join("data/updates");
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(updates.join("startup-abc")).unwrap();
        for name in [
            "XwX-Deck-1.2.3-setup.exe",
            "XwX-Deck-1.2.3-setup.install.log",
            "xwx-setup-update-1.exe",
            "xwx-setup-update-1.result.json",
            "startup-abc/confirmed.json",
        ] {
            fs::write(updates.join(name), "old").unwrap();
        }
        for name in [
            "XwX Deck.exe",
            "XwX Deck.exe.previous-0123456789abcdef",
            "XwX Deck.exe.previous-0123456789abcdef-held",
            "uninstall.exe",
            "keep.txt",
        ] {
            fs::write(install.join(name), "keep").unwrap();
        }
        let updater = Updates::new(root.join("data"));
        updater.inner.lock().unwrap().state = json!({"status":"downloading"});
        updater.remove_leftovers(&install.join("XwX Deck.exe"));
        assert!(updates.join("XwX-Deck-1.2.3-setup.exe").exists());
        updater.inner.lock().unwrap().state = json!({"status":"up-to-date"});
        updater.remove_leftovers(&install.join("XwX Deck.exe"));
        assert_eq!(fs::read_dir(&updates).unwrap().count(), 0);
        let mut left: Vec<_> = fs::read_dir(&install)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["XwX Deck.exe", "keep.txt", "uninstall.exe"]);
        fs::remove_dir_all(root).unwrap();
    }
}
