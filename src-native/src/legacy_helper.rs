//! Retire the old helper's control files only after every client is direct.
//! An authenticated control request stops an owned helper automatically.
//! Unrelated processes are never signalled based on ports or PIDs.
use super::*;
use std::net::{SocketAddr, TcpStream};

const CONTROL_FILES: &[&str] = &[
    "gateway/runtime.json",
    "gateway/bootstrap.json",
    "gateway/control.token",
    "gateway/client-fallbacks.json",
];
fn bounded(root: &Path, name: &str, registered: bool) -> Result<Option<String>> {
    let path = root.join(name);
    if let Some(parent) = path.parent().filter(|p| p.exists()) {
        if !same_physical_path(parent)? {
            return Err("旧 Gateway 路径经过符号链接，未迁移".into());
        }
    }
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(err(e)),
        Ok(m) if m.file_type().is_symlink() || !m.is_file() || m.len() > 16 * 1024 * 1024 => {
            return Err("旧 Gateway 文件不是普通文件或超过读取上限，已保留".into())
        }
        _ => {}
    }
    if registered {
        return read(&path);
    }
    let source = fs::read_to_string(&path).map_err(|_| "旧 Gateway 文件无法读取，已保留")?;
    // A previously sealed native document cannot be consumed by the old app.
    // Recheck its decrypted contents after attaching the existing vault.
    if serde_json::from_str::<Value>(&source).is_ok_and(|v| v["nativeEncryptedDocument"] == 1) {
        return Ok(None);
    }
    Ok(Some(source))
}
#[cfg(unix)]
pub(super) fn process_present(pid: u32) -> bool {
    // Signal 0 performs an existence/permission query; it sends no signal.
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    (unsafe { kill(pid as i32, 0) == 0 })
        || std::io::Error::last_os_error().kind() == std::io::ErrorKind::PermissionDenied
}
#[cfg(windows)]
pub(super) fn process_present(pid: u32) -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
        fn GetExitCodeProcess(handle: *mut std::ffi::c_void, code: *mut u32) -> i32;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    }
    unsafe {
        let handle = OpenProcess(0x1000, 0, pid);
        if handle.is_null() {
            return std::io::Error::last_os_error().raw_os_error() != Some(87);
        }
        let mut code = 0;
        let present = GetExitCodeProcess(handle, &mut code) == 0 || code == 259;
        CloseHandle(handle);
        present
    }
}
#[cfg(not(any(unix, windows)))]
pub(super) fn process_present(_: u32) -> bool {
    true
}

fn owned_url(url: &str) -> bool {
    super::legacy_recovery::endpoint(url).is_some_and(|a| {
        (crate::edition::config::GATEWAY_PORT..=crate::edition::config::GATEWAY_PORT + 9)
            .contains(&a.port())
    })
}
fn toml_routes(source: &str) -> Result<Vec<String>> {
    let d = doc(source)?;
    let mut urls: Vec<_> = ["openai_base_url", "chatgpt_base_url"]
        .into_iter()
        .filter_map(|k| d.get(k).and_then(Item::as_str))
        .map(str::to_string)
        .collect();
    if let Some(providers) = d.get("model_providers").and_then(Item::as_table_like) {
        urls.extend(
            providers
                .iter()
                .filter_map(|(_, v)| v.get("base_url").and_then(Item::as_str))
                .map(str::to_string),
        );
    }
    Ok(urls)
}
/// Stop only the authenticated helper recorded by this data directory.
/// Occupied ports and reused PIDs never authorize signalling another process.
pub(super) fn preflight(root: &Path, registered: bool) -> Result<()> {
    use std::io::{Read, Write};
    if !root.join("gateway").exists() {
        return Ok(());
    }
    let Some(source) = bounded(root, "gateway/runtime.json", registered)? else {
        return Ok(());
    };
    let Ok(record) = serde_json::from_str::<Value>(&source) else {
        return Ok(());
    };
    let Some(port) = record["controlPort"]
        .as_u64()
        .filter(|p| *p > 0 && *p <= u16::MAX as u64)
    else {
        return Ok(());
    };
    if record["version"] != 1 {
        return Ok(());
    }
    if !record["pid"]
        .as_u64()
        .filter(|pid| *pid > 0 && *pid <= u32::MAX as u64)
        .is_some_and(|pid| process_present(pid as u32))
    {
        return Ok(());
    }
    let Some(token) = bounded(root, "gateway/control.token", registered)? else {
        return Ok(());
    };
    let token = token.trim();
    if token.is_empty() || token.contains(['\r', '\n']) {
        return Ok(());
    }
    let address = SocketAddr::from(([127, 0, 0, 1], port as u16));
    let mut stream = match TcpStream::connect_timeout(&address, Duration::from_millis(200)) {
        Ok(stream) => stream,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::TimedOut
            ) =>
        {
            return Ok(())
        }
        Err(e) => return Err(format!("旧 Gateway 控制连接失败：{e}")),
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .map_err(err)?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(err)?;
    write!(stream, "POST /control/stop HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}\r\n").map_err(err)?;
    let mut response = String::new();
    stream
        .take(65536)
        .read_to_string(&mut response)
        .map_err(|e| format!("旧 Gateway 停止响应读取失败：{e}"))?;
    if !response.starts_with("HTTP/1.1 200 ") && !response.starts_with("HTTP/1.0 200 ") {
        return Err("旧 Gateway 未接受已授权的停止请求，停止尚未完成；保留恢复记录".into());
    }
    let until = std::time::Instant::now() + Duration::from_secs(2);
    while root.join("gateway/runtime.json").exists() && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    if root.join("gateway/runtime.json").exists() {
        return Err("旧 Gateway 已接受停止请求，但尚未释放运行记录".into());
    }
    Ok(())
}

impl Pilot {
    pub(super) fn recover_legacy_helper(&self) -> Result<()> {
        if !self.root.join("gateway").exists() {
            return Ok(());
        }
        let mut files = serde_json::Map::new();
        for name in CONTROL_FILES {
            if let Some(source) = bounded(&self.root, name, true)? {
                files.insert((*name).into(), json!(source));
            }
        }
        if files.is_empty() {
            return Ok(());
        }
        preflight(&self.root, true)?;
        if let Some(source) = files
            .get("gateway/client-fallbacks.json")
            .and_then(Value::as_str)
        {
            let fallback: Value =
                serde_json::from_str(source).map_err(|_| "旧 Gateway fallback 损坏，已保留")?;
            let clients = fallback["clients"]
                .as_array()
                .filter(|a| a.len() <= 2)
                .ok_or("旧 Gateway fallback 客户端无效")?;
            if fallback["version"] != 1
                || !owned_url(text(&fallback, "localBaseUrl"))
                || clients
                    .iter()
                    .any(|c| !["codex-cli", "claude-cli"].contains(&text(c, "client")))
            {
                return Err("旧 Gateway fallback 身份无效，已保留".into());
            }
        }
        let mut remaining = vec![];
        if let Some(source) = read(&self.config_path())? {
            remaining.extend(toml_routes(&source)?.into_iter().filter(|u| owned_url(u)));
        }
        if let Some(source) = read(&self.claude_path())? {
            let config: Value = serde_json::from_str(&source)
                .map_err(|_| "Claude 客户端 JSON 损坏，未清理 fallback")?;
            if owned_url(text(&config["env"], "ANTHROPIC_BASE_URL")) {
                remaining.push("Claude".into());
            }
        }
        let (_, meta, profile) = self.desktop_paths();
        for path in [
            profile,
            meta.parent().unwrap().join("xwx-deck.json"),
            meta.parent().unwrap().join(format!(
                "{}.json",
                crate::edition::config::DESKTOP_LEGACY_IDS[1]
            )),
        ] {
            if let Some(source) = read(&path)? {
                let profile: Value = serde_json::from_str(&source)
                    .map_err(|_| "Desktop profile 损坏，未清理 fallback")?;
                if owned_url(text(&profile, "inferenceGatewayBaseUrl")) {
                    remaining.push("Desktop".into());
                }
            }
        }
        if !remaining.is_empty() {
            return Err(
                "旧客户端仍引用本产品本地路由；恢复记录和 fallback 已保留，请恢复直连后重试".into(),
            );
        }
        let archive_content = json!({"version":1,"files":files}).to_string();
        let archive = self.root.join(format!(
            "legacy-recovery-helper-{}.json",
            storage::digest(archive_content.as_bytes())
        ));
        // Save all original bytes before clearing the first control file. A
        // partial cleanup remains recoverable from this encrypted archive.
        if read(&archive)?.is_none() {
            write(&archive, &archive_content)?;
        }
        for (name, source) in &files {
            if read(&self.root.join(name))?.as_deref() != source.as_str() {
                return Err("旧 Gateway 生命周期文件发生外部修改，全部剩余文件已保留".into());
            }
        }
        preflight(&self.root, true)?;
        for (name, source) in files {
            let path = self.root.join(name);
            if read(&path)?.as_deref() != source.as_str() {
                return Err("旧 Gateway 清理期间发生外部修改，备份及剩余文件已保留".into());
            }
            fs::remove_file(path).map_err(err)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_runtime_ports_do_not_claim_an_unrelated_product_listener() {
        let unrelated = (crate::edition::config::GATEWAY_PORT
            ..=crate::edition::config::GATEWAY_PORT + 9)
            .find_map(|port| std::net::TcpListener::bind(("127.0.0.1", port)).ok())
            .expect("unused product port for isolated listener");
        let gateway = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let control = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let gateway_port = gateway.local_addr().unwrap().port();
        let control_port = control.local_addr().unwrap().port();
        drop((gateway, control));
        let root = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "xwx-helper-port-scope-{}-{}",
                std::process::id(),
                millis()
            ));
        fs::create_dir_all(root.join("gateway")).unwrap();
        let path = root.join("gateway/runtime.json");
        let mut runtime = json!({"version":1,"pid":2147483647,"gatewayPort":gateway_port,"controlPort":control_port});
        fs::write(&path, runtime.to_string()).unwrap();
        let result = preflight(&root, false);
        assert!(result.is_ok(), "{result:?}");
        fs::remove_file(&path).unwrap();
        fs::write(root.join("gateway/bootstrap.json"), "{\"generation\":1}").unwrap();
        fs::write(root.join("gateway/control.token"), "isolated-unit-token").unwrap();
        fs::write(
            root.join("gateway/client-fallbacks.json"),
            json!({"version":1,"localBaseUrl":format!("http://127.0.0.1:{gateway_port}")})
                .to_string(),
        )
        .unwrap();
        assert!(
            preflight(&root, false).is_ok(),
            "recorded dead route must not claim an unrelated listener"
        );
        fs::remove_file(root.join("gateway/client-fallbacks.json")).unwrap();
        assert!(
            preflight(&root, false).is_ok(),
            "unknown ownership cannot block startup or signal an unrelated listener"
        );
        fs::remove_file(root.join("gateway/bootstrap.json")).unwrap();
        fs::remove_file(root.join("gateway/control.token")).unwrap();
        runtime["gatewayPort"] = json!(unrelated.local_addr().unwrap().port());
        let before = runtime.to_string();
        fs::write(&path, &before).unwrap();
        assert!(preflight(&root, false).is_ok());
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        fs::remove_dir_all(root).unwrap();
    }
}
