//! `--worker <op>` NDJSON bridge for `device-console` hot-updates.
//!
//! Allows the hot-updated `device-console` UI bundle to link/unlink AI clients for iPhone / iPad
//! on Windows even when running inside an older 1.4.0 / 1.4.1 host binary whose `deviceConsole`
//! RPC still has the legacy Mac-only guard, by delegating through the host capability bus
//! (`host.clients.registerMcp` / `host.clients.unregisterMcp` / `host.clients.getMcpStatus`).
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

const CUSTOM_TARGETS_FILE: &str = "device-tool/custom-mcp-targets.json";
const MAX_CUSTOM_TARGETS: usize = 24;

fn emit(out: &mut impl Write, ev: &Value) {
    if let Ok(bytes) = serde_json::to_vec(ev) {
        let _ = out.write_all(&bytes);
        let _ = out.write_all(b"\n");
        let _ = out.flush();
    }
}

fn host_call(
    stdin: &mut impl BufRead,
    stdout: &mut impl Write,
    call_id: &str,
    cap: &str,
    params: Value,
) -> Result<Value, String> {
    emit(
        stdout,
        &json!({
            "event": "host_call",
            "id": call_id,
            "cap": cap,
            "params": params,
        }),
    );
    let mut line = String::new();
    while let Ok(n) = stdin.read_line(&mut line) {
        if n == 0 {
            return Err("宿主未返回操作结果".into());
        }
        if let Ok(msg) = serde_json::from_str::<Value>(line.trim()) {
            if msg["cmd"] == "host_response" && msg["id"] == call_id {
                if msg["ok"] == true {
                    return Ok(msg.get("data").cloned().unwrap_or(Value::Null));
                }
                let err = msg["error"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("宿主能力调用失败");
                return Err(err.to_owned());
            }
        }
        line.clear();
    }
    Err("宿主未返回操作结果".into())
}

fn same_file_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy()
            .replace('/', "\\")
            .eq_ignore_ascii_case(&b.to_string_lossy().replace('/', "\\"))
    } else {
        a == b
    }
}

fn custom_id(path: &Path) -> String {
    let normalized = if cfg!(windows) {
        path.to_string_lossy()
            .replace('/', "\\")
            .to_ascii_lowercase()
    } else {
        path.to_string_lossy().into_owned()
    };
    let digest = format!("{:x}", Sha256::digest(normalized.as_bytes()));
    format!("custom-{}", &digest[..16])
}

fn custom_label(path: &Path) -> String {
    let file = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let parent = path
        .parent()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|p| !p.is_empty());
    match parent {
        Some(dir) => format!("{dir}/{file}"),
        None => file,
    }
}

fn expand_custom_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请填写配置文件路径".into());
    }
    let path = if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .unwrap_or_default();
        home.join(rest)
    } else {
        PathBuf::from(trimmed)
    };
    if !path.is_absolute() || path.file_name().is_none() {
        return Err("请提供有效的配置文件绝对路径".into());
    }
    if path.is_dir() {
        return Err("请选择具体的配置文件，而不是目录".into());
    }
    Ok(path)
}

fn atomic_write_bytes(path: &Path, data: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("配置路径无效")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("无法创建 {}：{e}", dir.display()))?;
    let mut staged = tempfile::Builder::new()
        .prefix(".custom-mcp-targets.xwx-")
        .tempfile_in(dir)
        .map_err(|e| format!("无法写入 {}：{e}", dir.display()))?;
    staged
        .write_all(data)
        .and_then(|_| staged.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    staged
        .persist(path)
        .map_err(|e| format!("无法保存 {}：{}", path.display(), e.error))?;
    Ok(())
}

fn handle_request(
    req: &Value,
    op_arg: &str,
    stdin: &mut impl BufRead,
    stdout: &mut impl Write,
) -> Result<Value, String> {
    let op = req["op"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(op_arg);
    let data = req.get("data").cloned().unwrap_or(Value::Null);
    let data_root = req["dataRoot"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);

    match op {
        "linkClient" => {
            let client_id = data["client"]
                .as_str()
                .or_else(|| data["clientId"].as_str())
                .unwrap_or("")
                .trim();
            let platform = data["platform"].as_str().unwrap_or("").trim();
            let device = data["device"].as_str().unwrap_or("").trim();
            let linked = data.get("linked").and_then(Value::as_bool).unwrap_or(true);
            if client_id.is_empty() {
                return Err("缺少客户端标识".into());
            }
            #[cfg(not(target_os = "macos"))]
            if platform == "ios-simulator" && linked {
                return Err("iOS 模拟器客户端接入需在 Mac 上使用".into());
            }
            let cap = if linked {
                "host.clients.registerMcp"
            } else {
                "host.clients.unregisterMcp"
            };
            host_call(
                stdin,
                stdout,
                "link-client",
                cap,
                json!({
                    "clientId": client_id,
                    "platform": platform,
                    "device": device,
                }),
            )
        }
        "linkCustomClient" => {
            let raw_path = data["path"].as_str().unwrap_or("");
            let platform = data["platform"].as_str().unwrap_or("").trim();
            let device = data["device"].as_str().unwrap_or("").trim();
            let linked = data.get("linked").and_then(Value::as_bool).unwrap_or(true);
            #[cfg(not(target_os = "macos"))]
            if platform == "ios-simulator" && linked {
                return Err("iOS 模拟器客户端接入需在 Mac 上使用".into());
            }
            let path = expand_custom_path(raw_path)?;
            let cap = if linked {
                "host.clients.registerMcp"
            } else {
                "host.clients.unregisterMcp"
            };

            // If the chosen file matches a built-in client config path, delegate to that client.
            if let Ok(Value::Array(rows)) = host_call(
                stdin,
                stdout,
                "mcp-status",
                "host.clients.getMcpStatus",
                json!({ "platform": platform, "device": device }),
            ) {
                if let Some(builtin) = rows.iter().find(|r| {
                    r["custom"] != true
                        && r["settings"]
                            .as_str()
                            .is_some_and(|s| !s.is_empty() && same_file_path(Path::new(s), &path))
                }) {
                    if let Some(bid) = builtin["id"].as_str() {
                        let blabel = builtin["label"].as_str().unwrap_or(bid);
                        let mut res = host_call(
                            stdin,
                            stdout,
                            "link-builtin",
                            cap,
                            json!({
                                "clientId": bid,
                                "platform": platform,
                                "device": device,
                            }),
                        )?;
                        res["id"] = json!(bid);
                        res["label"] = json!(blabel);
                        return Ok(res);
                    }
                }
            }

            let target_id = custom_id(&path);
            let label = custom_label(&path);
            if !linked {
                let mut res = host_call(
                    stdin,
                    stdout,
                    "unlink-custom",
                    cap,
                    json!({
                        "clientId": target_id,
                        "platform": platform,
                        "device": device,
                    }),
                )?;
                res["id"] = json!(target_id);
                res["label"] = json!(label);
                return Ok(res);
            }

            let root = data_root.ok_or("缺少数据目录")?;
            let targets_file = root.join(CUSTOM_TARGETS_FILE);
            let prev_bytes = std::fs::read(&targets_file).ok();
            let mut paths: Vec<PathBuf> = prev_bytes
                .as_deref()
                .and_then(|b| std::str::from_utf8(b).ok())
                .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
                .unwrap_or_default()
                .into_iter()
                .map(PathBuf::from)
                .filter(|p| p.is_absolute() && p.file_name().is_some())
                .collect();
            let already_present = paths.iter().any(|p| custom_id(p) == target_id);
            if !already_present {
                paths.push(path);
                let mut deduped: Vec<PathBuf> = Vec::new();
                for p in paths {
                    if !deduped.iter().any(|e| same_file_path(e, &p)) {
                        deduped.push(p);
                    }
                }
                let list: Vec<String> = deduped
                    .into_iter()
                    .take(MAX_CUSTOM_TARGETS)
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                let payload = serde_json::to_vec_pretty(&list).map_err(|e| e.to_string())?;
                atomic_write_bytes(&targets_file, &payload)?;
            }

            match host_call(
                stdin,
                stdout,
                "link-custom",
                "host.clients.registerMcp",
                json!({
                    "clientId": target_id,
                    "platform": platform,
                    "device": device,
                }),
            ) {
                Ok(mut res) => {
                    res["id"] = json!(target_id);
                    res["label"] = json!(label);
                    Ok(res)
                }
                Err(err) => {
                    if !already_present {
                        match prev_bytes {
                            Some(bytes) => {
                                let _ = atomic_write_bytes(&targets_file, &bytes);
                            }
                            None => {
                                let _ = std::fs::remove_file(&targets_file);
                            }
                        }
                    }
                    Err(err)
                }
            }
        }
        _ => Err(format!("不支持的设备工作进程操作：{op}")),
    }
}

pub fn run(op_arg: &str) {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();

    let mut first_line = String::new();
    if reader.read_line(&mut first_line).is_err() || first_line.trim().is_empty() {
        emit(
            &mut writer,
            &json!({ "event": "result", "ok": false, "error": "缺少工具任务输入" }),
        );
        return;
    }
    let req: Value = match serde_json::from_str(first_line.trim()) {
        Ok(v) => v,
        Err(_) => {
            emit(
                &mut writer,
                &json!({ "event": "result", "ok": false, "error": "工具任务 JSON 无效" }),
            );
            return;
        }
    };
    match handle_request(&req, op_arg, &mut reader, &mut writer) {
        Ok(data) => emit(
            &mut writer,
            &json!({ "event": "result", "ok": true, "data": data }),
        ),
        Err(error) => emit(
            &mut writer,
            &json!({ "event": "result", "ok": false, "error": error }),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn link_client_delegates_to_host_register_mcp() {
        let req = json!({
            "op": "linkClient",
            "data": {
                "client": "antigravity",
                "platform": "ios",
                "device": "00008140-0001",
                "linked": true
            }
        });
        let host_reply = format!(
            "{}\n",
            json!({
                "cmd": "host_response",
                "id": "link-client",
                "ok": true,
                "data": { "hint": "重启应用后生效", "clients": [] }
            })
        );
        let mut stdin = Cursor::new(host_reply.into_bytes());
        let mut stdout = Vec::new();
        let res = handle_request(&req, "linkClient", &mut stdin, &mut stdout).unwrap();
        assert_eq!(res["hint"], "重启应用后生效");

        let emitted: Value =
            serde_json::from_str(std::str::from_utf8(&stdout).unwrap().trim()).unwrap();
        assert_eq!(emitted["event"], "host_call");
        assert_eq!(emitted["cap"], "host.clients.registerMcp");
        assert_eq!(emitted["params"]["clientId"], "antigravity");
        assert_eq!(emitted["params"]["platform"], "ios");
        assert_eq!(emitted["params"]["device"], "00008140-0001");
    }

    #[test]
    fn link_custom_client_registers_and_rolls_back_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_file = dir.path().join("my-ide").join("mcp.json");
        let req = json!({
            "op": "linkCustomClient",
            "dataRoot": dir.path().to_string_lossy(),
            "data": {
                "path": cfg_file.to_string_lossy(),
                "platform": "ios",
                "device": "UDID-1",
                "linked": true
            }
        });
        let responses = format!(
            "{}\n{}\n",
            json!({ "cmd": "host_response", "id": "mcp-status", "ok": true, "data": [] }),
            json!({ "cmd": "host_response", "id": "link-custom", "ok": false, "error": "配置文件损坏" })
        );
        let mut stdin = Cursor::new(responses.into_bytes());
        let mut stdout = Vec::new();
        let err = handle_request(&req, "linkCustomClient", &mut stdin, &mut stdout).unwrap_err();
        assert_eq!(err, "配置文件损坏");
        assert!(
            !dir.path().join(CUSTOM_TARGETS_FILE).exists(),
            "rollback must remove newly created custom targets registry"
        );
    }

    #[test]
    fn link_custom_client_persists_target_on_success() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_file = dir.path().join("my-ide").join("mcp.json");
        let expected_id = custom_id(&cfg_file);
        let req = json!({
            "op": "linkCustomClient",
            "dataRoot": dir.path().to_string_lossy(),
            "data": {
                "path": cfg_file.to_string_lossy(),
                "platform": "ios",
                "device": "UDID-1",
                "linked": true
            }
        });
        let responses = format!(
            "{}\n{}\n",
            json!({ "cmd": "host_response", "id": "mcp-status", "ok": true, "data": [] }),
            json!({ "cmd": "host_response", "id": "link-custom", "ok": true, "data": { "hint": "重启应用后生效", "clients": [] } })
        );
        let mut stdin = Cursor::new(responses.into_bytes());
        let mut stdout = Vec::new();
        let res = handle_request(&req, "linkCustomClient", &mut stdin, &mut stdout).unwrap();
        assert_eq!(res["id"], expected_id);
        assert_eq!(res["label"], "my-ide/mcp.json");
        let saved: Vec<String> = serde_json::from_str(
            &std::fs::read_to_string(dir.path().join(CUSTOM_TARGETS_FILE)).unwrap(),
        )
        .unwrap();
        assert_eq!(saved.len(), 1);
    }
}
