//! XwX's signed XCTest runner. Both control and frames use the selected device’s USB connection or paired CoreDevice tunnel.
use http_body_util::{BodyExt, Full, Limited};
use hyper::{body::Bytes, Request};
use plist::{Dictionary, Value as Plist};
use serde_json::{json, Value};
use std::{io::Cursor, path::PathBuf, time::Duration};
use tokio::{net::UnixStream, time::timeout};
type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;
const DEFAULT_BUNDLE: &str = "app.xwxdeck.device.xctrunner";
pub const IMAGE_PORT: u16 = 18102;
pub(super) const CONTROL_PORT: u16 = 18101;

fn bundle_file(device: &str) -> Result<PathBuf> {
    crate::identifier(device).map_err(|e| e.to_string())?;
    let home = std::env::var_os("HOME").ok_or("找不到用户目录")?;
    Ok(PathBuf::from(home)
        .join("Library/Application Support/xwx-deck/device-runners")
        .join(device))
}

pub fn bundle_id(device: &str) -> Result<String> {
    match std::fs::read_to_string(bundle_file(device)?) {
        Ok(id) => Ok(id),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(DEFAULT_BUNDLE.to_owned()),
        Err(e) => Err(e.into()),
    }
}

pub fn managed() -> bool {
    std::env::var_os("XWX_DECK_DEVICE_WORKER").is_some()
}

type HostSocket = std::os::unix::net::UnixStream;

fn exchange(mut message: Dictionary) -> Result<(HostSocket, Dictionary)> {
    use std::io::{Read, Write};
    let mut stream = HostSocket::connect("/var/run/usbmuxd")?;
    stream.set_read_timeout(Some(Duration::from_secs(4)))?;
    stream.set_write_timeout(Some(Duration::from_secs(4)))?;
    message.insert("ProgName".into(), "XwX Deck".into());
    message.insert("ClientVersionString".into(), "XwX Deck".into());
    message.insert("kLibUSBMuxVersion".into(), 3u64.into());
    let mut payload = Vec::new();
    plist::to_writer_xml(&mut payload, &message)?;
    for field in [16 + payload.len() as u32, 1, 8, 1] {
        stream.write_all(&field.to_le_bytes())?;
    }
    stream.write_all(&payload)?;
    let mut header = [0u8; 16];
    stream.read_exact(&mut header)?;
    let size = u32::from_le_bytes(header[..4].try_into()?);
    if !(16..=1_048_576).contains(&size) || header[4..] != [1, 0, 0, 0, 8, 0, 0, 0, 1, 0, 0, 0] {
        return Err("USB 服务返回无效数据".into());
    }
    let mut buffer = vec![0u8; size as usize - 16];
    stream.read_exact(&mut buffer)?;
    Ok((stream, plist::from_reader(Cursor::new(buffer))?))
}

pub(super) fn pair_record(device: &str) -> Result<Option<Dictionary>> {
    let (_, reply) = exchange(Dictionary::from_iter([
        ("MessageType", "ReadPairRecord"),
        ("PairRecordID", device),
    ]))?;
    let Some(data) = reply.get("PairRecordData").and_then(Plist::as_data) else {
        return match reply.get("Number").and_then(Plist::as_unsigned_integer) {
            Some(2) => Ok(None),
            other => Err(format!("USB 服务未返回配对记录（{other:?}）").into()),
        };
    };
    Ok(Some(plist::from_reader(Cursor::new(data))?))
}

pub fn paired(device: &str) -> Result<bool> {
    Ok(pair_record(device)?.is_some())
}

pub fn trusted(device: &str) -> Result<bool> {
    let Some(record) = pair_record(device)? else {
        return Ok(false);
    };
    Ok(
        ["HostID", "SystemBUID", "HostCertificate", "HostPrivateKey"]
            .iter()
            .all(|key| record.contains_key(key)),
    )
}

async fn mux(message: Dictionary) -> Result<(UnixStream, Dictionary)> {
    let (stream, result) = tokio::task::spawn_blocking(move || exchange(message)).await??;
    stream.set_read_timeout(None)?;
    stream.set_write_timeout(None)?;
    stream.set_nonblocking(true)?;
    Ok((UnixStream::from_std(stream)?, result))
}

pub trait DeviceStream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl DeviceStream for UnixStream {}
impl DeviceStream for tokio::net::TcpStream {}

async fn core_device_info(device: &str, command: &str) -> Result<Value> {
    let out = tokio::process::Command::new("/usr/bin/xcrun")
        .args([
            "devicectl",
            "device",
            "info",
            command,
            "--device",
            device,
            "--timeout",
            "6",
            "--json-output",
            "-",
            "--quiet",
        ])
        .kill_on_drop(true)
        .output()
        .await?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr)
            .trim()
            .to_owned()
            .into());
    }
    Ok(serde_json::from_slice(&out.stdout)?)
}

async fn core_device_address(device: &str) -> Result<std::net::Ipv6Addr> {
    let mut data = core_device_info(device, "details").await?;
    let link = &data["result"]["connectionProperties"];
    if matches!(
        link["transportType"].as_str(),
        Some("localNetwork" | "wireless")
    ) && link["pairingState"] == "paired"
        && link["tunnelState"] != "connected"
    {
        // CoreDevice may list a Wi-Fi phone before opening its on-demand tunnel.
        core_device_info(device, "lockState").await?;
        data = core_device_info(device, "details").await?;
    }
    let info = &data["result"];
    let link = &info["connectionProperties"];
    if !info["hardwareProperties"]["udid"]
        .as_str()
        .is_some_and(|id| id.eq_ignore_ascii_case(device))
        || link["pairingState"] != "paired"
        || link["tunnelState"] != "connected"
    {
        return Err("设备通道未连接。请解锁设备，检查局域网连接，或重新插入 USB 数据线。".into());
    }
    Ok(link["tunnelIPAddress"]
        .as_str()
        .ok_or("系统未返回已配对设备的隧道地址")?
        .parse()?)
}

pub async fn wired_id(device: &str) -> Result<Option<u64>> {
    let (_, list) = mux(Dictionary::from_iter([(
        "MessageType",
        Plist::from("ListDevices"),
    )]))
    .await?;
    let id = list
        .get("DeviceList")
        .and_then(Plist::as_array)
        .into_iter()
        .flatten()
        .filter_map(Plist::as_dictionary)
        .find_map(|entry| {
            let props = entry.get("Properties")?.as_dictionary()?;
            (props.get("ConnectionType")?.as_string()? == "USB"
                && props
                    .get("SerialNumber")?
                    .as_string()?
                    .eq_ignore_ascii_case(device))
            .then(|| entry.get("DeviceID")?.as_unsigned_integer())
            .flatten()
        });
    Ok(id)
}

pub async fn tunnel(device: &str, port: u16) -> Result<Box<dyn DeviceStream>> {
    let Some(id) = wired_id(device).await? else {
        if let Some(ip) = crate::ios_wifi::address(device)? {
            return Ok(Box::new(crate::ios_wifi::channel(device, ip, port).await?));
        }
        let address = core_device_address(device).await?;
        let stream = timeout(
            Duration::from_secs(4),
            tokio::net::TcpStream::connect((address, port)),
        )
        .await??;
        return Ok(Box::new(stream));
    };
    let (stream, reply) = mux(Dictionary::from_iter([
        ("MessageType", Plist::from("Connect")),
        ("DeviceID", id.into()),
        ("PortNumber", u64::from(port.to_be()).into()),
    ]))
    .await?;
    if reply.get("Number").and_then(Plist::as_unsigned_integer) != Some(0) {
        return Err("手机上的 XwX Phone尚未就绪".into());
    }
    Ok(Box::new(stream))
}

pub async fn request(device: &str, method: &str, path: &str, data: Option<Value>) -> Result<Value> {
    timeout(Duration::from_secs(25), async {
        let stream = tunnel(device, CONTROL_PORT).await?;
        let (mut sender, connection) =
            hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream)).await?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        let body = data.map(|v| v.to_string()).unwrap_or_default();
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "localhost")
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(body)))?;
        let res = sender.send_request(req).await?;
        let status = res.status();
        let body = Limited::new(res.into_body(), 32 * 1024 * 1024)
            .collect()
            .await?
            .to_bytes();
        if path == "/wda/shutdown" && status.is_success() && body.as_ref() == b"Shutting down" {
            return Ok(Value::Null);
        }
        let res: Value = serde_json::from_slice(&body)?;
        if !status.is_success() || res["value"].get("error").is_some() {
            return Err(format!(
                "手机执行失败（{status}）：{}",
                res["value"]["message"].as_str().unwrap_or("未返回原因")
            )
            .into());
        }
        Ok(res["value"].clone())
    })
    .await?
}

pub async fn running(device: &str) -> bool {
    request(device, "GET", "/status", None)
        .await
        .is_ok_and(|v| {
            bundle_id(device).is_ok_and(|id| v["build"]["productBundleIdentifier"] == id)
        })
}

fn launch_error(reason: &str) -> String {
    if reason.contains("invalid code signature")
        || reason.contains("profile has not been explicitly trusted")
    {
        return "iPhone 拒绝启动 XwX Phone。请在手机的「设置 → 通用 → VPN 与设备管理」中查看开发者 App。若列出 XwX Phone 的开发者，点「信任」，再回到电脑点「重试启动」。已信任仍失败，请联系签包人检查签名。".into();
    }
    if reason.to_ascii_lowercase().contains("locked") {
        return "请解锁 iPhone，然后点「重试启动」。".into();
    }
    let brief = reason
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("手机未返回原因");
    format!(
        "无法启动 XwX Phone：{}",
        brief.trim_start_matches("ERROR: ")
    )
}

pub async fn unlock_if_locked(device: &str) {
    if request(device, "GET", "/wda/locked", None).await.ok() == Some(Value::Bool(true)) {
        let _ = request(device, "POST", "/wda/unlock", Some(json!({}))).await;
    }
}

fn reported_wifi(status: &Value, bundle: &str) -> Option<std::net::IpAddr> {
    if status["build"]["productBundleIdentifier"] != bundle {
        return None;
    }
    let ip: std::net::Ipv4Addr = status["ios"]["ip"].as_str()?.parse().ok()?;
    (!ip.is_unspecified() && !ip.is_loopback() && !ip.is_multicast() && !ip.is_broadcast())
        .then_some(ip.into())
}

/// A cable attachment is the source of device identity. Check its generation on both
/// sides of the status request so an unplug during the read cannot register a LAN reply.
async fn learn_wifi(device: &str) -> Result<()> {
    let Some(usb) = wired_id(device).await? else {
        return Ok(());
    };
    let status = request(device, "GET", "/status", None).await?;
    if let Some(ip) = reported_wifi(&status, &bundle_id(device)?) {
        if wired_id(device).await? == Some(usb) && trusted(device)? {
            crate::ios_wifi::save_address(device, ip).await?;
        }
    } else if status["build"]["productBundleIdentifier"] != bundle_id(device)? {
        return Err("手机尚未运行 XwX Phone".into());
    }
    Ok(())
}

pub async fn prepare_wifi(device: &str) -> Result<&'static str> {
    let usage = crate::helper_usage::active(device).await?;
    let update = crate::helper_usage::address_update(device).await?;
    let setting = crate::usb_pair::enable_wireless(device).map_err(|e| e.to_string())?;
    if wired_id(device).await?.is_none() {
        return Err("USB 已断开".into());
    }
    let was_running = running(device).await;
    if !was_running {
        // The normal setup flow installs the signed helper and calls ensure afterwards.
        let step = crate::mcp::ios_setup(device).map_err(|e| e.to_string())?;
        if !matches!(step.as_str(), "ready" | "start_helper") {
            return Ok(setting);
        }
        launch(device).await?;
    }
    let learned = learn_wifi(device).await;
    drop(update);
    drop(usage);
    if !was_running {
        stop_if_idle(device).await?;
    }
    learned?;
    Ok(setting)
}

pub async fn stop_if_idle(device: &str) -> Result<()> {
    let Some(_idle) = crate::helper_usage::idle(device)? else {
        return Ok(());
    };
    let stopped = stop_helper(device).await;
    let closed = crate::ios_wifi::close_existing(device).await;
    stopped.and(closed)
}

pub async fn stop_helper(device: &str) -> Result<()> {
    if running(device).await {
        request(device, "GET", "/wda/shutdown", None).await?;
        return Ok(());
    }
    // The helper may still be bound to its previous transport after a cable switch.
    if wired_id(device).await?.is_none() && crate::ios_wifi::address(device)?.is_some() {
        return crate::ios_wifi::stop_runner(device).await;
    }
    let apps = crate::mcp::runner_apps(device).map_err(|e| e.to_string())?;
    let bundle = bundle_id(device)?;
    let Some(dir) = apps["result"]["apps"]
        .as_array()
        .and_then(|apps| apps.iter().find(|a| a["bundleIdentifier"] == bundle))
        .and_then(|a| a["url"].as_str())
    else {
        return Ok(());
    };
    let procs = core_device_info(device, "processes").await?;
    for proc in procs["result"]["runningProcesses"]
        .as_array()
        .ok_or("系统未返回进程列表")?
    {
        if proc["executable"]
            .as_str()
            .is_some_and(|exe| runner_in(dir, exe))
        {
            let pid = proc["processIdentifier"]
                .as_u64()
                .ok_or("系统未返回助手进程编号")?;
            let out = tokio::process::Command::new("/usr/bin/xcrun")
                .args([
                    "devicectl",
                    "device",
                    "process",
                    "terminate",
                    "--device",
                    device,
                    "--pid",
                    &pid.to_string(),
                    "--timeout",
                    "8",
                    "--quiet",
                ])
                .output()
                .await?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr)
                    .trim()
                    .to_owned()
                    .into());
            }
        }
    }
    Ok(())
}

pub(super) fn runner_in(dir: &str, executable: &str) -> bool {
    let normalize = |s: &str| {
        s.trim_start_matches("file://")
            .trim_start_matches("/private")
            .trim_end_matches('/')
            .to_owned()
    };
    let dir = normalize(dir);
    !dir.is_empty()
        && std::path::Path::new(&normalize(executable)).parent() == Some(std::path::Path::new(&dir))
}

pub async fn ensure(device: &str) -> Result<()> {
    let _update = crate::helper_usage::address_update(device).await?;
    if wired_id(device).await?.is_some() {
        if let Err(e) = crate::usb_pair::enable_wireless(device) {
            eprintln!("开启无线连接：{e}");
        }
    }
    if !running(device).await {
        launch(device).await?;
    }
    if let Err(e) = learn_wifi(device).await {
        eprintln!("记录无线地址：{e}");
    }
    unlock_if_locked(device).await;
    Ok(())
}

/// Relaunch XwX Phone even when it still answers `/status`.
/// A runner whose screen capture has hung keeps answering status but never sends frames.
pub async fn restart(device: &str) -> Result<()> {
    launch(device).await
}

/// Restart the phone. Used only after relaunching XwX Phone did not restore the picture.
pub async fn reboot(device: &str) -> Result<()> {
    let out = tokio::process::Command::new("/usr/bin/xcrun")
        .args([
            "devicectl",
            "device",
            "reboot",
            "--device",
            device,
            "--timeout",
            "30",
        ])
        .output()
        .await?;
    if !out.status.success() {
        let reason = String::from_utf8_lossy(&out.stderr);
        let brief = reason
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("手机未返回原因");
        return Err(format!("无法重启手机：{}", brief.trim_start_matches("ERROR: ")).into());
    }
    Ok(())
}

pub(super) fn runner_environment(bind: &str, bundle: &str) -> Value {
    json!({"USE_PORT":CONTROL_PORT.to_string(),"USE_IP":bind,"MJPEG_SERVER_PORT":IMAGE_PORT.to_string(),
        "MJPEG_SERVER_FRAMERATE":"12","MJPEG_SERVER_SCALING_FACTOR":"60","WDA_PRODUCT_BUNDLE_IDENTIFIER":bundle})
}

async fn launch(device: &str) -> Result<()> {
    let bind = match wired_id(device).await? {
        Some(_) => "127.0.0.1".to_owned(),
        None => {
            if let Some(ip) = crate::ios_wifi::address(device)? {
                crate::ios_wifi::launch(device, ip).await?;
                return wait_for_runner(device).await;
            }
            core_device_address(device).await?.to_string()
        }
    };
    let bundle = bundle_id(device)?;
    let env = runner_environment(&bind, &bundle).to_string();
    let out = tokio::process::Command::new("/usr/bin/xcrun")
        .args([
            "devicectl",
            "device",
            "process",
            "launch",
            "--device",
            device,
            "--no-activate",
            "--terminate-existing",
            "--timeout",
            "20",
            "--environment-variables",
            &env,
            &bundle,
        ])
        .output()
        .await?;
    if !out.status.success() {
        let reason = String::from_utf8_lossy(&out.stderr);
        eprintln!("XwX Phone 启动失败：{reason}");
        return Err(launch_error(&reason).into());
    }
    wait_for_runner(device).await
}

async fn wait_for_runner(device: &str) -> Result<()> {
    for _ in 0..50 {
        if running(device).await {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Err("XwX Phone 已启动，但没有响应。手机的测试服务可能卡住，可重启手机后再连接。".into())
}

pub async fn install(device: &str) -> Result<()> {
    let ipa = std::env::var_os("XWX_PHONE_INSTALL_PACKAGE")
        .map(PathBuf::from)
        .ok_or("尚未下载 XwX Phone")?;
    let dest = tempfile::tempdir()?;
    let out = tokio::process::Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(ipa)
        .arg(dest.path())
        .output()
        .await?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned().into());
    }
    let mut apps = std::fs::read_dir(dest.path().join("Payload"))?
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .filter(|e| {
            e.file_type().is_ok_and(|t| t.is_dir())
                && e.path().extension().is_some_and(|ext| ext == "app")
        });
    let app = apps.next().ok_or("IPA 中没有找到手机助手")?.path();
    if apps.next().is_some() {
        return Err("请选择仅包含一个手机助手的 IPA".into());
    }
    let info = Plist::from_file(app.join("Info.plist"))?;
    let info = info.as_dictionary().ok_or("无效的手机助手 Info.plist")?;
    let bundle = info
        .get("CFBundleIdentifier")
        .and_then(Plist::as_string)
        .filter(|id| {
            id.ends_with(".xctrunner")
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        })
        .ok_or("请选择已签名的 WebDriverAgent Runner IPA")?;
    if info.get("CFBundleExecutable").and_then(Plist::as_string)
        != Some("WebDriverAgentRunner-Runner")
    {
        return Err("请选择 WebDriverAgentRunner 测试助手".into());
    }
    let out = tokio::process::Command::new("/usr/bin/xcrun")
        .args([
            "devicectl",
            "device",
            "install",
            "app",
            "--device",
            device,
            "--timeout",
            "90",
        ])
        .arg(&app)
        .output()
        .await?;
    if !out.status.success() {
        return Err(format!(
            "XwX Phone 安装失败。请检查该设备是否包含在签名描述文件中。{}",
            String::from_utf8_lossy(&out.stderr).trim()
        )
        .into());
    }
    let file = bundle_file(device)?;
    let dir = file.parent().ok_or("手机助手目录无效")?;
    std::fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    std::io::Write::write_all(temp.as_file_mut(), bundle.as_bytes())?;
    temp.persist(file)?;
    ensure(device).await
}

pub async fn session(device: &str, app: Option<&str>) -> Result<String> {
    let mut caps = json!({"shouldWaitForQuiescence":false,"shouldTerminateApp":false});
    if let Some(app) = app {
        caps["bundleId"] = json!(app);
    }
    let value = request(
        device,
        "POST",
        "/session",
        Some(json!({"capabilities":{"alwaysMatch":caps}})),
    )
    .await?;
    Ok(value["sessionId"]
        .as_str()
        .ok_or("手机没有返回控制会话")?
        .to_owned())
}

pub async fn action(device: &str, id: &str, op: &str, args: &Value) -> Result<Value> {
    let base = format!("/session/{id}");
    let coord = |key: &str| {
        args[key]
            .as_f64()
            .filter(|p| p.is_finite() && *p >= 0.)
            .ok_or_else(|| format!("坐标无效：{key}"))
    };
    let (method, path, body) = match op {
        "tap" => (
            "POST",
            "/wda/tap",
            Some(json!({"x":coord("x")?,"y":coord("y")?})),
        ),
        "swipe" => (
            "POST",
            "/wda/dragfromtoforduration",
            Some(
                json!({"fromX":coord("x")?,"fromY":coord("y")?,"toX":coord("endX")?,"toY":coord("endY")?,"duration":args["duration"].as_f64().unwrap_or(0.35).clamp(0.05,5.)}),
            ),
        ),
        "hold" => (
            "POST",
            "/wda/touchAndHold",
            Some(
                json!({"x":coord("x")?,"y":coord("y")?,"duration":args["duration"].as_f64().unwrap_or(0.7).clamp(0.1,5.)}),
            ),
        ),
        "input" => (
            "POST",
            "/wda/keys",
            Some(json!({"value":[args["text"].as_str().ok_or("请输入文本")?]})),
        ),
        "observe" => ("GET", "/source", None),
        "close" => ("DELETE", "", None),
        "activate" => (
            "POST",
            "/wda/apps/activate",
            Some(json!({"bundleId":args["app"].as_str().ok_or("缺少应用标识")?})),
        ),
        "home" => return request(device, "POST", "/wda/homescreen", Some(json!({}))).await,
        _ => return Err("未知手机操作".into()),
    };
    request(device, method, &format!("{base}{path}"), body).await
}

/// The receipt uses the same logical points as the command sent to XCTest.
pub async fn desktop(device: &str, op: &str, data: &Value, receipt: &mut Value) -> Result<Value> {
    let _lease = crate::activity::Lease::claim(device, "XwX Deck", "工作台操作")
        .map_err(|e| e.to_string())?;
    ensure(device).await?;
    let mut args = data.clone();
    if matches!(op, "tap" | "swipe" | "hold") {
        let size = request(device, "GET", "/window/size", None).await?;
        receipt["screen"] = json!({"width":size["width"], "height":size["height"], "unit":"pt"});
        for (key, axis) in [
            ("x", "width"),
            ("y", "height"),
            ("endX", "width"),
            ("endY", "height"),
        ] {
            if let Some(v) = args[key].as_f64() {
                let extent = size[axis]
                    .as_f64()
                    .filter(|n| *n >= 1.)
                    .ok_or("无法读取设备屏幕尺寸")?;
                args[key] = json!((v.clamp(0., 1.) * (extent - 1.)).round() as i64);
            }
        }
        receipt["from"] = json!({"x":args["x"], "y":args["y"]});
        if op == "swipe" {
            receipt["to"] = json!({"x":args["endX"], "y":args["endY"]});
        }
    }
    let id = session(device, None).await?;
    let result = action(device, &id, op, &args).await;
    let closed = action(device, &id, "close", &Value::Null).await;
    let value = result?;
    closed?;
    Ok(value)
}

#[cfg(test)]
mod wifi_tests {
    use super::*;

    #[test]
    fn records_the_signed_helpers_wifi_interface_only() {
        let status =
            |bundle, ip| json!({"build":{"productBundleIdentifier":bundle},"ios":{"ip":ip}});
        assert_eq!(
            reported_wifi(&status(DEFAULT_BUNDLE, "10.1.2.3"), DEFAULT_BUNDLE),
            Some([10, 1, 2, 3].into())
        );
        for ip in ["0.0.0.0", "127.0.0.1", "255.255.255.255", "224.0.0.1", ""] {
            assert_eq!(
                reported_wifi(&status(DEFAULT_BUNDLE, ip), DEFAULT_BUNDLE),
                None
            );
        }
        assert_eq!(
            reported_wifi(&status("other.runner", "10.1.2.3"), DEFAULT_BUNDLE),
            None
        );
    }

    #[test]
    fn stop_targets_only_executables_in_the_selected_installation() {
        let app = "file:///private/var/uuid/XwXDevice.app/";
        assert!(runner_in(app, "/var/uuid/XwXDevice.app/Runner"));
        assert!(!runner_in(app, "/var/other/XwXDevice.app/Runner"));
        assert!(!runner_in(app, "/var/uuid/XwXDevice.app.old/Runner"));
    }
}
