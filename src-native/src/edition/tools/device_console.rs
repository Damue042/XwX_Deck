//! 真机工作台。iOS 在 Mac 上通过 USB 或局域网使用自有设备工具，Android 在双平台通过自有 ADB 与 MCP 控制真机。
#[cfg(any(target_os = "macos", windows))]
use super::android::{Adb, Android};
use super::device_activity;
#[cfg(any(target_os = "macos", windows))]
use super::device_assets;
#[cfg(target_os = "macos")]
#[allow(dead_code)]
#[path = "../../../device-tool/src/helper_usage.rs"]
mod helper_usage;
use crate::*;
use base64::{engine::general_purpose::STANDARD, Engine};
#[cfg(any(target_os = "macos", windows))]
use futures_util::SinkExt;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
#[cfg(any(target_os = "macos", windows))]
use tokio::io::{AsyncBufReadExt, BufReader};
#[cfg(any(target_os = "macos", windows))]
use tokio::time::{timeout, Duration};

const EVENT: &str = "xwxdeck-device-console";
#[derive(Default)]
pub(super) struct Console {
    #[cfg(any(target_os = "macos", windows))]
    android: Android,
    state: tokio::sync::Mutex<State>,
    journal: Arc<Mutex<Option<Session>>>,
}
#[derive(Default)]
struct State {
    #[cfg(any(target_os = "macos", windows))]
    android_relay: Option<(String, Adb)>,
    #[cfg(any(target_os = "macos", windows))]
    ios_frames: Option<String>,
    #[cfg(any(target_os = "macos", windows))]
    wifi_attempts: HashMap<String, Option<std::time::Instant>>,
    #[cfg(any(target_os = "macos", windows))]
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
fn emit(app: &tauri::AppHandle, value: Value) {
    let _ = app.emit(EVENT, value);
}

// ---------- 画面中转 ----------

#[cfg(any(target_os = "macos", windows))]
async fn ios_frame_relay() -> Result<String, String> {
    use axum::{
        extract::ws::{Message, WebSocketUpgrade},
        response::IntoResponse,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let key = random_hex(24)?;
    let url = format!("ws://127.0.0.1:{port}/screen?k={key}");
    let handler = move |ws: WebSocketUpgrade, uri: axum::http::Uri| {
        let key = key.clone();
        async move {
            let params: HashMap<String, String> =
                reqwest::Url::parse(&format!("http://localhost{uri}"))
                    .map(|u| u.query_pairs().into_owned().collect())
                    .unwrap_or_default();
            let Some(device) = params.get("device").cloned() else {
                return axum::http::StatusCode::BAD_REQUEST.into_response();
            };
            if params.get("k") != Some(&key) {
                return axum::http::StatusCode::FORBIDDEN.into_response();
            }
            ws.on_upgrade(move |mut socket| async move {
                let result = async {
                    use std::process::Stdio;
                    #[cfg(target_os = "macos")]
                    let _usage = helper_usage::active(&device).await?;
                    #[cfg(target_os = "macos")]
                    {
                        device_assets::call("startHelper", &device, None).await?;
                        ios_wake_if_locked(&device).await;
                    }
                    let mut command = device_assets::worker().await?;
                    let mut child = command
                        .args(["--workbench", if cfg!(windows) && params.get("codec").is_some_and(|v| v == "h264") { "h264" } else { "frames" }, &device])
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .spawn()?;
                    let mut stderr = child.stderr.take();
                    let mut reader =
                        BufReader::new(child.stdout.take().ok_or("无法读取设备工具画面")?);
                    loop {
                        tokio::select! {
                            image = next_jpeg(&mut reader) => {
                                let data = match image {
                                    Ok(data) => data,
                                    Err(error) => {
                                        // The worker explains why the picture stopped on its last stderr line.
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
                    Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
                }
                .await;
                if let Err(error) = result {
                    let _ = socket.send(Message::Text(error.to_string().into())).await;
                }
                let _ = socket.close().await;
                #[cfg(target_os = "macos")]
                if let Err(error) = device_assets::call("stopIfIdle", &device, None).await {
                    eprintln!("关闭设备画面：{error}");
                }
            })
            .into_response()
        }
    };
    let router = axum::Router::new().route("/screen", axum::routing::get(handler));
    tauri::async_runtime::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(url)
}

#[cfg(any(target_os = "macos", windows))]
async fn android_frame_relay(adb: Adb) -> Result<String, String> {
    use axum::{
        extract::ws::{Message, WebSocketUpgrade},
        response::IntoResponse,
    };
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
                return axum::http::StatusCode::BAD_REQUEST.into_response();
            };
            if params.get("k") != Some(&key) {
                return axum::http::StatusCode::FORBIDDEN.into_response();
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
    let router = axum::Router::new().route("/screen", axum::routing::get(handler));
    tauri::async_runtime::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(url)
}

#[cfg(any(target_os = "macos", windows))]
async fn ensure_android_relay(console: &Console, adb: &Adb) -> Result<String, String> {
    let mut state = console.state.lock().await;
    if state.android_relay.is_none() {
        state.android_relay = Some((android_frame_relay(adb.clone()).await?, adb.clone()));
    }
    Ok(state
        .android_relay
        .as_ref()
        .map(|(url, _)| url.clone())
        .unwrap_or_default())
}

#[cfg(any(target_os = "macos", windows))]
async fn android_devices(app: &tauri::AppHandle, root: &Path) -> Result<Vec<Value>, String> {
    let console = app.state::<Console>();
    match console.android.installed(root).await? {
        Some(adb) => console.android.devices(root, &adb).await,
        None => super::android::remembered(root),
    }
}

#[cfg(any(target_os = "macos", windows))]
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

// USB pairing and installation must remain available while another window owns the mirror.
#[cfg(windows)]
async fn apple_phones(app: &tauri::AppHandle) -> Result<Vec<Value>, String> {
    let phones: Vec<Value> =
        serde_json::from_value(device_assets::call("devices", "", None).await?)
            .map_err(|e| e.to_string())?;
    prepare_wireless(app, &phones).await;
    Ok(phones)
}

#[cfg(target_os = "macos")]
async fn apple_phones(app: &tauri::AppHandle) -> Result<Vec<Value>, String> {
    let out = tokio::process::Command::new("/usr/bin/xcrun")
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
        .output()
        .await
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let data: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let mut phones = apple_rows(&data)?;
    if let Some(home) = std::env::var_os("HOME") {
        append_remembered_phones(
            &mut phones,
            &data,
            &Path::new(&home).join(".xwx-deck/ios-wifi"),
        )?;
    }
    prepare_wireless(app, &phones).await;
    Ok(phones)
}

#[cfg(any(target_os = "macos", windows))]
async fn prepare_wireless(app: &tauri::AppHandle, phones: &[Value]) {
    let console = app.state::<Console>();
    let mut state = console.state.lock().await;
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
        let app = app.clone();
        let id = id.to_owned();
        let key = id.clone();
        let task = tokio::spawn(async move {
            let error = match timeout(
                Duration::from_secs(50),
                device_assets::call("enableWireless", &id, None),
            )
            .await
            {
                Ok(Ok(_)) => return,
                Ok(Err(error)) => error,
                Err(_) => "等待设备开启无线连接超时".to_owned(),
            };
            let console = app.state::<Console>();
            if let Some(attempt) = console.state.lock().await.wifi_attempts.get_mut(&id) {
                *attempt = Some(std::time::Instant::now());
            }
            eprintln!("苹果无线连接：{error}");
            log_row(
                &console.journal,
                "wirelessSetupFailed",
                json!({"device":id,"error":error}),
            );
            emit(&app, json!({"kind":"setup","line":error}));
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
        phones.push(json!({
            "id":id, "platform":"ios", "name":cached["deviceProperties"]["name"].as_str().unwrap_or(id),
            "model":cached["hardwareProperties"]["marketingName"], "os":cached["deviceProperties"]["osVersionNumber"],
            "connection":"wifi", "endpoint":ip.to_string(), "state":"offline", "setup":""
        }));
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

pub(super) async fn call(
    app: &tauri::AppHandle,
    root: PathBuf,
    args: &[Value],
) -> Result<Value, String> {
    let root = root.join("device-tool");
    let op = args.first().and_then(Value::as_str).unwrap_or("");
    let data = args.get(1).unwrap_or(&Value::Null);
    let journal = app.state::<Console>().journal.clone();
    match op {
        "start" | "restart" => {
            let mcp = json!({"command": std::env::current_exe().map_err(|e| e.to_string())?});
            #[cfg(any(target_os = "macos", windows))]
            if data["platform"] == "android" {
                emit(
                    app,
                    json!({"kind": "setup", "line": "正在准备 Android 调试工具"}),
                );
                let console = app.state::<Console>();
                let adb = console.android.prepare(&root).await?;
                let mut phones = console.android.devices(&root, &adb).await?;
                phones.extend(apple_phones(app).await.unwrap_or_default());
                let relay = ensure_android_relay(&console, &adb).await?;
                return Ok(json!({"relay": relay, "devices": phones, "mcp": mcp}));
            }
            #[cfg(any(target_os = "macos", windows))]
            {
                let mut phones = apple_phones(app).await?;
                phones.extend(android_devices(app, &root).await.unwrap_or_default());
                emit(
                    app,
                    json!({"kind": "setup", "line": "正在准备真机控制工具"}),
                );
                device_assets::worker().await?;
                let console = app.state::<Console>();
                let mut state = console.state.lock().await;
                if state.ios_frames.is_none() {
                    state.ios_frames = Some(ios_frame_relay().await?);
                }
                Ok(json!({"relay": state.ios_frames, "devices": phones, "mcp": mcp}))
            }
            #[cfg(not(any(target_os = "macos", windows)))]
            Err("此平台暂不支持真机调试".into())
        }
        #[cfg(any(target_os = "macos", windows))]
        "pairAndroid" => {
            emit(app, json!({"kind": "setup", "line": "正在配对无线调试"}));
            let console = app.state::<Console>();
            let adb = console.android.prepare(&root).await?;
            let host = adb
                .pair(&text(data, "address"), &text(data, "code"))
                .await?;
            log_row(&journal, "androidPaired", json!({"host": host}));
            Ok(json!({"host": host}))
        }
        // 扫码分两步：先取二维码，再等手机确认。第二步耗时可超过一分钟，
        // 期间界面仍可切回配对码或 USB。
        #[cfg(any(target_os = "macos", windows))]
        "pairAndroidQrStart" => {
            let console = app.state::<Console>();
            let (pairing, image) = console.android.qr_start(&root).await?;
            log_row(&journal, "androidQrIssued", json!({"pairing": pairing}));
            Ok(json!({
                "pairing": pairing,
                "image": format!("data:image/png;base64,{}", STANDARD.encode(image)),
            }))
        }
        #[cfg(any(target_os = "macos", windows))]
        "connectAndroid" | "pairAndroidQrWait" | "androidUsbToWifi" => {
            let waiting = op == "pairAndroidQrWait";
            emit(
                app,
                json!({"kind": "setup", "line": if waiting { "等待手机扫码" } else { "正在连接无线设备" }}),
            );
            let mcp = json!({"command": std::env::current_exe().map_err(|e| e.to_string())?});
            let console = app.state::<Console>();
            let adb = console.android.prepare(&root).await?;
            let (id, mut phones) = match op {
                "pairAndroidQrWait" => {
                    console
                        .android
                        .qr_wait(&root, &text(data, "pairing"))
                        .await?
                }
                "androidUsbToWifi" => {
                    console
                        .android
                        .usb_to_wifi(&root, &text(data, "device"))
                        .await?
                }
                _ => {
                    console
                        .android
                        .connect_wireless(&root, &adb, &text(data, "address"))
                        .await?
                }
            };
            phones.extend(apple_phones(app).await.unwrap_or_default());
            let relay = ensure_android_relay(&console, &adb).await?;
            log_row(&journal, "androidWirelessConnected", json!({"device": id}));
            Ok(json!({"id": id, "devices": phones, "relay": relay, "mcp": mcp}))
        }
        #[cfg(any(target_os = "macos", windows))]
        "iosAction" | "androidAction" => {
            let platform_op = op;
            let device = text(data, "device");
            let op = text(data, "op");
            let mut action = json!({"kind": op, "source": data["source"]});
            if matches!(op.as_str(), "tap" | "hold" | "swipe" | "drag" | "zoom") {
                action["relativeFrom"] = json!({"x": data["x"], "y": data["y"]});
                if op == "swipe" || op == "drag" {
                    action["relativeTo"] = json!({"x": data["endX"], "y": data["endY"]});
                }
                if op == "zoom" {
                    action["scale"] = data["scale"].clone();
                }
                if op == "drag" {
                    action["holdMs"] = data["holdMs"].clone();
                }
                if let Some(seconds) = data["duration"].as_f64() {
                    action["durationMs"] = json!((seconds * 1000.0).round() as u64);
                }
            } else if op == "input" {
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
                let console = app.state::<Console>();
                let cached = console
                    .state
                    .lock()
                    .await
                    .android_relay
                    .as_ref()
                    .map(|(_, adb)| adb.clone());
                let result = async {
                    let adb = match cached {
                        Some(adb) => adb,
                        None => console.android.prepare(&root).await?,
                    };
                    let serial = adb.online(&device).await?;
                    adb.action(&serial, &payload, &mut action).await
                }
                .await;
                json!({"device": device, "action": action, "ok": result.is_ok(), "error": result.err()})
            } else {
                {
                    #[cfg(target_os = "macos")]
                    ios_wake_if_locked(&device).await;
                    device_assets::call("iosAction", &device, Some(&payload))
                        .await
                        .unwrap_or_else(|error| {
                            json!({"device": device, "action": action, "ok": false, "error": error})
                        })
                }
            };
            log_row(&journal, "actionFinished", receipt.clone());
            Ok(receipt)
        }
        #[cfg(any(target_os = "macos", windows))]
        "usbDevices" => apple_phones(app).await.map(|phones| json!(phones)),
        #[cfg(not(any(target_os = "macos", windows)))]
        "usbDevices" => Ok(json!([])),
        #[cfg(any(target_os = "macos", windows))]
        "devices" => {
            let android = android_devices(app, &root).await;
            let ios = apple_phones(app).await;
            if data["platform"] == "android" {
                let mut phones = android?;
                phones.extend(ios.unwrap_or_default());
                Ok(json!(phones))
            } else {
                let mut phones = ios?;
                phones.extend(android.unwrap_or_default());
                Ok(json!(phones))
            }
        }
        #[cfg(any(target_os = "macos", windows))]
        "removeDevice" => {
            let device = text(data, "device");
            if device.starts_with("android:") || data["platform"] == "android" {
                let console = app.state::<Console>();
                let mut phones = console.android.remove_device(&root, &device).await?;
                phones.extend(apple_phones(app).await.unwrap_or_default());
                log_row(
                    &journal,
                    "deviceRemoved",
                    json!({"device": device, "platform": "android"}),
                );
                return Ok(json!({"devices": phones}));
            }
            {
                let console = app.state::<Console>();
                {
                    let mut state = console.state.lock().await;
                    if let Some(task) = state.wifi_preparations.remove(&device) {
                        task.abort();
                    }
                    state.wifi_attempts.insert(device.clone(), None);
                }
            }
            device_assets::call("removeDevice", &device, None).await?;
            log_row(
                &journal,
                "deviceRemoved",
                json!({"device": device, "platform": "ios"}),
            );
            let mut phones = apple_phones(app).await?;
            phones.extend(android_devices(app, &root).await.unwrap_or_default());
            Ok(json!({"devices": phones}))
        }
        "connect" => {
            let id = random_hex(8)?;
            let mut session = Session {
                device: text(data, "device"),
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
                journal: open_journal(&root, &id)?,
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
                    device_assets::call("stopIfIdle", &session.device, None).await?;
                }
                logged?;
            }
            Ok(Value::Null)
        }
        "log" => Ok(
            log_row(&journal, &text(data, "event"), data["details"].clone()).unwrap_or(Value::Null),
        ),
        // 「接入客户端」直接写入各客户端的 MCP 配置，不再让用户复制命令。
        "clientLinks" => {
            let data_root = root.parent().ok_or("数据目录无效")?.to_path_buf();
            let (platform, device) = (text(data, "platform"), text(data, "device"));
            tokio::task::spawn_blocking(move || {
                super::device_clients::status(&data_root, &platform, &device)
            })
            .await
            .map_err(|e| e.to_string())?
        }
        "linkClient" => {
            #[cfg(not(target_os = "macos"))]
            if data["platform"] == "ios" && data["linked"] != false {
                return Err("iPhone / iPad 客户端接入需在 Mac 上使用".into());
            }
            let data_root = root.parent().ok_or("数据目录无效")?.to_path_buf();
            let (client, platform, device, linked) = (
                text(data, "client"),
                text(data, "platform"),
                text(data, "device"),
                data["linked"] != false,
            );
            let result = tokio::task::spawn_blocking(move || {
                super::device_clients::apply(&data_root, &client, &platform, &device, linked)
            })
            .await
            .map_err(|e| e.to_string())?;
            log_row(
                &journal,
                "clientLinked",
                json!({
                    "client": data["client"],
                    "platform": data["platform"],
                    "linked": linked,
                    "ok": result.is_ok(),
                    "error": result.as_ref().err(),
                }),
            );
            result
        }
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
            if !device.starts_with("android:") {
                return device_assets::call(op, &device, None).await;
            }
            device_activity::current(&device).map(|task| json!(task))
        }
        "answerAgent" => {
            let device = text(data, "device");
            #[cfg(target_os = "macos")]
            if !device.starts_with("android:") {
                device_assets::call(op, &device, Some(data)).await?;
                log_row(
                    &journal,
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
                &journal,
                "agentAnswered",
                json!({"device": data["device"], "approved": data["approved"], "note": data["note"]}),
            );
            Ok(Value::Null)
        }
        "stopAgent" if data["generation"].is_string() => {
            let device = text(data, "device");
            #[cfg(target_os = "macos")]
            if !device.starts_with("android:") {
                device_assets::call(op, &device, Some(data)).await?;
                log_row(&journal, "agentStopped", json!({"device": data["device"]}));
                return Ok(Value::Null);
            }
            device_activity::stop(&device, &text(data, "generation")).await?;
            log_row(&journal, "agentStopped", json!({"device": data["device"]}));
            Ok(Value::Null)
        }
        #[cfg(target_os = "macos")]
        "requestUsbTrust" | "startHelper" | "restartHelper" | "rebootDevice" | "iosSetup"
        | "pairDevice" | "installHelper" => {
            let device = text(data, "device");
            if op == "iosSetup" {
                let phones = apple_phones(app).await?;
                if phones
                    .iter()
                    .any(|p| p["id"] == device && p["setup"] == "trust")
                {
                    return Ok(json!("usb_trust"));
                }
            }
            let package = if op == "installHelper" {
                let pick = app
                    .dialog()
                    .file()
                    .set_title("选择为此设备签名的手机助手")
                    .add_filter("iOS 安装包", &["ipa"])
                    .blocking_pick_file()
                    .ok_or("已取消选择手机助手")?;
                Some(json!(pick.into_path().map_err(|_| "无效的安装包路径")?))
            } else {
                None
            };
            let pending = device_assets::call(op, &device, package.as_ref());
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
            device_assets::call(op, &text(data, "device"), Some(folder)).await
        }
        #[cfg(windows)]
        "requestUsbTrust" | "pairDevice" | "iosSetup" | "mountDiskImage" => {
            device_assets::call(op, &text(data, "device"), None).await
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        "requestUsbTrust" | "startHelper" | "restartHelper" | "rebootDevice" | "iosSetup"
        | "pairDevice" | "installHelper" => Err("iPhone / iPad 真机调试需在 Mac 上使用".into()),
        "saveShot" => {
            let raw = text(data, "data");
            let bytes = STANDARD
                .decode(raw.split_once(',').map(|(_, b)| b).unwrap_or(&raw))
                .map_err(|e| e.to_string())?;
            let path = app
                .dialog()
                .file()
                .set_file_name("真机截图.png")
                .add_filter("PNG", &["png"])
                .blocking_save_file();
            let Some(path) = path else {
                return Ok(json!(false));
            };
            std::fs::write(path.into_path().map_err(|_| "无效路径")?, bytes)
                .map_err(|e| e.to_string())?;
            log_row(&journal, "screenshotSaved", json!({}));
            Ok(json!(true))
        }
        "openLogs" => {
            let dir = root.join("logs");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            app.opener()
                .open_path(dir.to_string_lossy(), None::<&str>)
                .map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        _ => Err("未知设备操作".into()),
    }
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

/// 唤醒并解锁无锁屏密码的 iPhone / iPad，避免息屏状态下 MJPEG 不推送画面。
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

#[cfg(test)]
mod tests {
    use super::{append_remembered_phones, apple_rows, usbmux_device_id};
    use serde_json::json;

    #[test]
    fn offline_addresses_remain_removable_and_do_not_duplicate_usb_devices() {
        let dir = tempfile::tempdir().unwrap();
        for id in ["wired", "known"] {
            std::fs::write(dir.path().join(format!("{id}.ip")), "192.0.2.5").unwrap();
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
        <key>SerialNumber</key><string>SAMPLE-PHONE-ABC</string>
      </dict>
    </dict>
    <dict>
      <key>DeviceID</key><integer>19</integer>
      <key>MessageType</key><string>Attached</string>
      <key>Properties</key>
      <dict>
        <key>ConnectionType</key><string>USB</string>
        <key>DeviceID</key><integer>19</integer>
        <key>SerialNumber</key><string>SAMPLE-PHONE-ABC</string>
      </dict>
    </dict>
  </array>
</dict></plist>"#;
        assert_eq!(usbmux_device_id(xml, "sample-phone-abc"), Some(19));
        assert_eq!(usbmux_device_id(xml, "missing"), None);
    }
}
