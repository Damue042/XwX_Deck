//! Authenticated loopback console daemon for `xwx-device --console-daemon`.
//!
//! Owns all Android (ADB), HarmonyOS (HDC), iOS signing/workbench, session journaling,
//! and WebSocket frame relays inside the hot-updatable `device-console` worker binary.
//! The main desktop app remains a thin host bridge (Tauri windows, OS dialogs, MCP registration).

use crate::android::{self, Adb, Android};
use crate::device_activity;
use crate::harmony::Harmony;
#[cfg(target_os = "macos")]
use crate::helper_usage;
use crate::ios_signing;

use axum::{
    extract::{
        ws::{Message, WebSocketUpgrade},
        State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{
        sse::{Event as SseEvent, KeepAlive, Sse},
        IntoResponse,
    },
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::SinkExt;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::convert::Infallible;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{broadcast, watch};
use tokio::time::{timeout, Duration};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Handshake {
    root: String,
    #[serde(default)]
    mcp_command: String,
    token: String,
    #[serde(default)]
    base_ipa_path: Option<String>,
    #[serde(default)]
    runtime_config: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RpcRequest {
    op: String,
    #[serde(default)]
    data: Value,
    #[serde(default)]
    base_ipa_path: Option<String>,
}

struct DaemonCtx {
    root: PathBuf,
    mcp_command: String,
    token: String,
    base_ipa_path: tokio::sync::RwLock<Option<PathBuf>>,
    android: Android,
    harmony: Harmony,
    state: tokio::sync::Mutex<ConsoleState>,
    journal: Arc<Mutex<Option<Session>>>,
    events: broadcast::Sender<Value>,
}

#[derive(Default)]
struct ConsoleState {
    android_relay: Option<(String, Adb)>,
    harmony_relay: Option<String>,
    android_bg_prepare: bool,
    ios_frames: Option<String>,
    wifi_attempts: HashMap<String, Option<std::time::Instant>>,
    wifi_preparations: HashMap<String, tokio::task::AbortHandle>,
}

struct Session {
    id: String,
    device: String,
    #[cfg(target_os = "macos")]
    helper: Option<std::fs::File>,
    journal: std::fs::File,
    sequence: u64,
    recording_id: Option<u64>,
}

impl Session {
    fn log(&mut self, event: &str, details: Value) -> Result<Value, String> {
        self.sequence += 1;
        let row = json!({
            "schema": 1,
            "time": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "session": self.id,
            "sequence": self.sequence,
            "recording": self.recording_id,
            "event": event,
            "details": details,
        });
        writeln!(self.journal, "{row}")
            .and_then(|_| self.journal.flush())
            .map_err(|e| format!("无法写入操作日志：{e}"))?;
        Ok(row)
    }
}

fn open_journal(root: &Path, id: &str) -> Result<std::fs::File, String> {
    let dir = root.join("logs");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(dir.join(format!(
            "{}-{id}.jsonl",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        )))
        .map_err(|e| e.to_string())
}

fn random_hex(bytes: usize) -> Result<String, String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().into()
}

fn log_row(journal: &Mutex<Option<Session>>, event: &str, details: Value) -> Option<Value> {
    let mut guard = journal.lock().ok()?;
    let session = guard.as_mut()?;
    if details
        .get("device")
        .and_then(Value::as_str)
        .is_some_and(|d| d != session.device)
    {
        return None;
    }
    session.log(event, details).ok()
}

fn emit_event(ctx: &DaemonCtx, value: Value) {
    let _ = ctx.events.send(value);
}

fn self_worker_cmd() -> Result<Command, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    cmd.env("XWX_DECK_DEVICE_WORKER", "1")
        .env_remove("XWX_PHONE_INSTALL_PACKAGE")
        .kill_on_drop(true);
    Ok(cmd)
}

async fn resolve_ios_helper(
    ctx: &DaemonCtx,
    udid: &str,
    device_name: Option<&str>,
    req_base_ipa: Option<&str>,
) -> Result<ios_signing::PreparedHelper, String> {
    let fallback_base = req_base_ipa
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| ctx.base_ipa_path.try_read().ok().and_then(|g| g.clone()));
    ios_signing::prepare_ipa_for_device(udid, device_name, fallback_base.as_deref()).await
}

async fn call_self_workbench(
    ctx: &DaemonCtx,
    op: &str,
    device: &str,
    data: Option<&Value>,
    req_base_ipa: Option<&str>,
) -> Result<Value, String> {
    let mut cmd = self_worker_cmd()?;
    let stdin_data = if op == "installHelper" {
        let device_name = data.and_then(|v| v.get("name")).and_then(Value::as_str);
        let explicit_ipa = data
            .and_then(|v| v.get("ipaPath"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let prepared =
            resolve_ios_helper(ctx, device, device_name, explicit_ipa.or(req_base_ipa)).await?;
        cmd.env("XWX_PHONE_INSTALL_PACKAGE", prepared.path);
        None
    } else {
        data
    };
    cmd.args(["--workbench", op, device])
        .stdin(if stdin_data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    if let Some(data) = stdin_data {
        let mut stdin = child.stdin.take().ok_or("设备工具输入通道未打开")?;
        stdin
            .write_all(&serde_json::to_vec(data).map_err(|e| e.to_string())?)
            .await
            .map_err(|e| e.to_string())?;
    }
    let out = timeout(Duration::from_secs(15 * 60), child.wait_with_output())
        .await
        .map_err(|_| "设备工具超过 15 分钟没有返回结果，请重新连接手机后重试。".to_owned())?
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("设备工具返回无效结果：{e}"))
}

// ---------- Frame Relays ----------

async fn next_jpeg(
    reader: &mut (impl tokio::io::AsyncBufRead + Unpin),
) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let mut line = String::new();
    let mut size = None;
    let mut total = 0;
    loop {
        line.clear();
        let count = reader.read_line(&mut line).await?;
        if count == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "手机画面连接已关闭",
            ));
        }
        total += count;
        if total > 16384 {
            return Err(std::io::Error::other("画面响应头过长"));
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("Content-Length") {
                size = value.trim().parse::<usize>().ok();
            }
        }
        if line.trim().is_empty() {
            if let Some(length) = size {
                if !(1..=12 * 1024 * 1024).contains(&length) {
                    return Err(std::io::Error::other("画面长度无效"));
                }
                let mut frame = vec![0; length];
                reader.read_exact(&mut frame).await?;
                return Ok(frame);
            }
        }
    }
}

async fn ios_frame_relay(ctx: Arc<DaemonCtx>) -> Result<String, String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let key = random_hex(24)?;
    let url = format!("ws://127.0.0.1:{port}/screen?k={key}");
    let handler = move |ws: WebSocketUpgrade, uri: axum::http::Uri| {
        let key = key.clone();
        let ctx = ctx.clone();
        async move {
            let params: HashMap<String, String> =
                reqwest::Url::parse(&format!("http://localhost{uri}"))
                    .map(|u| u.query_pairs().into_owned().collect())
                    .unwrap_or_default();
            let Some(device) = params.get("device").cloned() else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            if params.get("k") != Some(&key) {
                return StatusCode::FORBIDDEN.into_response();
            }
            let resume = params.get("resume").is_some_and(|value| value == "1");
            ws.on_upgrade(move |mut socket| async move {
                let result = async {
                    #[cfg(target_os = "macos")]
                    let _usage = helper_usage::active(&device).await?;
                    let mut command = self_worker_cmd()?;
                    #[cfg(target_os = "macos")]
                    if resume {
                        command.env("XWX_DECK_RESUME_FRAME", "1");
                    } else {
                        call_self_workbench(&ctx, "startHelper", &device, None, None).await?;
                        ios_wake_if_locked(&device).await;
                    }
                    #[cfg(windows)]
                    {
                        let _ = resume;
                        let _ = &ctx;
                        command
                            .env("XWX_DECK_STOP_ON_STDIN_EOF", "1")
                            .stdin(Stdio::piped());
                    }
                    let mut child = command
                        .args([
                            "--workbench",
                            if cfg!(windows)
                                && params.get("codec").is_some_and(|v| v == "h264")
                            {
                                "h264"
                            } else {
                                "frames"
                            },
                            &device,
                        ])
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .spawn()?;
                    #[cfg(windows)]
                    let stdin = child.stdin.take();
                    let mut stderr = child.stderr.take();
                    let mut reader =
                        BufReader::new(child.stdout.take().ok_or("无法读取设备工具画面")?);
                    loop {
                        tokio::select! {
                            image = next_jpeg(&mut reader) => {
                                let data = match image {
                                    Ok(data) => data,
                                    Err(error) => {
                                        let mut reason = String::new();
                                        if let Some(err) = stderr.as_mut() {
                                            use tokio::io::AsyncReadExt;
                                            let _ = timeout(Duration::from_secs(2), err.read_to_string(&mut reason)).await;
                                        }
                                        let reason = reason.lines().map(str::trim).rfind(|l| !l.is_empty()).map(str::to_owned);
                                        return Err(reason.unwrap_or_else(|| error.to_string()).into());
                                    }
                                };
                                socket.send(Message::Binary(data.into())).await?;
                            }
                            msg = socket.recv() => if !matches!(msg, Some(Ok(Message::Ping(_) | Message::Pong(_)))) { break; }
                        }
                    }
                    #[cfg(windows)]
                    {
                        drop(stdin);
                        let _ = timeout(Duration::from_millis(1200), child.wait()).await;
                    }
                    Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
                }
                .await;
                if let Err(error) = result {
                    let _ = socket.send(Message::Text(error.to_string().into())).await;
                }
                let _ = socket.close().await;
                #[cfg(target_os = "macos")]
                if let Err(error) = call_self_workbench(&ctx, "stopIfIdle", &device, None, None).await {
                    eprintln!("关闭设备画面：{error}");
                }
            })
            .into_response()
        }
    };
    let router = Router::new().route("/screen", get(handler));
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(url)
}

async fn android_frame_relay(adb: Adb) -> Result<String, String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let key = random_hex(24)?;
    let url = format!("ws://127.0.0.1:{port}/screen?k={key}");
    let handler = move |ws: WebSocketUpgrade, uri: axum::http::Uri| {
        let adb = adb.clone();
        let key = key.clone();
        async move {
            let params: HashMap<String, String> =
                reqwest::Url::parse(&format!("http://localhost{uri}"))
                    .map(|url| url.query_pairs().into_owned().collect())
                    .unwrap_or_default();
            let Some(device) = params.get("device").cloned() else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            if params.get("k") != Some(&key) {
                return StatusCode::FORBIDDEN.into_response();
            }
            ws.on_upgrade(move |mut socket| async move {
                let result = async {
                    let mut cached_serial: Option<String> = None;
                    loop {
                        tokio::select! {
                            image = async {
                                let serial = match cached_serial.clone() {
                                    Some(s) => s,
                                    None => {
                                        let s = adb.online(&device).await?;
                                        let _ = adb.wake_and_unlock(&s).await;
                                        s
                                    }
                                };
                                match adb.frame(&serial).await {
                                    Ok(frame) => Ok((serial, frame)),
                                    Err(_) => {
                                        let refreshed = adb.online(&device).await?;
                                        let frame = adb.frame(&refreshed).await?;
                                        Ok::<(String, Vec<u8>), String>((refreshed, frame))
                                    }
                                }
                            } => {
                                let (serial, bytes) = image?;
                                cached_serial = Some(serial);
                                socket.send(Message::Binary(bytes.into())).await.map_err(|e| e.to_string())?;
                            }
                            msg = socket.recv() => {
                                if !matches!(msg, Some(Ok(Message::Ping(_) | Message::Pong(_)))) {
                                    break;
                                }
                            }
                        }
                    }
                    Ok::<(), String>(())
                }
                .await;
                if let Err(error) = result {
                    let _ = socket.send(Message::Text(error.into())).await;
                }
                let _ = socket.close().await;
            })
            .into_response()
        }
    };
    let router = Router::new().route("/screen", get(handler));
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(url)
}

async fn ensure_android_relay(ctx: &DaemonCtx, adb: &Adb) -> Result<String, String> {
    let mut state = ctx.state.lock().await;
    if state.android_relay.is_none() {
        state.android_relay = Some((android_frame_relay(adb.clone()).await?, adb.clone()));
    }
    Ok(state
        .android_relay
        .as_ref()
        .map(|(url, _)| url.clone())
        .unwrap_or_default())
}

async fn harmony_frame_relay(harmony: Harmony, root: PathBuf) -> Result<String, String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let key = random_hex(24)?;
    let url = format!("ws://127.0.0.1:{port}/screen?k={key}");
    let handler = move |ws: WebSocketUpgrade, uri: axum::http::Uri| {
        let harmony = harmony.clone();
        let root = root.clone();
        let key = key.clone();
        async move {
            let params: HashMap<String, String> =
                reqwest::Url::parse(&format!("http://localhost{uri}"))
                    .map(|url| url.query_pairs().into_owned().collect())
                    .unwrap_or_default();
            let Some(device) = params.get("device").cloned() else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            if params.get("k") != Some(&key) {
                return StatusCode::FORBIDDEN.into_response();
            }
            ws.on_upgrade(move |mut socket| async move {
                let result = async {
                    let mut cached_target: Option<String> = None;
                    loop {
                        tokio::select! {
                            image = async {
                                let target = match cached_target.clone() {
                                    Some(t) => t,
                                    None => {
                                        let t = harmony.online(&root, &device).await?;
                                        let _ = harmony.wake_and_unlock(&root, &t).await;
                                        t
                                    }
                                };
                                match harmony.frame(&root, &target).await {
                                    Ok(frame) => Ok((target, frame)),
                                    Err(_) => {
                                        let refreshed = harmony.online(&root, &device).await?;
                                        let frame = harmony.frame(&root, &refreshed).await?;
                                        Ok::<(String, Vec<u8>), String>((refreshed, frame))
                                    }
                                }
                            } => {
                                let (target, bytes) = image?;
                                cached_target = Some(target);
                                socket.send(Message::Binary(bytes.into())).await.map_err(|e| e.to_string())?;
                            }
                            msg = socket.recv() => {
                                if !matches!(msg, Some(Ok(Message::Ping(_) | Message::Pong(_)))) {
                                    break;
                                }
                            }
                        }
                    }
                    Ok::<(), String>(())
                }
                .await;
                if let Err(error) = result {
                    let _ = socket.send(Message::Text(error.into())).await;
                }
                let _ = socket.close().await;
            })
            .into_response()
        }
    };
    let router = Router::new().route("/screen", get(handler));
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(url)
}

async fn ensure_harmony_relay(ctx: &DaemonCtx) -> Result<String, String> {
    let mut state = ctx.state.lock().await;
    if state.harmony_relay.is_none() {
        state.harmony_relay =
            Some(harmony_frame_relay(ctx.harmony.clone(), ctx.root.clone()).await?);
    }
    Ok(state.harmony_relay.clone().unwrap_or_default())
}

async fn harmony_devices(ctx: &DaemonCtx) -> Result<Vec<Value>, String> {
    ctx.harmony.ensure_bridge(&ctx.root).await;
    ctx.harmony.devices(&ctx.root).await
}

async fn android_devices(ctx: &DaemonCtx) -> Result<Vec<Value>, String> {
    match ctx.android.installed(&ctx.root).await? {
        Some(adb) => ctx.android.devices(&ctx.root, &adb).await,
        None => android::remembered(&ctx.root),
    }
}

#[cfg(windows)]
async fn apple_phones(ctx: &Arc<DaemonCtx>) -> Result<Vec<Value>, String> {
    let phones: Vec<Value> =
        serde_json::from_value(call_self_workbench(ctx, "devices", "", None, None).await?)
            .map_err(|e| e.to_string())?;
    prepare_wireless(ctx, &phones).await;
    Ok(phones)
}

#[cfg(target_os = "macos")]
async fn device_hub_path() -> Option<PathBuf> {
    let developer = Command::new("/usr/bin/xcode-select")
        .arg("-p")
        .output()
        .await
        .ok()?;
    if !developer.status.success() {
        return None;
    }
    let developer = String::from_utf8(developer.stdout).ok()?;
    let hub = Path::new(developer.trim())
        .parent()?
        .join("Applications/DeviceHub.app");
    hub.is_dir().then_some(hub)
}

#[cfg(target_os = "macos")]
async fn apple_device_snapshot() -> Result<Value, String> {
    let out = timeout(
        Duration::from_secs(11),
        Command::new("/usr/bin/xcrun")
            .args([
                "devicectl",
                "list",
                "devices",
                "--json-output",
                "/dev/stdout",
                "--quiet",
                "--timeout",
                "10",
            ])
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| "读取 Apple 设备列表超时".to_owned())?
    .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
fn apple_pairing(data: &Value, device: &str) -> Option<bool> {
    data["result"]["devices"]
        .as_array()?
        .iter()
        .find_map(|row| {
            let matches_device = [
                row["hardwareProperties"]["udid"].as_str(),
                row["identifier"].as_str(),
            ]
            .into_iter()
            .flatten()
            .any(|id| id.eq_ignore_ascii_case(device));
            if !matches_device {
                return None;
            }
            match row["connectionProperties"]["pairingState"].as_str()? {
                "paired" => Some(true),
                "unpaired" => Some(false),
                _ => None,
            }
        })
}

#[cfg(target_os = "macos")]
async fn remove_apple_device(ctx: &DaemonCtx, device: &str) -> Result<Option<String>, String> {
    if device.is_empty()
        || !device
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return Err("设备标识无效".into());
    }
    let worker_error = match timeout(
        Duration::from_secs(8),
        call_self_workbench(ctx, "removeDevice", device, None, None),
    )
    .await
    {
        Ok(Ok(_)) => None,
        Ok(Err(error)) => Some(error),
        Err(_) => Some("等待手机助手清理超时".into()),
    };
    let mut unpair_error = None;
    if let Ok(snapshot) = apple_device_snapshot().await {
        if apple_pairing(&snapshot, device) == Some(true) {
            let out = timeout(
                Duration::from_secs(10),
                Command::new("/usr/bin/xcrun")
                    .args([
                        "devicectl",
                        "manage",
                        "unpair",
                        "--device",
                        device,
                        "--quiet",
                        "--timeout",
                        "8",
                    ])
                    .kill_on_drop(true)
                    .output(),
            )
            .await;
            match out {
                Ok(Ok(out)) if out.status.success() => {}
                Ok(Ok(out)) => {
                    unpair_error = Some(format!(
                        "取消配对失败：{}",
                        String::from_utf8_lossy(&out.stderr).trim()
                    ))
                }
                Ok(Err(e)) => unpair_error = Some(format!("取消配对失败：{e}")),
                Err(_) => unpair_error = Some("取消配对失败：系统取消配对超时".into()),
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let address = Path::new(&home)
            .join(".xwxdeck/ios-wifi")
            .join(format!("{device}.ip"));
        match tokio::fs::remove_file(address).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Ok(Some(format!("清理无线地址失败：{error}"))),
        }
    }
    if let Some(err) = unpair_error {
        return Err(err);
    }
    Ok(worker_error.map(|error| format!("已移除设备，手机助手清理未确认：{error}")))
}

#[cfg(target_os = "macos")]
async fn apple_phones(ctx: &Arc<DaemonCtx>) -> Result<Vec<Value>, String> {
    let data = apple_device_snapshot().await?;
    let mut phones = apple_rows(&data)?;
    if let Some(home) = std::env::var_os("HOME") {
        append_remembered_phones(
            &mut phones,
            &data,
            &Path::new(&home).join(".xwxdeck/ios-wifi"),
        )?;
    }
    prepare_wireless(ctx, &phones).await;
    Ok(phones)
}

async fn prepare_wireless(ctx: &Arc<DaemonCtx>, phones: &[Value]) {
    let mut state = ctx.state.lock().await;
    let wired: Vec<_> = phones
        .iter()
        .filter(|p| {
            p["connection"] == "usb"
                && !matches!(
                    p["setup"].as_str(),
                    Some("trust" | "usb_trust" | "unlock" | "passcode")
                )
                && p["state"] != "offline"
        })
        .filter_map(|p| p["id"].as_str())
        .collect();
    state
        .wifi_attempts
        .retain(|id, _| wired.contains(&id.as_str()));
    state
        .wifi_preparations
        .retain(|_, task| !task.is_finished());
    for id in wired {
        if let Some(last) = state.wifi_attempts.get(id) {
            if last.is_none_or(|failure| failure.elapsed() < Duration::from_secs(60)) {
                continue;
            }
        }
        state.wifi_attempts.insert(id.to_owned(), None);
        let ctx_bg = ctx.clone();
        let id = id.to_owned();
        let key = id.clone();
        let task = tokio::spawn(async move {
            let error = match timeout(
                Duration::from_secs(50),
                call_self_workbench(&ctx_bg, "enableWireless", &id, None, None),
            )
            .await
            {
                Ok(Ok(_)) => return,
                Ok(Err(error)) => error,
                Err(_) => "等待设备开启无线连接超时".to_owned(),
            };
            if let Some(attempt) = ctx_bg.state.lock().await.wifi_attempts.get_mut(&id) {
                *attempt = Some(std::time::Instant::now());
            }
            eprintln!("苹果无线连接：{error}");
            log_row(
                &ctx_bg.journal,
                "wirelessSetupFailed",
                json!({"device":id,"error":error}),
            );
            emit_event(&ctx_bg, json!({"kind":"setup","line":error}));
        });
        state.wifi_preparations.insert(key, task.abort_handle());
    }
}

#[cfg(any(target_os = "macos", test))]
fn append_remembered_phones(
    phones: &mut Vec<Value>,
    system: &Value,
    dir: &Path,
) -> Result<(), String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().is_none_or(|ext| ext != "ip") {
            continue;
        }
        let mut expires_at = 0u64;
        if let Ok(meta) = std::fs::metadata(&path) {
            if let Ok(modified) = meta.modified() {
                if modified
                    .elapsed()
                    .ok()
                    .is_some_and(|age| age >= Duration::from_secs(24 * 60 * 60))
                {
                    let _ = std::fs::remove_file(&path);
                    continue;
                }
                if let Ok(since_epoch) = modified.duration_since(std::time::UNIX_EPOCH) {
                    expires_at = since_epoch.as_secs().saturating_add(24 * 60 * 60);
                }
            }
        }
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if phones.iter().any(|p| p["id"] == id) {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(ip) = raw.trim().parse::<std::net::IpAddr>() else {
            continue;
        };
        let cached = system["result"]["devices"]
            .as_array()
            .and_then(|list| list.iter().find(|d| d["hardwareProperties"]["udid"] == id))
            .unwrap_or(&Value::Null);
        let mut row = json!({
            "id":id, "platform":"ios", "name":cached["deviceProperties"]["name"].as_str().unwrap_or(id),
            "model":cached["hardwareProperties"]["marketingName"],
            "productType":cached["hardwareProperties"]["productType"],
            "os":cached["deviceProperties"]["osVersionNumber"],
            "connection":"wifi", "endpoint":ip.to_string(), "state":"offline", "setup":""
        });
        if expires_at > 0 {
            row["wirelessExpiresAt"] = json!(expires_at);
        }
        phones.push(row);
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
fn apple_rows(data: &Value) -> Result<Vec<Value>, String> {
    let devices = data["result"]["devices"]
        .as_array()
        .ok_or("系统未返回设备列表")?;
    Ok(devices
        .iter()
        .filter_map(|d| {
            let hw = &d["hardwareProperties"];
            let props = &d["deviceProperties"];
            let link = &d["connectionProperties"];
            let connection = match link["transportType"].as_str() {
                Some("wired") => "usb",
                Some("localNetwork" | "wireless")
                    if link["pairingState"] == "paired" && link["tunnelState"] != "unavailable" =>
                {
                    "wifi"
                }
                _ => return None,
            };
            if !matches!(hw["deviceType"].as_str(), Some("iPhone" | "iPad")) {
                return None;
            }
            let id = hw["udid"].as_str().or_else(|| d["identifier"].as_str())?;
            let setup = if link["pairingState"] != "paired" {
                "trust"
            } else if props["developerModeStatus"] == "disabled" {
                "developer_mode"
            } else {
                ""
            };
            Some(json!({
                "id": id,
                "platform": "ios",
                "name": props["name"].as_str().unwrap_or("Apple 设备"),
                "model": hw["marketingName"],
                "productType": hw["productType"],
                "os": props["osVersionNumber"],
                "connection": connection,
                "state": if setup.is_empty() { "online" } else { "needs_setup" },
                "setup": setup,
                "detail": "",
                "line": "",
                "status": "",
                "companion": false,
            }))
        })
        .collect())
}

#[cfg(any(target_os = "macos", test))]
fn usbmux_device_id(xml: &str, target_udid: &str) -> Option<u64> {
    use quick_xml::{events::Event, Reader};
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut depth = 0usize;
    let mut current_key = String::new();
    let mut reading_tag = "";
    let mut dev_id: Option<u64> = None;
    let mut conn_type = String::new();
    let mut serial = String::new();
    let mut entry_depth: Option<usize> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                depth += 1;
                match e.name().as_ref() {
                    b"dict" => {
                        if depth == 4 {
                            entry_depth = Some(depth);
                            dev_id = None;
                            conn_type.clear();
                            serial.clear();
                        }
                    }
                    b"key" => reading_tag = "key",
                    b"string" => reading_tag = "string",
                    b"integer" => reading_tag = "integer",
                    _ => reading_tag = "",
                }
            }
            Ok(Event::Text(t)) => {
                let val = String::from_utf8_lossy(t.as_ref());
                match reading_tag {
                    "key" => current_key = val.into_owned(),
                    "integer"
                        if entry_depth.is_some()
                            && current_key == "DeviceID"
                            && dev_id.is_none() =>
                    {
                        dev_id = val.trim().parse::<u64>().ok();
                    }
                    "string" if entry_depth.is_some() => match current_key.as_str() {
                        "ConnectionType" => conn_type = val.trim().to_owned(),
                        "SerialNumber" => serial = val.trim().to_owned(),
                        _ => {}
                    },
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                if e.name().as_ref() == b"dict" && entry_depth == Some(depth) {
                    if conn_type == "USB" && serial.eq_ignore_ascii_case(target_udid) {
                        return dev_id;
                    }
                    entry_depth = None;
                }
                reading_tag = "";
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    None
}

#[cfg(target_os = "macos")]
async fn usbmux_exchange(plist_body: &str) -> Result<(tokio::net::UnixStream, String), String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::UnixStream::connect("/var/run/usbmuxd")
        .await
        .map_err(|e| e.to_string())?;
    let bytes = plist_body.as_bytes();
    for field in [16 + bytes.len() as u32, 1, 8, 1] {
        stream
            .write_all(&field.to_le_bytes())
            .await
            .map_err(|e| e.to_string())?;
    }
    stream.write_all(bytes).await.map_err(|e| e.to_string())?;
    let mut header = [0u8; 16];
    stream
        .read_exact(&mut header)
        .await
        .map_err(|e| e.to_string())?;
    let size = u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
    if !(16..=1_048_576).contains(&size) {
        return Err("usbmuxd 响应长度异常".into());
    }
    let mut payload = vec![0u8; size - 16];
    stream
        .read_exact(&mut payload)
        .await
        .map_err(|e| e.to_string())?;
    Ok((stream, String::from_utf8_lossy(&payload).into_owned()))
}

#[cfg(target_os = "macos")]
async fn ios_wda_request(dev_id: u64, method: &str, path: &str, body: &str) -> Option<Value> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let port_be = 18101u16.to_be();
    let connect_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\
<plist version=\"1.0\"><dict>\
<key>ClientVersionString</key><string>XwX Deck</string>\
<key>DeviceID</key><integer>{dev_id}</integer>\
<key>MessageType</key><string>Connect</string>\
<key>PortNumber</key><integer>{port_be}</integer>\
<key>ProgName</key><string>XwX Deck</string>\
<key>kLibUSBMuxVersion</key><integer>3</integer>\
</dict></plist>"
    );
    let (stream, reply) = usbmux_exchange(&connect_xml).await.ok()?;
    if !reply.contains("<key>Number</key>") || !reply.contains("<integer>0</integer>") {
        return None;
    }
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let mut reader = BufReader::new(stream);
    reader.get_mut().write_all(req.as_bytes()).await.ok()?;
    let mut line = String::new();
    let mut content_len: Option<usize> = None;
    loop {
        line.clear();
        let n = reader.read_line(&mut line).await.ok()?;
        if n == 0 {
            return None;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse::<usize>().ok();
            }
        }
        if line.trim().is_empty() {
            break;
        }
    }
    let len = content_len.filter(|l| *l <= 4 * 1024 * 1024)?;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).await.ok()?;
    serde_json::from_slice(&buf).ok()
}

#[cfg(target_os = "macos")]
async fn ios_wake_if_locked(device: &str) {
    let list_xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\
<plist version=\"1.0\"><dict>\
<key>ClientVersionString</key><string>XwX Deck</string>\
<key>MessageType</key><string>ListDevices</string>\
<key>ProgName</key><string>XwX Deck</string>\
<key>kLibUSBMuxVersion</key><integer>3</integer>\
</dict></plist>";
    let _ = timeout(Duration::from_secs(6), async {
        let Ok((_, xml)) = usbmux_exchange(list_xml).await else {
            return;
        };
        let Some(dev_id) = usbmux_device_id(&xml, device) else {
            return;
        };
        if let Some(locked) = ios_wda_request(dev_id, "GET", "/wda/locked", "").await {
            if locked["value"] == true {
                let _ = ios_wda_request(dev_id, "POST", "/wda/unlock", "{}").await;
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
    })
    .await;
}

// ---------- RPC Dispatch ----------

async fn dispatch_rpc(
    ctx: Arc<DaemonCtx>,
    op: &str,
    data: &Value,
    req_base_ipa: Option<&str>,
) -> Result<Value, String> {
    if let Some(path) = req_base_ipa.map(str::trim).filter(|s| !s.is_empty()) {
        *ctx.base_ipa_path.write().await = Some(PathBuf::from(path));
    }
    let root = &ctx.root;
    let journal = &ctx.journal;
    let mcp = json!({"command": ctx.mcp_command});
    match op {
        "start" | "restart" => {
            if data["platform"] == "harmony" {
                emit_event(
                    &ctx,
                    json!({"kind": "setup", "line": "正在连接鸿蒙调试服务"}),
                );
                ctx.harmony.ensure_bridge(root).await;
                let mut phones = ctx.harmony.devices(root).await?;
                let relay = ensure_harmony_relay(&ctx).await?;
                let mut relays = json!({"harmony": relay});
                match ctx.android.installed(root).await {
                    Ok(Some(adb)) => {
                        phones.extend(ctx.android.devices(root, &adb).await.unwrap_or_default());
                        if let Ok(android_relay) = ensure_android_relay(&ctx, &adb).await {
                            relays["android"] = json!(android_relay);
                        }
                    }
                    _ => {
                        phones.extend(android::remembered(root).unwrap_or_default());
                        let should_spawn = {
                            let mut st = ctx.state.lock().await;
                            if st.android_bg_prepare {
                                false
                            } else {
                                st.android_bg_prepare = true;
                                true
                            }
                        };
                        if should_spawn {
                            let ctx_bg = ctx.clone();
                            tokio::spawn(async move {
                                if let Ok(adb) = ctx_bg.android.prepare(&ctx_bg.root).await {
                                    let _ = ensure_android_relay(&ctx_bg, &adb).await;
                                } else {
                                    ctx_bg.state.lock().await.android_bg_prepare = false;
                                }
                            });
                        }
                    }
                }
                phones.extend(apple_phones(&ctx).await.unwrap_or_default());
                return Ok(
                    json!({"relay": relay, "relays": relays, "devices": phones, "mcp": mcp}),
                );
            }
            if data["platform"] == "android" {
                emit_event(
                    &ctx,
                    json!({"kind": "setup", "line": "正在准备 Android 调试工具"}),
                );
                let adb = ctx.android.prepare(root).await?;
                let mut phones = ctx.android.devices(root, &adb).await?;
                phones.extend(harmony_devices(&ctx).await.unwrap_or_default());
                phones.extend(apple_phones(&ctx).await.unwrap_or_default());
                let relay = ensure_android_relay(&ctx, &adb).await?;
                return Ok(
                    json!({"relay": relay, "relays": {"android": relay}, "devices": phones, "mcp": mcp}),
                );
            }
            let mut phones = apple_phones(&ctx).await?;
            phones.extend(android_devices(&ctx).await.unwrap_or_default());
            phones.extend(harmony_devices(&ctx).await.unwrap_or_default());
            emit_event(
                &ctx,
                json!({"kind": "setup", "line": "正在准备真机控制工具"}),
            );
            let mut state = ctx.state.lock().await;
            if state.ios_frames.is_none() {
                state.ios_frames = Some(ios_frame_relay(ctx.clone()).await?);
            }
            let relay = state.ios_frames.clone();
            drop(state);
            #[cfg(target_os = "macos")]
            let device_hub_available = device_hub_path().await.is_some();
            #[cfg(not(target_os = "macos"))]
            let device_hub_available = false;
            Ok(
                json!({"relay": relay, "relays": {"ios": relay}, "devices": phones, "mcp": mcp, "deviceHubAvailable": device_hub_available}),
            )
        }
        "pairAndroid" => {
            emit_event(&ctx, json!({"kind": "setup", "line": "正在配对无线调试"}));
            let adb = ctx.android.prepare(root).await?;
            let host = adb
                .pair(&text(data, "address"), &text(data, "code"))
                .await?;
            log_row(journal, "androidPaired", json!({"host": host}));
            Ok(json!({"host": host}))
        }
        "pairAndroidQrStart" => {
            let (pairing, image) = ctx.android.qr_start(root).await?;
            log_row(journal, "androidQrIssued", json!({"pairing": pairing}));
            Ok(json!({
                "pairing": pairing,
                "image": format!("data:image/png;base64,{}", STANDARD.encode(image)),
            }))
        }
        "connectAndroid" | "pairAndroidQrWait" | "androidUsbToWifi" => {
            let waiting = op == "pairAndroidQrWait";
            emit_event(
                &ctx,
                json!({"kind": "setup", "line": if waiting { "等待手机扫码" } else { "正在连接无线设备" }}),
            );
            let adb = ctx.android.prepare(root).await?;
            let (id, mut phones) = match op {
                "pairAndroidQrWait" => ctx.android.qr_wait(root, &text(data, "pairing")).await?,
                "androidUsbToWifi" => ctx.android.usb_to_wifi(root, &text(data, "device")).await?,
                _ => {
                    ctx.android
                        .connect_wireless(root, &adb, &text(data, "address"))
                        .await?
                }
            };
            phones.extend(harmony_devices(&ctx).await.unwrap_or_default());
            phones.extend(apple_phones(&ctx).await.unwrap_or_default());
            let relay = ensure_android_relay(&ctx, &adb).await?;
            log_row(journal, "androidWirelessConnected", json!({"device": id}));
            Ok(
                json!({"id": id, "devices": phones, "relay": relay, "relays": {"android": relay}, "mcp": mcp}),
            )
        }
        "connectHarmony" | "harmonyUsbToWifi" => {
            emit_event(
                &ctx,
                json!({"kind": "setup", "line": if op == "harmonyUsbToWifi" { "正在切换为鸿蒙无线调试" } else { "正在连接鸿蒙无线设备" }}),
            );
            ctx.harmony.ensure_bridge(root).await;
            let (id, mut phones) = if op == "harmonyUsbToWifi" {
                ctx.harmony.usb_to_wifi(root, &text(data, "device")).await?
            } else {
                ctx.harmony
                    .connect_wireless(root, &text(data, "address"))
                    .await?
            };
            phones.extend(android_devices(&ctx).await.unwrap_or_default());
            phones.extend(apple_phones(&ctx).await.unwrap_or_default());
            let relay = ensure_harmony_relay(&ctx).await?;
            log_row(journal, "harmonyWirelessConnected", json!({"device": id}));
            Ok(
                json!({"id": id, "devices": phones, "relay": relay, "relays": {"harmony": relay}, "mcp": mcp}),
            )
        }
        "retryHarmonyAuth" => {
            ctx.harmony.ensure_bridge(root).await;
            let mut phones = ctx.harmony.retry_auth(root, &text(data, "device")).await?;
            phones.extend(android_devices(&ctx).await.unwrap_or_default());
            phones.extend(apple_phones(&ctx).await.unwrap_or_default());
            Ok(json!({"devices": phones}))
        }
        "iosAction" | "androidAction" | "harmonyAction" => {
            let platform_op = op;
            let device = text(data, "device");
            let op_name = text(data, "op");
            let mut action = json!({"kind": op_name, "source": data["source"]});
            if matches!(op_name.as_str(), "tap" | "hold" | "swipe" | "drag" | "zoom") {
                action["relativeFrom"] = json!({"x": data["x"], "y": data["y"]});
                if op_name == "swipe" || op_name == "drag" {
                    action["relativeTo"] = json!({"x": data["endX"], "y": data["endY"]});
                }
                if op_name == "zoom" {
                    action["scale"] = data["scale"].clone();
                }
                if op_name == "drag" {
                    action["holdMs"] = data["holdMs"].clone();
                }
                if let Some(seconds) = data["duration"].as_f64() {
                    action["durationMs"] = json!((seconds * 1000.0).round() as u64);
                }
            } else if op_name == "input" {
                let input = data["text"].as_str().unwrap_or_default();
                let submit = data["submit"] == true;
                let content = if submit {
                    input.strip_suffix('\n').unwrap_or(input)
                } else {
                    input
                };
                action["submit"] = json!(submit);
                action["characterCount"] = json!(content.chars().count());
            }
            if let Some(step) = data.get("step") {
                action["step"] = step.clone();
                action["totalSteps"] = data["totalSteps"].clone();
            }
            let mut payload = data.clone();
            payload["action"] = action.clone();
            let receipt = if platform_op == "androidAction" {
                let cached = ctx
                    .state
                    .lock()
                    .await
                    .android_relay
                    .as_ref()
                    .map(|(_, adb)| adb.clone());
                let result = async {
                    let adb = match cached {
                        Some(adb) => adb,
                        None => ctx.android.prepare(root).await?,
                    };
                    let serial = adb.online(&device).await?;
                    adb.action(&serial, &payload, &mut action).await
                }
                .await;
                if result.is_ok() {
                    ctx.android.touch_device(root, &device).await;
                }
                json!({"device": device, "action": action, "ok": result.is_ok(), "error": result.err()})
            } else if platform_op == "harmonyAction" {
                ctx.harmony.ensure_bridge(root).await;
                let result = async {
                    let target = ctx.harmony.online(root, &device).await?;
                    ctx.harmony
                        .action(root, &target, &payload, &mut action)
                        .await
                }
                .await;
                if result.is_ok() {
                    ctx.harmony.touch_device(root, &device).await;
                }
                json!({"device": device, "action": action, "ok": result.is_ok(), "error": result.err()})
            } else {
                #[cfg(target_os = "macos")]
                ios_wake_if_locked(&device).await;
                call_self_workbench(&ctx, "iosAction", &device, Some(&payload), req_base_ipa)
                    .await
                    .unwrap_or_else(|error| {
                        json!({"device": device, "action": action, "ok": false, "error": error})
                    })
            };
            log_row(journal, "actionFinished", receipt.clone());
            Ok(receipt)
        }
        "usbDevices" => apple_phones(&ctx).await.map(|phones| json!(phones)),
        #[cfg(target_os = "macos")]
        "deviceHubAvailable" => Ok(json!(device_hub_path().await.is_some())),
        #[cfg(target_os = "macos")]
        "deviceHubPath" => Ok(json!(device_hub_path().await)),
        #[cfg(target_os = "macos")]
        "legacyIosWdaStatus" => timeout(
            Duration::from_secs(12),
            call_self_workbench(&ctx, op, &text(data, "device"), None, req_base_ipa),
        )
        .await
        .map_err(|_| "检查旧版 iOS 调试方式超时。".to_owned())?,
        "devices" => {
            let (android_res, harmony_res, ios_res) = tokio::join!(
                android_devices(&ctx),
                harmony_devices(&ctx),
                apple_phones(&ctx),
            );
            if data["platform"] == "harmony" {
                let mut phones = harmony_res?;
                phones.extend(android_res.unwrap_or_default());
                phones.extend(ios_res.unwrap_or_default());
                Ok(json!(phones))
            } else if data["platform"] == "android" {
                let mut phones = android_res?;
                phones.extend(harmony_res.unwrap_or_default());
                phones.extend(ios_res.unwrap_or_default());
                Ok(json!(phones))
            } else {
                let mut phones = ios_res?;
                phones.extend(android_res.unwrap_or_default());
                phones.extend(harmony_res.unwrap_or_default());
                Ok(json!(phones))
            }
        }
        "removeDevice" => {
            let device = text(data, "device");
            if device.starts_with("harmony:") || data["platform"] == "harmony" {
                let mut phones = ctx.harmony.remove_device(root, &device).await?;
                phones.extend(android_devices(&ctx).await.unwrap_or_default());
                phones.extend(apple_phones(&ctx).await.unwrap_or_default());
                log_row(
                    journal,
                    "deviceRemoved",
                    json!({"device": device, "platform": "harmony"}),
                );
                return Ok(json!({"devices": phones}));
            }
            if device.starts_with("android:") || data["platform"] == "android" {
                let mut phones = ctx.android.remove_device(root, &device).await?;
                phones.extend(harmony_devices(&ctx).await.unwrap_or_default());
                phones.extend(apple_phones(&ctx).await.unwrap_or_default());
                log_row(
                    journal,
                    "deviceRemoved",
                    json!({"device": device, "platform": "android"}),
                );
                return Ok(json!({"devices": phones}));
            }
            {
                if let Ok(mut current) = journal.lock() {
                    if current.as_ref().is_some_and(|s| s.device == device) {
                        current.take();
                    }
                }
                let mut state = ctx.state.lock().await;
                if let Some(task) = state.wifi_preparations.remove(&device) {
                    task.abort();
                }
                state.wifi_attempts.insert(device.clone(), None);
            }
            #[cfg(target_os = "macos")]
            {
                let warning = remove_apple_device(&ctx, &device).await?;
                log_row(
                    journal,
                    "deviceRemoved",
                    json!({"device": device, "platform": "ios", "warning": warning}),
                );
                Ok(json!({"warning": warning}))
            }
            #[cfg(windows)]
            {
                call_self_workbench(&ctx, "removeDevice", &device, None, req_base_ipa).await?;
                log_row(
                    journal,
                    "deviceRemoved",
                    json!({"device": device, "platform": "ios"}),
                );
                let mut phones = apple_phones(&ctx).await?;
                phones.extend(android_devices(&ctx).await.unwrap_or_default());
                phones.extend(harmony_devices(&ctx).await.unwrap_or_default());
                Ok(json!({"devices": phones}))
            }
        }
        "connect" => {
            let id = random_hex(8)?;
            let device = text(data, "device");
            if device.starts_with("android:") || data["platform"] == "android" {
                ctx.android.touch_device(root, &device).await;
            } else if device.starts_with("harmony:") || data["platform"] == "harmony" {
                ctx.harmony.touch_device(root, &device).await;
            }
            let mut session = Session {
                device,
                #[cfg(target_os = "macos")]
                helper: if data["platform"] == "ios" {
                    Some(
                        helper_usage::active(&text(data, "device"))
                            .await
                            .map_err(|e| e.to_string())?,
                    )
                } else {
                    None
                },
                id: id.clone(),
                journal: open_journal(root, &id)?,
                sequence: 0,
                recording_id: None,
            };
            session.log("connected", data.clone())?;
            *journal.lock().map_err(|e| e.to_string())? = Some(session);
            Ok(json!({"session": id}))
        }
        "disconnect" => {
            let previous = {
                let mut current = journal.lock().map_err(|e| e.to_string())?;
                if let Some(id) = data["session"].as_str() {
                    if current.as_ref().is_none_or(|s| s.id != id) {
                        return Ok(Value::Null);
                    }
                }
                current.take()
            };
            if let Some(mut session) = previous {
                let logged = session.log("disconnected", json!({}));
                #[cfg(target_os = "macos")]
                if session.helper.take().is_some() {
                    call_self_workbench(&ctx, "stopIfIdle", &session.device, None, None).await?;
                }
                logged?;
            }
            Ok(Value::Null)
        }
        "log" => Ok(
            log_row(journal, &text(data, "event"), data["details"].clone()).unwrap_or(Value::Null),
        ),
        "recording" => {
            let mut guard = journal.lock().map_err(|e| e.to_string())?;
            let s = guard.as_mut().ok_or("请先连接设备")?;
            let start = data["start"] == true;
            if start {
                s.recording_id = Some(s.sequence + 1);
            }
            let row = s.log(
                if start {
                    "recordingStarted"
                } else {
                    "recordingStopped"
                },
                json!({}),
            )?;
            if !start {
                s.recording_id = None;
            }
            Ok(row)
        }
        "clientTask" => {
            let device = text(data, "device");
            #[cfg(target_os = "macos")]
            if !device.starts_with("android:") && !device.starts_with("harmony:") {
                return call_self_workbench(&ctx, op, &device, None, req_base_ipa).await;
            }
            device_activity::current(&device).map(|task| json!(task))
        }
        "answerAgent" => {
            let device = text(data, "device");
            #[cfg(target_os = "macos")]
            if !device.starts_with("android:") && !device.starts_with("harmony:") {
                call_self_workbench(&ctx, op, &device, Some(data), req_base_ipa).await?;
                log_row(
                    journal,
                    "agentAnswered",
                    json!({"device": data["device"], "approved": data["approved"], "note": data["note"]}),
                );
                return Ok(Value::Null);
            }
            device_activity::answer(
                &device,
                &text(data, "id"),
                data["approved"] == true,
                &text(data, "note"),
            )?;
            log_row(
                journal,
                "agentAnswered",
                json!({"device": data["device"], "approved": data["approved"], "note": data["note"]}),
            );
            Ok(Value::Null)
        }
        "stopAgent" if data["generation"].is_string() => {
            let device = text(data, "device");
            #[cfg(target_os = "macos")]
            if !device.starts_with("android:") && !device.starts_with("harmony:") {
                call_self_workbench(&ctx, op, &device, Some(data), req_base_ipa).await?;
                log_row(journal, "agentStopped", json!({"device": data["device"]}));
                return Ok(Value::Null);
            }
            device_activity::stop(&device, &text(data, "generation")).await?;
            log_row(journal, "agentStopped", json!({"device": data["device"]}));
            Ok(Value::Null)
        }
        "iosSigningStatus" => Ok(ios_signing::status_json()),
        "saveIosSigningConfig" => ios_signing::save_config(data),
        "prepareIosHelper" => {
            let device = text(data, "device");
            let name = data.get("name").and_then(Value::as_str);
            let prepared = resolve_ios_helper(&ctx, &device, name, req_base_ipa).await?;
            serde_json::to_value(prepared).map_err(|e| e.to_string())
        }
        #[cfg(target_os = "macos")]
        "requestUsbTrust" | "startHelper" | "restartHelper" | "iosSetup" | "pairDevice"
        | "installHelper" => {
            let device = text(data, "device");
            let install_meta = if op == "installHelper" {
                let mut meta = serde_json::Map::new();
                let mut name = data
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                if name.is_none() {
                    if let Ok(phones) = apple_phones(&ctx).await {
                        name = phones
                            .iter()
                            .find(|p| p["id"] == device)
                            .and_then(|p| p["name"].as_str())
                            .map(str::to_owned);
                    }
                }
                if let Some(n) = name {
                    meta.insert("name".into(), json!(n));
                }
                if let Some(ipa_path) = data
                    .get("ipaPath")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    meta.insert("ipaPath".into(), json!(ipa_path));
                }
                (!meta.is_empty()).then_some(Value::Object(meta))
            } else {
                None
            };
            if op == "iosSetup" {
                let phones = apple_phones(&ctx).await?;
                if phones
                    .iter()
                    .any(|p| p["id"] == device && p["setup"] == "trust")
                {
                    return Ok(json!("usb_trust"));
                }
            }
            let pending =
                call_self_workbench(&ctx, op, &device, install_meta.as_ref(), req_base_ipa);
            if op == "requestUsbTrust" {
                timeout(Duration::from_secs(30), pending)
                    .await
                    .map_err(|_| "等待手机确认超时，请解锁后重试。".to_owned())?
            } else {
                let res = pending.await;
                if res.is_ok() && matches!(op, "startHelper" | "restartHelper") {
                    ios_wake_if_locked(&device).await;
                }
                res
            }
        }
        #[cfg(windows)]
        "mountLocalDiskImage" => {
            let folder = data
                .get("folder")
                .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                .ok_or("请选择映像文件夹")?;
            call_self_workbench(&ctx, op, &text(data, "device"), Some(folder), req_base_ipa).await
        }
        #[cfg(windows)]
        "installHelper" => {
            let device = text(data, "device");
            let mut meta = serde_json::Map::new();
            let mut name = data
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            if name.is_none() {
                if let Ok(phones) = apple_phones(&ctx).await {
                    name = phones
                        .iter()
                        .find(|p| p["id"] == device)
                        .and_then(|p| p["name"].as_str())
                        .map(str::to_owned);
                }
            }
            if let Some(n) = name {
                meta.insert("name".into(), json!(n));
            }
            if let Some(ipa_path) = data
                .get("ipaPath")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                meta.insert("ipaPath".into(), json!(ipa_path));
            }
            let install_meta = (!meta.is_empty()).then_some(Value::Object(meta));
            call_self_workbench(&ctx, op, &device, install_meta.as_ref(), req_base_ipa).await
        }
        #[cfg(windows)]
        "requestUsbTrust" | "pairDevice" | "iosSetup" | "mountDiskImage" | "startHelper"
        | "restartHelper" => {
            call_self_workbench(&ctx, op, &text(data, "device"), None, req_base_ipa).await
        }
        "displayMetrics" => {
            let device = text(data, "device");
            if device.starts_with("harmony:") || data["platform"] == "harmony" {
                let Ok(target) = ctx.harmony.online(root, &device).await else {
                    return Ok(Value::Null);
                };
                return Ok(match ctx.harmony.display_metrics(root, &target).await {
                    Some(metrics) => json!(metrics),
                    None => Value::Null,
                });
            }
            if !(device.starts_with("android:") || data["platform"] == "android") {
                return Ok(Value::Null);
            }
            let cached = ctx
                .state
                .lock()
                .await
                .android_relay
                .as_ref()
                .map(|(_, adb)| adb.clone());
            let adb = match cached {
                Some(adb) => adb,
                None => match ctx.android.installed(root).await? {
                    Some(adb) => adb,
                    None => return Ok(Value::Null),
                },
            };
            let Ok(serial) = adb.online(&device).await else {
                return Ok(Value::Null);
            };
            Ok(match adb.display_metrics(&serial).await {
                Some(metrics) => json!(metrics),
                None => Value::Null,
            })
        }
        _ => Err(format!("未知设备操作：{op}")),
    }
}

fn check_auth(headers: &HeaderMap, expected: &str) -> bool {
    let Some(val) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    val.strip_prefix("Bearer ")
        .is_some_and(|tok| tok == expected)
}

async fn handle_health() -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "toolId": "device-console",
        "version": env!("CARGO_PKG_VERSION"),
        "protocolVersion": 1,
    }))
}

async fn handle_rpc(
    State(ctx): State<Arc<DaemonCtx>>,
    headers: HeaderMap,
    Json(req): Json<RpcRequest>,
) -> impl IntoResponse {
    if !check_auth(&headers, &ctx.token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"ok": false, "error": "unauthorized"})),
        );
    }
    match dispatch_rpc(ctx, &req.op, &req.data, req.base_ipa_path.as_deref()).await {
        Ok(result) => (StatusCode::OK, Json(json!({"ok": true, "result": result}))),
        Err(error) => (StatusCode::OK, Json(json!({"ok": false, "error": error}))),
    }
}

async fn handle_events(State(ctx): State<Arc<DaemonCtx>>, headers: HeaderMap) -> impl IntoResponse {
    if !check_auth(&headers, &ctx.token) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let mut rx = ctx.events.subscribe();
    let stream = async_stream::stream! {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    if let Ok(payload) = serde_json::to_string(&event) {
                        yield Ok::<SseEvent, Infallible>(SseEvent::default().data(payload));
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    };
    Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response()
}

pub async fn run_android_mcp(root: PathBuf, device: &str) -> Result<(), String> {
    crate::android_mcp::serve(root, device).await
}

pub async fn run_harmony_mcp(root: PathBuf, device: &str) -> Result<(), String> {
    crate::harmony_mcp::serve(root, device).await
}

pub async fn run_android_wireless(root: PathBuf, args: &[String]) -> Result<String, String> {
    let android = Android::default();
    let (id, _) = match args {
        [mode] if mode == "qr" => android.pair_qr(&root).await?,
        [mode, serial] if mode == "from-usb" => android.usb_to_wifi(&root, serial).await?,
        _ => {
            return Err(
                "用法：--android-wireless qr 或 --android-wireless from-usb SERIAL".to_owned(),
            );
        }
    };
    Ok(id)
}

pub async fn run_ios_signer_server(
    addr: &str,
    fallback_ipa: Option<PathBuf>,
) -> Result<(), String> {
    ios_signing::serve_signer_server(addr, fallback_ipa).await
}

pub async fn run_ios_auto_sign(
    udid: &str,
    name: Option<&str>,
    fallback_ipa: Option<&Path>,
    output: Option<&Path>,
) -> Result<String, String> {
    let prepared = ios_signing::prepare_ipa_for_device(udid, name, fallback_ipa).await?;
    if let Some(dest) = output {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(&prepared.path, dest).map_err(|e| e.to_string())?;
    }
    serde_json::to_string_pretty(&prepared).map_err(|e| e.to_string())
}

/// Entrypoint for `xwx-device --console-daemon`.
pub async fn serve() -> crate::Result<()> {
    let mut stdin_reader = BufReader::new(tokio::io::stdin());
    let mut line = String::new();
    let n = stdin_reader.read_line(&mut line).await?;
    if n == 0 {
        return Err("未收到控制台守护进程启动参数".into());
    }
    let handshake: Handshake =
        serde_json::from_str(line.trim()).map_err(|e| format!("守护进程参数无效：{e}"))?;
    if handshake.token.trim().is_empty() {
        return Err("缺少守护进程鉴权令牌".into());
    }
    if let Some(cfg) = handshake.runtime_config.as_ref() {
        if let Some(url) = cfg
            .get("signerUrl")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            std::env::set_var("XWX_IOS_HOT_SIGNER_URL", url.trim());
        }
        if let Some(bid) = cfg
            .get("bundleId")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            std::env::set_var("XWX_IOS_HOT_BUNDLE_ID", bid.trim());
        }
    }
    let (events, _) = broadcast::channel::<Value>(256);
    let ctx = Arc::new(DaemonCtx {
        root: PathBuf::from(&handshake.root),
        mcp_command: handshake.mcp_command,
        token: handshake.token,
        base_ipa_path: tokio::sync::RwLock::new(
            handshake
                .base_ipa_path
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
        ),
        android: Android::default(),
        harmony: Harmony::default(),
        state: tokio::sync::Mutex::new(ConsoleState::default()),
        journal: Arc::new(Mutex::new(None)),
        events,
    });
    let app = Router::new()
        .route("/v1/health", get(handle_health))
        .route("/v1/rpc", post(handle_rpc))
        .route("/v1/events", get(handle_events))
        .with_state(ctx);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    println!("{}", json!({"port": port}));
    let _ = std::io::stdout().flush();

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    tokio::spawn(async move {
        let mut buf = String::new();
        loop {
            buf.clear();
            match stdin_reader.read_line(&mut buf).await {
                Ok(0) | Err(_) => {
                    let _ = shutdown_tx.send(true);
                    break;
                }
                Ok(_) => {
                    if buf.trim() == "shutdown" {
                        let _ = shutdown_tx.send(true);
                        break;
                    }
                }
            }
        }
    });

    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = shutdown_rx.changed().await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{append_remembered_phones, apple_rows, usbmux_device_id};
    use serde_json::json;

    #[test]
    fn offline_addresses_remain_removable_and_do_not_duplicate_usb_devices() {
        let dir = tempfile::tempdir().unwrap();
        for id in ["wired", "known"] {
            std::fs::write(dir.path().join(format!("{id}.ip")), "10.0.0.5").unwrap();
        }
        std::fs::write(dir.path().join("unused.lock"), "").unwrap();
        let mut rows = vec![json!({"id":"wired", "connection":"usb"})];
        append_remembered_phones(&mut rows, &json!({}), dir.path()).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1]["id"], "known");
        assert_eq!(rows[1]["state"], "offline");
    }

    #[test]
    fn lists_paired_network_phones_and_excludes_unreachable_or_unpaired_peers() {
        let phone = |id, transport, paired, tunnel| {
            json!({
                "hardwareProperties": {"deviceType":"iPhone", "udid":id},
                "connectionProperties": {"transportType":transport, "pairingState":paired, "tunnelState":tunnel}
            })
        };
        let data = json!({"result":{"devices":[
            phone("usb", "wired", "unpaired", "disconnected"),
            phone("wifi", "localNetwork", "paired", "connected"),
            phone("sleep", "localNetwork", "paired", "disconnected"),
            phone("old", "localNetwork", "paired", "unavailable"),
            phone("other", "localNetwork", "unpaired", "connected")
        ]}});
        let rows = apple_rows(&data).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["setup"], "trust");
        assert_eq!(rows[1]["connection"], "wifi");
        assert_eq!(rows[2]["id"], "sleep");
    }

    #[test]
    fn parses_usb_device_id_from_usbmuxd_list_plist() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>DeviceList</key>
  <array>
    <dict>
      <key>DeviceID</key><integer>7</integer>
      <key>MessageType</key><string>Attached</string>
      <key>Properties</key>
      <dict>
        <key>ConnectionType</key><string>Network</string>
        <key>SerialNumber</key><string>00008140-00095C440A93001C</string>
      </dict>
    </dict>
    <dict>
      <key>DeviceID</key><integer>19</integer>
      <key>MessageType</key><string>Attached</string>
      <key>Properties</key>
      <dict>
        <key>ConnectionType</key><string>USB</string>
        <key>DeviceID</key><integer>19</integer>
        <key>SerialNumber</key><string>00008140-00095C440A93001C</string>
      </dict>
    </dict>
  </array>
</dict></plist>"#;
        assert_eq!(usbmux_device_id(xml, "00008140-00095c440a93001c"), Some(19));
        assert_eq!(usbmux_device_id(xml, "missing"), None);
    }
}
