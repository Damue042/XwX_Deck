//! Bounded, strictly redacted application diagnostics log and bundle builder.
//! Never records API keys, OAuth tokens, cookies, request/response bodies, or raw user paths.
use super::*;
use std::{
    collections::VecDeque,
    io::{Read, Seek, SeekFrom, Write},
};

const MAX_BYTES: u64 = 1024 * 1024;
const RING_CAPACITY: usize = 128;
const TAIL_READ_BYTES: u64 = 256 * 1024;

#[derive(Clone)]
pub(crate) struct Log {
    root: Arc<std::sync::Mutex<PathBuf>>,
    ring: Arc<std::sync::Mutex<VecDeque<Value>>>,
}

fn home_prefixes() -> Vec<String> {
    let mut prefixes = vec![];
    for key in ["USERPROFILE", "HOME"] {
        if let Ok(value) = std::env::var(key) {
            let trimmed = value.trim().trim_end_matches(['\\', '/']);
            if !trimmed.is_empty() {
                prefixes.push(trimmed.to_owned());
            }
        }
    }
    prefixes
}

pub(crate) fn redact_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let normalized = raw.replace('\\', "/");
    for prefix in home_prefixes() {
        let norm_prefix = prefix.replace('\\', "/");
        if cfg!(windows) {
            if normalized
                .to_ascii_lowercase()
                .starts_with(&norm_prefix.to_ascii_lowercase())
            {
                let rest = &normalized[norm_prefix.len()..];
                if rest.is_empty() || rest.starts_with('/') {
                    return format!("~{rest}");
                }
            }
        } else if let Some(rest) = normalized.strip_prefix(&norm_prefix) {
            if rest.is_empty() || rest.starts_with('/') {
                return format!("~{rest}");
            }
        }
    }
    redact_text(&normalized)
}

pub(crate) fn redact_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = reqwest::Url::parse(trimmed).ok()?;
    let host = parsed.host_str()?;
    Some(match parsed.port() {
        Some(port) => format!("{}://{host}:{port}", parsed.scheme()),
        None => format!("{}://{host}", parsed.scheme()),
    })
}

pub(crate) fn proxy_env_summary() -> Vec<Value> {
    let mut rows = Vec::new();
    for key in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "no_proxy",
    ] {
        let Ok(raw) = std::env::var(key) else {
            continue;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let target = if key.eq_ignore_ascii_case("no_proxy") {
            let items: Vec<&str> = trimmed
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            let preview: String = items.iter().take(8).copied().collect::<Vec<_>>().join(", ");
            redact_text(&if items.len() > 8 {
                format!("{preview} (+{})", items.len() - 8)
            } else {
                preview
            })
        } else {
            redact_host(trimmed).unwrap_or_else(|| "[set]".into())
        };
        rows.push(json!({ "name": key, "target": target }));
    }
    rows
}

pub(crate) fn redact_text(message: &str) -> String {
    static USER_PATH: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static JWT: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static EMAIL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let mut safe = upstream_diagnostics::redact(message, &[]);
    let user_path = USER_PATH.get_or_init(|| {
        regex::Regex::new(
            r#"(?i)((?:^|[\s'"(])(?:[a-z]:)?[/\\](?:Users|home)[/\\])[^/\\\s'"(),;]+"#,
        )
        .unwrap()
    });
    safe = user_path.replace_all(&safe, "${1}[user]").into_owned();
    let jwt = JWT.get_or_init(|| {
        regex::Regex::new(r"eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}(?:\.[A-Za-z0-9_-]+)?")
            .unwrap()
    });
    safe = jwt.replace_all(&safe, "[jwt-redacted]").into_owned();
    let email = EMAIL.get_or_init(|| {
        regex::Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}").unwrap()
    });
    safe = email.replace_all(&safe, "[email-redacted]").into_owned();
    safe.chars().take(2048).collect()
}

pub(crate) fn redact_value(value: Value) -> Value {
    match value {
        Value::String(text) => Value::String(redact_text(&text)),
        Value::Array(items) => Value::Array(items.into_iter().map(redact_value).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, val)| {
                    let lower = key.to_ascii_lowercase();
                    if [
                        "token",
                        "secret",
                        "password",
                        "apikey",
                        "api_key",
                        "cookie",
                        "authorization",
                        "bearer",
                    ]
                    .iter()
                    .any(|sensitive| lower.contains(sensitive))
                    {
                        (key, json!("[redacted]"))
                    } else {
                        (key, redact_value(val))
                    }
                })
                .collect(),
        ),
        other => other,
    }
}

pub(crate) fn device_id(root: &Path) -> String {
    let path = root.join("device-id.txt");
    if let Ok(Some(existing)) = read(&path) {
        let trimmed = existing.trim();
        if trimmed.len() == 18
            && trimmed.starts_with("d_")
            && trimmed[2..].bytes().all(|b| b.is_ascii_hexdigit())
        {
            return trimmed.to_ascii_lowercase();
        }
    }
    let mut bytes = [0u8; 8];
    let _ = getrandom::fill(&mut bytes);
    let id = format!(
        "d_{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    );
    let _ = write(&path, &id);
    id
}

pub(crate) fn os_version() -> String {
    #[cfg(windows)]
    {
        use windows::{
            core::{w, PCWSTR},
            Win32::System::Registry::*,
        };
        fn reg_str(key: HKEY, name: PCWSTR) -> Option<String> {
            let mut buf = vec![0u16; 256];
            let mut size = (buf.len() * 2) as u32;
            let status = unsafe {
                RegGetValueW(
                    key,
                    None,
                    name,
                    RRF_RT_REG_SZ,
                    None,
                    Some(buf.as_mut_ptr().cast()),
                    Some(&mut size),
                )
            };
            status.ok().ok()?;
            Some(
                String::from_utf16_lossy(&buf[..size as usize / 2])
                    .trim_end_matches('\0')
                    .to_owned(),
            )
        }
        let mut key = HKEY::default();
        if unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
                None,
                KEY_READ,
                &mut key,
            )
        }
        .is_ok()
        {
            let product = reg_str(key, w!("ProductName")).unwrap_or_else(|| "Windows".into());
            let display = reg_str(key, w!("DisplayVersion")).unwrap_or_default();
            let build = reg_str(key, w!("CurrentBuildNumber")).unwrap_or_default();
            let ubr: Option<u32> = {
                let mut val = 0u32;
                let mut size = 4u32;
                unsafe {
                    RegGetValueW(
                        key,
                        None,
                        w!("UBR"),
                        RRF_RT_REG_DWORD,
                        None,
                        Some((&mut val as *mut u32).cast()),
                        Some(&mut size),
                    )
                    .ok()
                    .ok()
                    .map(|_| val)
                }
            };
            unsafe {
                let _ = RegCloseKey(key);
            }
            let build_num = build.parse::<u32>().unwrap_or(0);
            let name = if build_num >= 22000 && product.contains("Windows 10") {
                product.replace("Windows 10", "Windows 11")
            } else {
                product
            };
            let full_build = match (build.is_empty(), ubr) {
                (false, Some(u)) => format!("{build}.{u}"),
                (false, None) => build,
                _ => String::new(),
            };
            let parts: Vec<&str> = [name.as_str(), display.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect();
            return if full_build.is_empty() {
                parts.join(" ")
            } else {
                format!("{} (build {full_build})", parts.join(" "))
            };
        }
        "Windows".into()
    }
    #[cfg(target_os = "macos")]
    {
        fn sysctl_string(name: &[u8]) -> Option<String> {
            let key = std::ffi::CStr::from_bytes_with_nul(name).ok()?;
            let mut len = 0usize;
            let ret = unsafe {
                libc::sysctlbyname(
                    key.as_ptr(),
                    std::ptr::null_mut(),
                    &mut len,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if ret != 0 || len == 0 || len > 256 {
                return None;
            }
            let mut buf = vec![0u8; len];
            let ret = unsafe {
                libc::sysctlbyname(
                    key.as_ptr(),
                    buf.as_mut_ptr().cast(),
                    &mut len,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if ret != 0 {
                return None;
            }
            let end = buf.iter().position(|&b| b == 0).unwrap_or(len);
            let value = String::from_utf8_lossy(&buf[..end]).trim().to_owned();
            (!value.is_empty()).then_some(value)
        }
        let product = sysctl_string(b"kern.osproductversion\0");
        let build = sysctl_string(b"kern.osversion\0");
        match (product, build) {
            (Some(ver), Some(bld)) => {
                format!("macOS {ver} (build {bld}, {})", std::env::consts::ARCH)
            }
            (Some(ver), None) => format!("macOS {ver} ({})", std::env::consts::ARCH),
            _ => format!("macOS ({})", std::env::consts::ARCH),
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH)
    }
}

fn new_event_id() -> String {
    let mut nonce = [0u8; 4];
    let _ = getrandom::fill(&mut nonce);
    let suffix: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
    format!("evt-{}-{suffix}", millis() / 1000)
}

fn read_jsonl_tail(path: &Path, limit: usize) -> Vec<Value> {
    if limit == 0 {
        return vec![];
    }
    let Ok(mut file) = fs::File::open(path) else {
        return vec![];
    };
    let Ok(meta) = file.metadata() else {
        return vec![];
    };
    let len = meta.len();
    let start = len.saturating_sub(TAIL_READ_BYTES);
    if start > 0 && file.seek(SeekFrom::Start(start)).is_err() {
        return vec![];
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return vec![];
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.lines();
    if start > 0 {
        // Skip partial first line when seeking into the middle of the file.
        let _ = lines.next();
    }
    let parsed: Vec<Value> = lines
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect();
    let skip = parsed.len().saturating_sub(limit);
    parsed.into_iter().skip(skip).collect()
}

impl Log {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            root: Arc::new(std::sync::Mutex::new(root)),
            ring: Arc::new(std::sync::Mutex::new(VecDeque::with_capacity(
                RING_CAPACITY,
            ))),
        }
    }

    pub(crate) fn set_root(&self, next: PathBuf) {
        if let Ok(mut guard) = self.root.lock() {
            *guard = next;
        }
    }

    pub(crate) fn record(
        &self,
        category: &str,
        event: &str,
        level: &str,
        summary: &str,
        detail: Value,
    ) -> String {
        let event_id = new_event_id();
        let entry = json!({
            "version": 1,
            "eventId": event_id,
            "at": storage::iso(millis()),
            "category": category,
            "event": event,
            "level": level,
            "summary": redact_text(summary),
            "detail": redact_value(detail),
        });
        if let Ok(mut ring) = self.ring.lock() {
            if ring.len() >= RING_CAPACITY {
                ring.pop_front();
            }
            ring.push_back(entry.clone());
        }
        let log = self.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn_blocking(move || {
                let _ = log.append(&entry);
            });
        } else {
            let _ = log.append(&entry);
        }
        event_id
    }

    fn append(&self, record: &Value) -> Result<()> {
        let root = self.root.lock().map_err(err)?.clone();
        fs::create_dir_all(&root).map_err(err)?;
        if !same_physical_path(&root)? {
            return Err("Diagnostic directory is not a physical path".into());
        }
        credentials::private_permissions(&root, true)?;
        let path = root.join("app-diagnostics.jsonl");
        let previous = root.join("app-diagnostics.previous.jsonl");
        for candidate in [&path, &previous] {
            match fs::symlink_metadata(candidate) {
                Ok(m) if !m.is_file() || m.file_type().is_symlink() => {
                    return Err("Diagnostic path is not a regular file".into())
                }
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(err(e)),
                _ => {}
            }
        }
        let mut line = serde_json::to_vec(record).map_err(err)?;
        line.push(b'\n');
        if fs::metadata(&path).is_ok_and(|m| m.len() + line.len() as u64 > MAX_BYTES) {
            if previous.exists() {
                fs::remove_file(&previous).map_err(err)?;
            }
            fs::rename(&path, &previous).map_err(err)?;
            credentials::private_permissions(&previous, false)?;
        }
        let mut options = fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path).map_err(err)?;
        credentials::private_permissions(&path, false)?;
        file.write_all(&line).map_err(err)
    }

    pub(crate) fn recent_events(&self, limit: usize) -> Vec<Value> {
        let root = self.root.lock().map(|g| g.clone()).unwrap_or_default();
        let mut events = read_jsonl_tail(&root.join("app-diagnostics.jsonl"), limit);
        if let Ok(ring) = self.ring.lock() {
            let mut seen: std::collections::HashSet<String> = events
                .iter()
                .filter_map(|v| v["eventId"].as_str().map(str::to_owned))
                .collect();
            for item in ring.iter() {
                if let Some(id) = item["eventId"].as_str() {
                    if seen.insert(id.to_owned()) {
                        events.push(item.clone());
                    }
                }
            }
        }
        let skip = events.len().saturating_sub(limit);
        events.into_iter().skip(skip).collect()
    }

    pub(crate) fn recent_upstream_errors(&self, limit: usize) -> Vec<Value> {
        let root = self.root.lock().map(|g| g.clone()).unwrap_or_default();
        read_jsonl_tail(&root.join("upstream-errors.jsonl"), limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_tokens_paths_emails_and_jwts() {
        let sample = r"Failed at C:\Users\demo\AppData\Local\codex.exe for user@example.test Bearer sk-secret123 eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.sig";
        let out = redact_text(sample);
        assert!(!out.contains(r"\demo\"));
        assert!(!out.contains("user@example.test"));
        assert!(!out.contains("sk-secret123"));
        assert!(!out.contains("eyJhbGciOiJIUzI1NiJ9"));
        assert!(out.contains("[user]"));
        assert!(out.contains("[email-redacted]"));
        assert!(out.contains("[jwt-redacted]"));
        assert_eq!(
            redact_host("http://alice:supersecret@proxy.internal:8080/v1?key=123").as_deref(),
            Some("http://proxy.internal:8080")
        );
    }

    #[test]
    fn records_and_reads_bounded_diagnostics_and_stable_device_id() {
        let dir = tempfile::tempdir().unwrap();
        let id1 = device_id(dir.path());
        let id2 = device_id(dir.path());
        assert_eq!(id1, id2);
        assert!(id1.starts_with("d_"));
        assert_eq!(id1.len(), 18);

        let log = Log::new(dir.path().join("logs"));
        let event_id = log.record(
            "official-auth",
            "spawn_failed",
            "error",
            "无法启动官方账号服务",
            json!({"osCode": 5, "accessToken": "must-not-leak", "path": r"C:\Users\example\codex.exe"}),
        );
        assert!(event_id.starts_with("evt-"));
        let events = log.recent_events(10);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["eventId"], event_id);
        assert_eq!(events[0]["detail"]["accessToken"], "[redacted]");
        assert!(!events[0]["detail"]["path"]
            .as_str()
            .unwrap()
            .contains("example"));
    }
}
