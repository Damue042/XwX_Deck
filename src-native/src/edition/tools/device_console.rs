//! Host bridge for the embedded `device-console` (`xwx-device`) worker.
//!
//! Android (ADB), HarmonyOS (HDC), iOS signing/workbench, session journaling, and
//! WebSocket frame relays execute inside the embedded `xwx-device --console-daemon`
//! process. The main desktop app handles Tauri float-window management, native dialogs,
//! and AI client MCP registration (`device_clients`).
#[cfg(any(target_os = "macos", windows))]
use super::device_assets;
use crate::*;
use base64::{engine::general_purpose::STANDARD, Engine};
#[cfg(any(target_os = "macos", windows))]
use futures_util::StreamExt;
#[cfg(any(target_os = "macos", windows))]
use std::path::Path;
#[cfg(any(target_os = "macos", windows))]
use std::process::Stdio;
#[cfg(any(target_os = "macos", windows))]
use std::time::Duration;
#[cfg(any(target_os = "macos", windows))]
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
#[cfg(any(target_os = "macos", windows))]
use tokio::process::{Child, ChildStdin};

const EVENT: &str = "xwxdeck-device-console";
const FLOAT_LABEL: &str = "device-float";
const FLOAT_CONTEXT_EVENT: &str = "xwxdeck-device-float-context";

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct FloatContext {
    device: Value,
    display_name: String,
    relay: String,
    always_on_top: bool,
    aspect: f64,
}

#[cfg(any(target_os = "macos", windows))]
struct DaemonHandle {
    port: u16,
    token: String,
    _stdin: ChildStdin,
    child: Child,
    sse_task: tokio::task::AbortHandle,
}

#[cfg(any(target_os = "macos", windows))]
impl Drop for DaemonHandle {
    fn drop(&mut self) {
        self.sse_task.abort();
        let _ = self.child.start_kill();
    }
}

#[derive(Default)]
pub(super) struct Console {
    state: tokio::sync::Mutex<State>,
    #[cfg(any(target_os = "macos", windows))]
    daemon: tokio::sync::Mutex<Option<DaemonHandle>>,
    #[cfg(any(target_os = "macos", windows))]
    http: reqwest::Client,
}

#[derive(Default)]
struct State {
    float_session: Option<FloatContext>,
}

pub(crate) fn shutdown(app: &tauri::AppHandle) {
    #[cfg(any(target_os = "macos", windows))]
    if let Some(console) = app.try_state::<Console>() {
        if let Ok(mut guard) = console.daemon.try_lock() {
            guard.take();
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = app;
}

#[cfg(any(target_os = "macos", windows))]
fn random_hex(bytes: usize) -> Result<String, String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().into()
}

fn emit(app: &tauri::AppHandle, value: Value) {
    let _ = app.emit(EVENT, value);
}

#[cfg(any(target_os = "macos", windows))]
async fn ensure_daemon(app: &tauri::AppHandle, root: &Path) -> Result<(u16, String), String> {
    let console = app.state::<Console>();
    let mut guard = console.daemon.lock().await;
    if let Some(handle) = guard.as_mut() {
        match handle.child.try_wait() {
            Ok(None) => return Ok((handle.port, handle.token.clone())),
            _ => {
                *guard = None;
            }
        }
    }

    let mut cmd = device_assets::worker().await?;
    cmd.arg("--console-daemon")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("无法启动真机调试工具进程：{e}"))?;
    let mut stdin = child.stdin.take().ok_or("真机调试工具输入通道未打开")?;
    let stdout = child.stdout.take().ok_or("真机调试工具输出通道未打开")?;

    let token = random_hex(32)?;
    let mcp_command = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let base_ipa_path = device_assets::cached_ios_phone()
        .await
        .map(|p| p.to_string_lossy().into_owned());
    let runtime_config: Option<Value> = None;

    let handshake = json!({
        "root": root.to_string_lossy(),
        "mcpCommand": mcp_command,
        "token": token,
        "baseIpaPath": base_ipa_path,
        "runtimeConfig": runtime_config,
    });
    let mut payload = serde_json::to_vec(&handshake).map_err(|e| e.to_string())?;
    payload.push(b'\n');
    stdin
        .write_all(&payload)
        .await
        .map_err(|e| format!("向真机调试工具发送启动参数失败：{e}"))?;
    stdin
        .flush()
        .await
        .map_err(|e| format!("刷新真机调试工具输入通道失败：{e}"))?;

    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let read_res = tokio::time::timeout(Duration::from_secs(15), reader.read_line(&mut line))
        .await
        .map_err(|_| "等待真机调试工具启动超时".to_owned())?
        .map_err(|e| format!("读取真机调试工具启动结果失败：{e}"))?;
    if read_res == 0 {
        let mut stderr_buf = String::new();
        if let Some(mut err) = child.stderr.take() {
            use tokio::io::AsyncReadExt;
            let _ =
                tokio::time::timeout(Duration::from_secs(2), err.read_to_string(&mut stderr_buf))
                    .await;
        }
        let reason = stderr_buf.trim();
        return Err(if reason.is_empty() {
            "真机调试工具意外退出".to_owned()
        } else {
            format!("真机调试工具启动失败：{reason}")
        });
    }
    let ready: Value = serde_json::from_str(line.trim())
        .map_err(|e| format!("真机调试工具返回无效启动消息：{e}"))?;
    let port = ready["port"]
        .as_u64()
        .and_then(|p| u16::try_from(p).ok())
        .filter(|&p| p > 0)
        .ok_or("真机调试工具未返回有效端口")?;

    // Drain stdout/stderr in background so pipe buffers never stall the worker.
    tokio::spawn(async move {
        let mut sink = String::new();
        while reader.read_line(&mut sink).await.unwrap_or(0) > 0 {
            sink.clear();
        }
    });
    if let Some(err) = child.stderr.take() {
        tokio::spawn(async move {
            let mut err_reader = BufReader::new(err);
            let mut line = String::new();
            while err_reader.read_line(&mut line).await.unwrap_or(0) > 0 {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    eprintln!("[xwx-device] {trimmed}");
                }
                line.clear();
            }
        });
    }

    // Subscribe to daemon SSE stream and forward setup/progress events to Tauri.
    let sse_app = app.clone();
    let sse_token = token.clone();
    let sse_client = console.http.clone();
    let sse_handle = tokio::spawn(async move {
        let url = format!("http://127.0.0.1:{port}/v1/events");
        let Ok(resp) = sse_client.get(&url).bearer_auth(&sse_token).send().await else {
            return;
        };
        if !resp.status().is_success() {
            return;
        }
        let mut stream = resp.bytes_stream();
        let mut buf = String::new();
        while let Some(Ok(chunk)) = stream.next().await {
            buf.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(pos) = buf.find('\n') {
                let raw = buf[..pos].trim().to_owned();
                buf.drain(..=pos);
                if let Some(json_str) = raw.strip_prefix("data:") {
                    if let Ok(val) = serde_json::from_str::<Value>(json_str.trim()) {
                        emit(&sse_app, val);
                    }
                }
            }
        }
    })
    .abort_handle();

    *guard = Some(DaemonHandle {
        port,
        token: token.clone(),
        _stdin: stdin,
        child,
        sse_task: sse_handle,
    });
    Ok((port, token))
}

#[cfg(any(target_os = "macos", windows))]
async fn daemon_rpc(
    app: &tauri::AppHandle,
    root: &Path,
    op: &str,
    data: &Value,
) -> Result<Value, String> {
    let (port, token) = ensure_daemon(app, root).await?;
    let base_ipa_path = if matches!(op, "installHelper" | "prepareIosHelper") {
        device_assets::cached_ios_phone()
            .await
            .map(|p| p.to_string_lossy().into_owned())
    } else {
        None
    };

    let console = app.state::<Console>();
    let url = format!("http://127.0.0.1:{port}/v1/rpc");
    let resp = console
        .http
        .post(&url)
        .bearer_auth(&token)
        .timeout(Duration::from_secs(16 * 60))
        .json(&json!({
            "op": op,
            "data": data,
            "baseIpaPath": base_ipa_path,
        }))
        .send()
        .await
        .map_err(|e| format!("与真机调试工具通信失败：{e}"))?;

    if !resp.status().is_success() {
        return Err(format!("真机调试工具返回异常状态：{}", resp.status()));
    }
    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("解析真机调试工具响应失败：{e}"))?;
    if body["ok"] == true {
        Ok(body["result"].clone())
    } else {
        Err(body["error"]
            .as_str()
            .unwrap_or("真机调试操作失败")
            .to_owned())
    }
}

pub(super) async fn call(
    app: &tauri::AppHandle,
    root: PathBuf,
    args: &[Value],
) -> Result<Value, String> {
    let root = root.join("device-tool");
    let op = args.first().and_then(Value::as_str).unwrap_or("");
    let data = args.get(1).unwrap_or(&Value::Null);
    #[cfg(target_os = "macos")]
    if super::apple_simulators::handles(op) {
        return super::apple_simulators::call(op, data).await;
    }

    match op {
        "clientLinks" => {
            let data_root = root.parent().ok_or("数据目录无效")?.to_path_buf();
            let (platform, device) = (text(data, "platform"), text(data, "device"));
            tokio::task::spawn_blocking(move || {
                super::device_clients::status(&data_root, &platform, &device)
            })
            .await
            .map_err(|e| e.to_string())?
        }
        "mcpLaunch" => {
            let (platform, device) = (text(data, "platform"), text(data, "device"));
            super::device_clients::launch_info(&platform, &device)
        }
        "chooseClientConfigFile" => {
            let path = app
                .dialog()
                .file()
                .set_title("选择客户端配置文件")
                .add_filter("配置文件", &["json", "jsonc", "toml", "yaml", "yml"])
                .blocking_pick_file()
                .map(|p| p.into_path().map_err(|e| e.to_string()))
                .transpose()?;
            Ok(json!(path))
        }
        "linkClient" => {
            #[cfg(not(target_os = "macos"))]
            if data["platform"] == "ios-simulator" && data["linked"] != false {
                return Err("iOS 模拟器客户端接入需在 Mac 上使用".into());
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
            #[cfg(any(target_os = "macos", windows))]
            {
                let _ = daemon_rpc(
                    app,
                    &root,
                    "log",
                    &json!({
                        "event": "clientLinked",
                        "details": {
                            "client": data["client"],
                            "platform": data["platform"],
                            "linked": linked,
                            "ok": result.is_ok(),
                            "error": result.as_ref().err(),
                        }
                    }),
                )
                .await;
            }
            result
        }
        "linkCustomClient" => {
            #[cfg(not(target_os = "macos"))]
            if data["platform"] == "ios-simulator" && data["linked"] != false {
                return Err("iOS 模拟器客户端接入需在 Mac 上使用".into());
            }
            let data_root = root.parent().ok_or("数据目录无效")?.to_path_buf();
            let (path, platform, device, linked) = (
                text(data, "path"),
                text(data, "platform"),
                text(data, "device"),
                data["linked"] != false,
            );
            let result = tokio::task::spawn_blocking(move || {
                super::device_clients::apply_custom(&data_root, &path, &platform, &device, linked)
            })
            .await
            .map_err(|e| e.to_string())?;
            #[cfg(any(target_os = "macos", windows))]
            {
                let _ = daemon_rpc(
                    app,
                    &root,
                    "log",
                    &json!({
                        "event": "clientLinked",
                        "details": {
                            "client": result.as_ref().ok().and_then(|v| v.get("id")).cloned().unwrap_or_else(|| json!("custom")),
                            "platform": data["platform"],
                            "linked": linked,
                            "ok": result.is_ok(),
                            "error": result.as_ref().err(),
                        }
                    }),
                )
                .await;
            }
            result
        }
        #[cfg(target_os = "macos")]
        "openDeviceHub" => {
            let hub = daemon_rpc(app, &root, "deviceHubPath", &Value::Null).await?;
            let path = hub
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("找不到 Device Hub。请安装并选用 Xcode 27 或更新版本，或使用 USB 连接。")?;
            app.opener()
                .open_path(path, None::<&str>)
                .map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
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
            #[cfg(any(target_os = "macos", windows))]
            {
                let _ = daemon_rpc(
                    app,
                    &root,
                    "log",
                    &json!({"event": "screenshotSaved", "details": {}}),
                )
                .await;
            }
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
        "openAppleDriver" => {
            let kind = text(data, "kind");
            let mut last_error = String::new();
            for url in apple_driver_urls(&kind) {
                match app.opener().open_url(*url, None::<&str>) {
                    Ok(()) => return Ok(Value::Null),
                    Err(error) => last_error = error.to_string(),
                }
            }
            Err(format!("无法打开下载页面：{last_error}"))
        }
        "openFloat" => open_float_window(app, data).await,
        "focusFloat" => {
            if let Some(window) = app.get_webview_window(FLOAT_LABEL) {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
                return Ok(json!({"open": true}));
            }
            Ok(json!({"open": false}))
        }
        "closeFloat" => {
            close_float_window(app).await;
            Ok(Value::Null)
        }
        "floatState" => {
            let open = app.get_webview_window(FLOAT_LABEL).is_some();
            let console = app.state::<Console>();
            let state = console.state.lock().await;
            let session = if open {
                state.float_session.as_ref()
            } else {
                None
            };
            Ok(json!({
                "open": session.is_some(),
                "device": session.map(|s| s.device["id"].clone()).unwrap_or(Value::Null),
                "alwaysOnTop": session.is_some_and(|s| s.always_on_top),
            }))
        }
        #[cfg(any(target_os = "macos", windows))]
        "installHelper" => {
            let mut payload = if data.is_object() {
                data.clone()
            } else {
                json!({})
            };
            let has_explicit_ipa = payload
                .get("ipaPath")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if !has_explicit_ipa {
                let status = daemon_rpc(app, &root, "iosSigningStatus", &Value::Null)
                    .await
                    .unwrap_or(Value::Null);
                let mode = status["mode"].as_str().unwrap_or("unconfigured");
                let configured_ipa = status["baseIpaPath"]
                    .as_str()
                    .map(str::trim)
                    .filter(|p| !p.is_empty() && Path::new(p).is_file());
                let has_auto_source =
                    matches!(mode, "local_api" | "remote_signer") || configured_ipa.is_some();
                if !has_auto_source {
                    if payload.get("auto").and_then(Value::as_bool) == Some(true) {
                        return Err(
                            "未配置自动签名。请点击「更新」并选择已为此设备签名的手机助手 IPA。"
                                .into(),
                        );
                    }
                    let pick = app
                        .dialog()
                        .file()
                        .set_title("选择已为此设备签名的手机助手（.ipa）")
                        .add_filter("iOS 安装包", &["ipa"])
                        .blocking_pick_file()
                        .ok_or("已取消选择手机助手安装包")?;
                    let picked = pick.into_path().map_err(|_| "无效的安装包路径")?;
                    if let Some(obj) = payload.as_object_mut() {
                        obj.insert(
                            "ipaPath".into(),
                            Value::String(picked.to_string_lossy().into_owned()),
                        );
                    }
                }
            }
            daemon_rpc(app, &root, op, &payload).await
        }
        #[cfg(any(target_os = "macos", windows))]
        _ => daemon_rpc(app, &root, op, data).await,
        #[cfg(not(any(target_os = "macos", windows)))]
        "usbDevices" => Ok(json!([])),
        #[cfg(not(any(target_os = "macos", windows)))]
        "displayMetrics" => Ok(Value::Null),
        #[cfg(not(any(target_os = "macos", windows)))]
        _ => Err("此平台暂不支持真机调试".into()),
    }
}

fn is_float_allowed_op(op: &str) -> bool {
    matches!(
        op,
        "floatContext"
            | "floatPin"
            | "floatDock"
            | "floatClose"
            | "floatResize"
            | "iosAction"
            | "androidAction"
            | "harmonyAction"
            | "saveShot"
            | "clientTask"
            | "answerAgent"
            | "stopAgent"
            | "displayMetrics"
            | "restartHelper"
    )
}

fn float_window_size(aspect: f64, work_w: f64, work_h: f64) -> (f64, f64) {
    let safe_aspect = if aspect.is_finite() && aspect > 0.2 && aspect < 5.0 {
        aspect
    } else {
        9.0 / 19.4
    };
    let extra_w = 32.0;
    let extra_h = 84.0;
    let (screen_w, screen_h) = if safe_aspect > 1.05 {
        let w = 660.0_f64.min((work_w * 0.62 - extra_w).max(240.0));
        (w, w / safe_aspect)
    } else if safe_aspect > 0.62 {
        let h = 540.0_f64.min((work_h * 0.68 - extra_h).max(260.0));
        (h * safe_aspect, h)
    } else {
        let h = 610.0_f64.min((work_h * 0.74 - extra_h).max(320.0));
        (h * safe_aspect, h)
    };
    let max_w = (work_w - 48.0).max(240.0);
    let max_h = (work_h - 64.0).max(300.0);
    let w = (screen_w + extra_w).clamp(240.0, max_w).round();
    let h = (screen_h + extra_h).clamp(300.0, max_h).round();
    (w, h)
}

async fn current_theme(app: &tauri::AppHandle) -> String {
    if let Some(shared) = app.try_state::<Shared>() {
        return shared.lock().await.state()["theme"]
            .as_str()
            .unwrap_or("day")
            .to_owned();
    }
    "day".to_owned()
}

async fn close_float_window(app: &tauri::AppHandle) {
    let device_id = {
        let console = app.state::<Console>();
        let mut state = console.state.lock().await;
        state
            .float_session
            .take()
            .and_then(|s| s.device["id"].as_str().map(str::to_owned))
    };
    if let Some(window) = app.get_webview_window(FLOAT_LABEL) {
        let _ = window.close();
    }
    if let Some(device) = device_id {
        emit(
            app,
            json!({"kind": "floatState", "open": false, "device": device}),
        );
    }
}

async fn open_float_window(app: &tauri::AppHandle, data: &Value) -> Result<Value, String> {
    let device = data.get("device").cloned().unwrap_or(Value::Null);
    let device_id = device["id"].as_str().unwrap_or_default().to_owned();
    if device_id.is_empty() {
        return Err("缺少目标设备".into());
    }
    let relay = text(data, "relay");
    if relay.is_empty() {
        return Err("画面服务未就绪".into());
    }
    let display_name = {
        let raw = text(data, "displayName");
        if raw.is_empty() {
            device["name"]
                .as_str()
                .or_else(|| device["model"].as_str())
                .unwrap_or("真机调试")
                .to_owned()
        } else {
            raw
        }
    };
    let always_on_top = data["alwaysOnTop"].as_bool().unwrap_or(true);
    let aspect = data["aspect"].as_f64().unwrap_or(9.0 / 19.4);
    let context = FloatContext {
        device,
        display_name: display_name.clone(),
        relay,
        always_on_top,
        aspect,
    };
    {
        let console = app.state::<Console>();
        let mut state = console.state.lock().await;
        state.float_session = Some(context.clone());
    }
    let title = format!("{display_name} — XwX Deck");
    let theme_pref = current_theme(app).await;
    if let Some(existing) = app.get_webview_window(FLOAT_LABEL) {
        let _ = existing.set_title(&title);
        let _ = existing.set_always_on_top(always_on_top);
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        let _ = app.emit_to(
            FLOAT_LABEL,
            FLOAT_CONTEXT_EVENT,
            json!({
                "device": context.device,
                "displayName": context.display_name,
                "relay": context.relay,
                "alwaysOnTop": context.always_on_top,
                "aspect": context.aspect,
                "theme": theme_pref,
            }),
        );
    } else {
        let monitor = app
            .get_webview_window("main")
            .and_then(|w| w.current_monitor().ok().flatten());
        let (work_w, work_h, pos) = if let Some(m) = monitor {
            let scale = m.scale_factor();
            let area = m.work_area();
            let ww = f64::from(area.size.width) / scale;
            let wh = f64::from(area.size.height) / scale;
            let (win_w, win_h) = float_window_size(aspect, ww, wh);
            let x = f64::from(area.position.x) / scale + (ww - win_w - 36.0).max(20.0);
            let y = f64::from(area.position.y) / scale + ((wh - win_h) / 2.0).max(24.0);
            (win_w, win_h, Some((x, y)))
        } else {
            let (win_w, win_h) = float_window_size(aspect, 1440.0, 900.0);
            (win_w, win_h, None)
        };

        let mut builder = tauri::WebviewWindowBuilder::new(
            app,
            FLOAT_LABEL,
            tauri::WebviewUrl::App("device-float.html".into()),
        )
        .title(&title)
        .theme(window_theme(&theme_pref))
        .decorations(true)
        .always_on_top(always_on_top)
        .inner_size(work_w, work_h)
        .min_inner_size(220.0, 260.0);
        builder = if let Some((x, y)) = pos {
            builder.position(x, y)
        } else {
            builder.center()
        };
        #[cfg(target_os = "windows")]
        {
            if let Some(root) = argument("--pilot-root") {
                builder = builder
                    .incognito(true)
                    .data_directory(isolated_webview::directory(
                        &PathBuf::from(root),
                        "device-float-webview",
                    )?);
            }
            if let Some(environment) = crate::windows_tray::main_environment(app) {
                builder = builder.with_environment(environment);
            }
        }
        let window = builder
            .build()
            .map_err(|e| format!("无法打开独立悬浮窗：{e}"))?;
        let handle = app.clone();
        window.on_window_event(move |event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                let app_handle = handle.clone();
                tauri::async_runtime::spawn(async move {
                    let closed_device = {
                        let console = app_handle.state::<Console>();
                        let mut state = console.state.lock().await;
                        state
                            .float_session
                            .take()
                            .and_then(|s| s.device["id"].as_str().map(str::to_owned))
                    };
                    if let Some(device) = closed_device {
                        emit(
                            &app_handle,
                            json!({"kind": "floatState", "open": false, "device": device}),
                        );
                    }
                });
            }
        });
    }
    emit(
        app,
        json!({
            "kind": "floatState",
            "open": true,
            "device": device_id,
            "alwaysOnTop": always_on_top,
        }),
    );
    Ok(json!({"open": true, "device": device_id, "alwaysOnTop": always_on_top}))
}

pub(crate) async fn call_from_float(
    app: &tauri::AppHandle,
    root: PathBuf,
    args: &[Value],
) -> Result<Value, String> {
    let op = args.first().and_then(Value::as_str).unwrap_or("");
    if !is_float_allowed_op(op) {
        return Err("悬浮窗不支持该设备操作".into());
    }
    let data = args.get(1).unwrap_or(&Value::Null);
    match op {
        "floatContext" => {
            let theme = current_theme(app).await;
            let session = app
                .state::<Console>()
                .state
                .lock()
                .await
                .float_session
                .clone();
            Ok(match session {
                Some(ctx) => json!({
                    "device": ctx.device,
                    "displayName": ctx.display_name,
                    "relay": ctx.relay,
                    "alwaysOnTop": ctx.always_on_top,
                    "aspect": ctx.aspect,
                    "theme": theme,
                }),
                None => Value::Null,
            })
        }
        "floatPin" => {
            let pinned = data["alwaysOnTop"].as_bool().unwrap_or(true);
            if let Some(window) = app.get_webview_window(FLOAT_LABEL) {
                window
                    .set_always_on_top(pinned)
                    .map_err(|e| format!("无法切换置顶状态：{e}"))?;
            }
            let device = {
                let console = app.state::<Console>();
                let mut state = console.state.lock().await;
                if let Some(session) = state.float_session.as_mut() {
                    session.always_on_top = pinned;
                    session.device["id"].as_str().map(str::to_owned)
                } else {
                    None
                }
            };
            if let Some(device) = device {
                emit(
                    app,
                    json!({"kind": "floatState", "open": true, "device": device, "alwaysOnTop": pinned}),
                );
            }
            Ok(json!({"alwaysOnTop": pinned}))
        }
        "floatDock" => {
            close_float_window(app).await;
            show_main(app);
            Ok(Value::Null)
        }
        "floatClose" => {
            close_float_window(app).await;
            Ok(Value::Null)
        }
        "floatResize" => {
            let aspect = data["aspect"].as_f64().unwrap_or(0.0);
            if aspect > 0.2 && aspect < 5.0 {
                if let Some(window) = app.get_webview_window(FLOAT_LABEL) {
                    if let Ok(Some(monitor)) = window.current_monitor() {
                        let scale = monitor.scale_factor();
                        let area = monitor.work_area();
                        let ww = f64::from(area.size.width) / scale;
                        let wh = f64::from(area.size.height) / scale;
                        let (w, h) = float_window_size(aspect, ww, wh);
                        let _ = window.set_size(tauri::LogicalSize::new(w, h));
                    }
                }
            }
            Ok(Value::Null)
        }
        _ => {
            let result = call(app, root, args).await?;
            if matches!(op, "iosAction" | "androidAction" | "harmonyAction") {
                emit(
                    app,
                    json!({
                        "kind": "floatAction",
                        "device": text(data, "device"),
                        "action": data,
                        "receipt": result,
                    }),
                );
            } else if op == "saveShot" && result == Value::Bool(true) {
                emit(
                    app,
                    json!({"kind": "floatShot", "device": text(data, "device")}),
                );
            }
            Ok(result)
        }
    }
}

fn apple_driver_urls(kind: &str) -> &'static [&'static str] {
    match kind {
        "itunes" => &["https://www.apple.com/itunes/download/win64"],
        _ => &[
            "ms-windows-store://pdp/?productid=9NP83LWLPZ9K",
            "https://apps.microsoft.com/detail/9np83lwlpz9k",
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::{apple_driver_urls, float_window_size, is_float_allowed_op};

    #[test]
    fn float_window_allowlist_and_sizing_stay_bounded() {
        assert!(is_float_allowed_op("floatContext"));
        assert!(is_float_allowed_op("floatPin"));
        assert!(is_float_allowed_op("iosAction"));
        assert!(is_float_allowed_op("androidAction"));
        assert!(is_float_allowed_op("harmonyAction"));
        assert!(is_float_allowed_op("displayMetrics"));
        assert!(!is_float_allowed_op("removeDevice"));
        assert!(!is_float_allowed_op("linkClient"));
        assert!(!is_float_allowed_op("openLogs"));

        let (pw, ph) = float_window_size(9.0 / 19.5, 1920.0, 1040.0);
        assert!(pw < ph && pw >= 260.0 && ph <= 800.0);
        let (fw, fh) = float_window_size(1812.0 / 2176.0, 1920.0, 1040.0);
        assert!(fw > pw && fw < fh);
        let (lw, lh) = float_window_size(19.5 / 9.0, 1920.0, 1040.0);
        assert!(lw > lh && lw <= 800.0);
    }

    #[test]
    fn apple_driver_urls_prefer_store_protocol_with_web_fallback_and_direct_itunes() {
        assert_eq!(
            apple_driver_urls("apple-devices"),
            &[
                "ms-windows-store://pdp/?productid=9NP83LWLPZ9K",
                "https://apps.microsoft.com/detail/9np83lwlpz9k",
            ]
        );
        assert_eq!(
            apple_driver_urls("itunes"),
            &["https://www.apple.com/itunes/download/win64"]
        );
    }
}
