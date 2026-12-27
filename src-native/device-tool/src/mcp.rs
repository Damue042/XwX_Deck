//! MCP over stdio for the device selected in Deck. Each client owns its driver session.
use crate::activity::Lease;
use crate::{Result, Server};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::Method;
use serde_json::{json, Value};
use std::io::{self, Write};
use std::process::Command;
use tokio::io::AsyncBufReadExt;

/// Tools served through the Appium driver, used for Android and for iOS outside the managed USB path.
fn tools() -> Value {
    let text = json!({"type":"string","minLength":1});
    let at = json!({"type":"object","properties":{"x":{"type":"integer","minimum":0},"y":{"type":"integer","minimum":0}},"required":["x","y"],"additionalProperties":false});
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}});
    json!({"tools":[
        tool("begin", "开始任务并打开应用。app 填 Bundle ID 或安卓包名，安卓还需要 activity。", json!({"task":text,"app":text,"activity":text}), &["app"]),
        tool("screen", "读取当前界面的控件树，image 为 true 时只返回截图。", json!({"image":{"type":"boolean"}}), &[]),
        tool("tap", "点击坐标，单位与控件树一致。", json!({"x":{"type":"integer","minimum":0},"y":{"type":"integer","minimum":0}}), &["x", "y"]),
        tool("swipe", "从 from 滑动到 to。", json!({"from":at,"to":at}), &["from", "to"]),
        tool("type", "在当前焦点输入框中输入文字。", json!({"text":text}), &["text"]),
        tool("finish", "结束任务并释放手机。", json!({"summary":{"type":"string"}}), &[]),
    ]})
}

fn string<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("缺少参数 {key}").into())
}

fn runner_apps_filter(device: &str) -> String {
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut filter = "name == 'WebDriverAgentRunner-Runner' OR name == 'XwX Phone' OR bundleIdentifier == 'app.xwxdeck.device.xctrunner' OR bundleIdentifier BEGINSWITH 'app.xwxdeck.device.xctrunner.'".to_owned();
    #[cfg(not(target_os = "macos"))]
    let _ = device;
    #[cfg(target_os = "macos")]
    for custom in [
        crate::ios_control::configured_bundle(),
        crate::ios_control::remembered_bundle(device),
    ]
    .into_iter()
    .flatten()
    {
        if custom
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
        {
            filter.push_str(&format!(" OR bundleIdentifier == '{custom}'"));
        }
    }
    filter
}

#[cfg(target_os = "macos")]
pub(super) fn find_helper_app<'a>(device: &str, list: &'a Value) -> Option<&'a Value> {
    let apps = list["result"]["apps"].as_array()?;
    let target = crate::ios_control::select_helper_bundle_for(
        Some(device),
        apps.iter()
            .filter_map(|app| app["bundleIdentifier"].as_str()),
    )?;
    apps.iter()
        .find(|app| app["bundleIdentifier"].as_str() == Some(target))
}

pub(super) fn runner_apps(device: &str) -> Result<Value> {
    let filter = runner_apps_filter(device);
    let output = Command::new("xcrun")
        .args([
            "devicectl",
            "device",
            "info",
            "apps",
            "--device",
            device,
            "--include-internal-apps",
            "--filter",
            &filter,
            "--json-output",
            "/dev/stdout",
            "--quiet",
        ])
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr)
            .trim()
            .to_string()
            .into());
    }
    let list: Value = serde_json::from_slice(&output.stdout)?;
    Ok(list)
}

fn installed_runner(device: &str) -> Result<Option<String>> {
    let list = runner_apps(device)?;
    let ids: Vec<_> = list["result"]["apps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["bundleIdentifier"].as_str()?.strip_suffix(".xctrunner"))
        .collect();
    if let Ok(target) = std::env::var("XWX_WDA_BUNDLE") {
        if !target.is_empty() {
            return Ok(ids.contains(&target.as_str()).then_some(target));
        }
    }
    #[cfg(target_os = "macos")]
    if crate::ios_control::managed() {
        return Ok(ids
            .contains(&"app.xwxdeck.device")
            .then(|| "app.xwxdeck.device".to_owned()));
    }
    match ids.as_slice() {
        [id] => Ok(Some((*id).to_owned())),
        [] => Ok(None),
        _ => Err("设备上有多个 WebDriverAgent，请用 XWX_WDA_BUNDLE 指定本次使用的组件。".into()),
    }
}

fn driver_path(home: &std::path::Path) -> Result<std::ffi::OsString> {
    let mut paths =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect::<Vec<_>>();
    paths.extend([
        home.join(".local/bin"),
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
        "/usr/bin".into(),
    ]);
    Ok(std::env::join_paths(paths)?)
}

#[cfg(target_os = "macos")]
fn driver_transport_unavailable(device: &str, version: &str) -> bool {
    if !cfg!(target_os = "macos") || std::env::var_os("XWX_DEVICE_SERVER").is_some() {
        return false;
    }
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else {
        return false;
    };
    let driver = home.join("Library/Application Support/XwX Device Tool/deps/drivers/node_modules/appium-xcuitest-driver");
    let Ok(path) = driver_path(&home) else {
        return false;
    };
    let supports_tunnel = version
        .split('.')
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .is_some_and(|n| n >= 18);
    Command::new("node")
        .current_dir(driver)
        .env("PATH", path)
        .args([
            "--input-type=module",
            "-e",
            include_str!("ios-transport-probe.mjs"),
            device,
            if supports_tunnel { "true" } else { "false" },
        ])
        .output()
        .is_ok_and(|out| out.status.code() == Some(1))
}

/// 低于此版本的 XwX Phone 不能继续使用，必须更新。
#[cfg(any(test, target_os = "macos"))]
const MIN_COMPATIBLE_HELPER_VERSION: u32 = 1;
/// 当前随 Deck 发布的 XwX Phone 版本（CFBundleVersion）。
#[cfg(any(test, target_os = "macos"))]
const LATEST_HELPER_VERSION: u32 = 6;

#[cfg(any(test, target_os = "macos"))]
fn helper_step(version: Option<&str>) -> &'static str {
    let Some(version) = version else {
        return "install_helper";
    };
    let version = version.parse::<u32>().unwrap_or(0);
    if version < MIN_COMPATIBLE_HELPER_VERSION {
        "update_helper_required"
    } else if version < LATEST_HELPER_VERSION {
        "update_helper"
    } else {
        "ready"
    }
}

pub fn ios_setup(device: &str) -> Result<String> {
    crate::identifier(device)?;
    let output = Command::new("xcrun")
        .args([
            "devicectl",
            "device",
            "info",
            "details",
            "--device",
            device,
            "--json-output",
            "/dev/stdout",
            "--quiet",
            "--timeout",
            "10",
        ])
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr)
            .trim()
            .to_owned()
            .into());
    }
    let info: Value = serde_json::from_slice(&output.stdout)?;
    let info = &info["result"];
    let paired = info["connectionProperties"]["pairingState"]
        .as_str()
        .ok_or("未取得设备配对状态")?;
    if paired != "paired" {
        return Ok(
            if info["connectionProperties"]["transportType"] == "wired" {
                "usb_trust"
            } else {
                "trust"
            }
            .into(),
        );
    }
    if info["deviceProperties"]["developerModeStatus"] == "disabled" {
        return Ok("developer_mode".into());
    }
    #[cfg(target_os = "macos")]
    let usb_trust = if crate::ios_control::managed() {
        info["connectionProperties"]["transportType"] == "wired"
            && !crate::ios_control::trusted(device).map_err(|e| e.to_string())?
    } else {
        driver_transport_unavailable(
            device,
            info["deviceProperties"]["osVersionNumber"]
                .as_str()
                .unwrap_or(""),
        )
    };
    #[cfg(not(target_os = "macos"))]
    let usb_trust = false;
    if usb_trust {
        return Ok("usb_trust".into());
    }
    #[cfg(target_os = "macos")]
    if crate::ios_control::managed() {
        let list = runner_apps(device)?;
        if list["result"]["apps"].as_array().is_none() {
            return Err("未取得手机应用清单".into());
        }
        let app = find_helper_app(device, &list);
        let step = helper_step(app.map(|a| a["bundleVersion"].as_str().unwrap_or("")));
        if step == "update_helper"
            && app
                .and_then(|a| a["bundleIdentifier"].as_str())
                .is_some_and(crate::ios_control::is_custom_helper_bundle)
        {
            return Ok("ready".into());
        }
        return Ok(step.into());
    }
    Ok(if installed_runner(device)?.is_some() {
        "ready"
    } else {
        "install_helper"
    }
    .into())
}

pub fn pair_ios(device: &str) -> Result<()> {
    crate::identifier(device)?;
    let output = Command::new("xcrun")
        .args([
            "devicectl",
            "manage",
            "pair",
            "--device",
            device,
            "--timeout",
            "90",
        ])
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "配对失败，请解锁手机并确认信任。{}",
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into());
    }
    Ok(())
}

const DECK_WDA_BUNDLE: &str = "app.xwxdeck.device.WebDriverAgentRunner";

fn ios_caps(device: &str, app: &str, wda: &str, team: Option<String>) -> Result<Value> {
    let mut caps = xcuitest_caps(device, app)?;
    caps["appium:updatedWDABundleId"] = json!(wda);
    if let Some(team) = team {
        caps["appium:xcodeOrgId"] = json!(team);
        caps["appium:xcodeSigningId"] = json!("Apple Development");
    } else {
        caps["appium:usePreinstalledWDA"] = json!(true);
    }
    Ok(caps)
}

fn xcuitest_caps(device: &str, app: &str) -> Result<Value> {
    let port = std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port();
    Ok(
        json!({"platformName":"iOS","appium:automationName":"XCUITest","appium:udid":device,
        "appium:bundleId":app,"appium:wdaLocalPort":port,
        "appium:noReset":true,"appium:shouldTerminateApp":false,"appium:waitForIdleTimeout":0,
        "appium:newCommandTimeout":300}),
    )
}

#[cfg(target_os = "macos")]
fn legacy_ios_version(version: &str) -> bool {
    let mut parts = version.split('.');
    let major = parts.next().and_then(|part| part.parse::<u32>().ok());
    let minor = parts
        .next()
        .map_or(Some(0), |part| part.parse::<u32>().ok());
    matches!(
        (major, minor),
        (Some(16), Some(_)) | (Some(17), Some(0..=3))
    )
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn selects_usb_wda_only_for_ios_16_through_17_3() {
    for version in ["16.0", "16.7.12", "17.0", "17.3.1"] {
        assert!(legacy_ios_version(version), "{version}");
    }
    for version in ["", "15.7.9", "17.4", "18.6.2", "27.2.1", "17-invalid"] {
        assert!(!legacy_ios_version(version), "{version}");
    }
}

#[cfg(target_os = "macos")]
pub async fn legacy_usb_wda_status(device: &str) -> Result<Value> {
    if crate::ios_control::wired_id(device)
        .await
        .map_err(|error| error.to_string())?
        .is_none()
    {
        return Err("请通过 USB 连接 iPhone 或 iPad。".into());
    }
    let device = device.to_owned();
    let read = tokio::task::spawn_blocking(move || -> std::result::Result<String, String> {
        if !crate::ios_control::trusted(&device).map_err(|error| error.to_string())? {
            return Err("请在手机上信任这台 Mac。".into());
        }
        crate::usb_pair::product_version(&device).map_err(|error| error.to_string())
    });
    let version = tokio::time::timeout(std::time::Duration::from_secs(5), read)
        .await
        .map_err(|_| "读取 USB 设备版本超时。")???;
    Ok(json!({"os": version, "transport": "usb", "legacyWda": legacy_ios_version(&version)}))
}

fn signing_team() -> String {
    std::env::var("XWX_TEAM_ID").unwrap_or_else(|_| "H4Y7S9CQT7".into())
}

pub async fn repair_ios(device: &str) -> Result<()> {
    crate::identifier(device)?;
    let _lease = crate::activity::Lease::claim(device, "XwX Deck", "重新配置设备")?;
    let mut setup = ios_setup(device)?;
    if setup == "trust" {
        pair_ios(device)?;
        setup = ios_setup(device)?;
    }
    if setup == "usb_trust" {
        return Err("USB 控制通道尚未就绪。请回到连接引导，在手机上确认信任后重试。".into());
    }
    if setup == "developer_mode" {
        return Err("请在手机的设置中开启开发者模式，重启并解锁后重试。".into());
    }
    #[cfg(target_os = "macos")]
    if crate::ios_control::managed() {
        crate::ios_control::install(device)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    let mut server = Server::local()?;
    let mut driver = None;
    ensure_driver(&mut server, &mut driver).await?;
    let wda = installed_runner(device)?.unwrap_or_else(|| {
        std::env::var("XWX_WDA_BUNDLE").unwrap_or_else(|_| DECK_WDA_BUNDLE.into())
    });
    let caps = ios_caps(device, "com.apple.Preferences", &wda, Some(signing_team()))?;
    let session = server.open(caps).await?;
    let status = server
        .session(&session, Method::GET, "/window/rect", None)
        .await;
    let closed = server.session(&session, Method::DELETE, "", None).await;
    let rect = status?;
    closed?;
    if rect["width"].as_u64().unwrap_or(0) == 0 || installed_runner(device)?.is_none() {
        return Err("设备未报告可用的控制画面或已安装的测试组件，请重试。".into());
    }
    Ok(())
}

struct OwnedDriver(std::process::Child);
impl Drop for OwnedDriver {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn ensure_driver(server: &mut Server, owned: &mut Option<OwnedDriver>) -> Result<()> {
    let error = match server.request(Method::GET, "status", None).await {
        Ok(_) => return Ok(()),
        Err(e) => e,
    };
    if !cfg!(target_os = "macos") || std::env::var_os("XWX_DEVICE_SERVER").is_some() {
        return Err(format!("无法连接本机驱动。{error}").into());
    }
    let home = std::path::PathBuf::from(std::env::var_os("HOME").ok_or("缺少用户目录")?);
    let deps = home.join("Library/Application Support/XwX Device Tool/deps");
    let cli = deps.join("node_modules/.bin/appium");
    if !cli.is_file() {
        return Err("请先通过 XwX Device Tool 安装本机 Appium 驱动。".into());
    }
    let port = std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port();
    let mut driver = OwnedDriver(
        Command::new(cli)
            .args([
                "--address",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--log-level",
                "warn",
            ])
            .env("PATH", driver_path(&home)?)
            .env("APPIUM_HOME", deps.join("drivers"))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::inherit())
            .spawn()?,
    );
    let mut private = Server::local()?;
    private
        .url
        .set_port(Some(port))
        .map_err(|_| "无法设置本机驱动端口")?;
    for _ in 0..100 {
        if let Some(status) = driver.0.try_wait()? {
            return Err(format!("本机驱动启动失败 {status}").into());
        }
        if private.request(Method::GET, "status", None).await.is_ok() {
            *server = private;
            *owned = Some(driver);
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Err("本机驱动启动超时".into())
}

struct Phone<'a> {
    server: Server,
    platform: &'a str,
    device: &'a str,
    session: Option<String>,
    agent: String,
    #[cfg(target_os = "macos")]
    legacy_usb_wda: bool,
    #[cfg(target_os = "macos")]
    usb: Option<crate::ios_tools::Session>,
    #[cfg(target_os = "macos")]
    home_watch: Option<tokio::task::JoinHandle<()>>,
    #[cfg(windows)]
    core: Option<crate::ios_core_mcp::Phone>,
    driver: Option<OwnedDriver>,
    lease: Option<Lease>,
}
impl Phone<'_> {
    /// Deck's worker drives XwX Phone directly over the selected USB cable, without Appium.
    #[cfg(target_os = "macos")]
    fn managed_usb(&self) -> bool {
        self.platform == "ios" && crate::ios_control::managed() && !self.legacy_usb_wda
    }
    fn tools(&self) -> Value {
        #[cfg(windows)]
        if self.core.is_some() {
            return crate::ios_core_mcp::tools();
        }
        #[cfg(target_os = "macos")]
        if self.managed_usb() {
            return json!({"tools": crate::ios_tools::definitions()});
        }
        tools()
    }
    fn physical_ios_caps(&self, app: &str) -> Result<Value> {
        #[cfg(target_os = "macos")]
        if self.legacy_usb_wda {
            let wda = std::env::var("XWX_WDA_BUNDLE").unwrap_or_else(|_| DECK_WDA_BUNDLE.into());
            return ios_caps(self.device, app, &wda, Some(signing_team()));
        }
        let wda = installed_runner(self.device)?
            .ok_or("请在 Deck 的「真机调试」中选择这台手机，然后点击「安装」以安装 XwX Phone。")?;
        let team = if cfg!(target_os = "macos") && wda == DECK_WDA_BUNDLE {
            Some(signing_team())
        } else {
            std::env::var("XWX_TEAM_ID").ok()
        };
        ios_caps(self.device, app, &wda, team)
    }
    async fn release(&mut self) -> Result<()> {
        #[cfg(windows)]
        if let Some(core) = &mut self.core {
            core.close(self.device).await;
            self.lease = None;
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        if let Some(usb) = self.usb.take() {
            if let Some(watch) = self.home_watch.take() {
                watch.abort();
                let _ = watch.await;
            }
            let stopped_on_phone =
                crate::ios_control::phone_home(self.device, json!({"agent": null})).await
                    == Some(true);
            let closed = if stopped_on_phone {
                Ok(())
            } else {
                usb.close().await
            };
            drop(usb);
            let stopped = if stopped_on_phone {
                Ok(())
            } else {
                crate::ios_control::stop_if_idle(self.device).await
            };
            self.lease = None;
            closed.and(stopped).map_err(|e| e.to_string())?;
            return Ok(());
        }
        if let Some(id) = &self.session {
            self.server.session(id, Method::DELETE, "", None).await?;
            self.session = None;
            self.lease = None;
        }
        Ok(())
    }

    async fn call(&mut self, name: &str, args: &Value) -> Result<Value> {
        let text = |s: String| json!({"content":[{"type":"text","text":s}]});
        if name == "finish" {
            self.release().await?;
            return Ok(text("ok 任务已结束，手机已释放".into()));
        }
        #[cfg(windows)]
        if let Some(core) = &mut self.core {
            if name == "begin" {
                if self.lease.is_some() {
                    return Err("当前任务还没结束，请先调用 finish。".into());
                }
                let title = args["task"]
                    .as_str()
                    .or(args["app"].as_str())
                    .unwrap_or("MCP 任务");
                let lease = Lease::claim(self.device, &self.agent, title)?;
                core.begin(self.device, args["app"].as_str()).await?;
                self.lease = Some(lease);
                return Ok(text("已连接 iPhone。".into()));
            }
            return core.call(self.device, name, args).await;
        }
        #[cfg(target_os = "macos")]
        if self.managed_usb() {
            if name == "begin" {
                if self.usb.is_some() {
                    return Err("当前任务还没结束，请先调用 finish。".into());
                }
                let app = args["app"].as_str().filter(|s| !s.is_empty());
                let task = args["task"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or(app)
                    .unwrap_or("MCP 任务");
                let lease = Lease::claim(self.device, &self.agent, task)?;
                let mut usb = match crate::ios_tools::Session::open(self.device, app).await {
                    Ok(usb) => usb,
                    Err(error) => {
                        if let Err(cleanup) = crate::ios_control::stop_if_idle(self.device).await {
                            return Err(format!("{error}；关闭助手失败：{cleanup}").into());
                        }
                        return Err(error.to_string().into());
                    }
                };
                let screen = usb
                    .call(
                        "screen",
                        &json!({"wait_ms": if app.is_some() { 1200 } else { 0 }}),
                    )
                    .await;
                let marker = lease.stop_marker();
                let device = self.device.to_owned();
                let agent = self.agent.clone();
                self.home_watch = Some(tokio::spawn(async move {
                    let agent = if agent.to_ascii_lowercase().contains("codex") {
                        "Codex".into()
                    } else {
                        agent
                    };
                    let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
                    loop {
                        interval.tick().await;
                        if crate::ios_control::phone_home(&device, json!({"agent": agent})).await
                            == Some(true)
                        {
                            if let Err(error) = std::fs::write(&marker, []) {
                                eprintln!("记录 iPhone 的停止请求失败：{error}");
                            }
                            return;
                        }
                    }
                }));
                self.usb = Some(usb);
                self.lease = Some(lease);
                return screen.map_err(|e| e.to_string().into());
            }
            let usb = self.usb.as_mut().ok_or("请先调用 begin")?;
            if let ("ask" | "hand_over", Some(lease)) = (name, &self.lease) {
                let hand_over = name == "hand_over";
                let (kind, key) = if hand_over {
                    ("handoff", "reason")
                } else {
                    ("approval", "question")
                };
                let words = args[key]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| format!("缺少 {key}"))?;
                let (id, reply) = lease
                    .ask(
                        kind,
                        words,
                        args["details"].as_str().unwrap_or(""),
                        args["ask_id"].as_str(),
                    )
                    .await?;
                let Some(reply) = reply else {
                    return Ok(text(format!("ask_pending ask_id={id}\n用户还没有在 XwX Deck 中回应。用相同参数加上 ask_id 再调用一次即可继续等待。")));
                };
                let note = reply["note"]
                    .as_str()
                    .filter(|n| !n.is_empty())
                    .map(|n| format!("\n备注：{n}"))
                    .unwrap_or_default();
                if !hand_over {
                    return Ok(text(format!(
                        "{}{note}",
                        if reply["approved"] == true {
                            "approved"
                        } else {
                            "declined"
                        }
                    )));
                }
                let screen = usb
                    .call("screen", &json!({}))
                    .await
                    .map_err(|e| e.to_string())?;
                let body = screen["content"][0]["text"].as_str().unwrap_or("");
                return Ok(text(format!("returned{note}\n{body}")));
            }
            return usb.call(name, args).await.map_err(|e| e.to_string().into());
        }
        if name == "begin" {
            let app = string(args, "app")?;
            if self.session.is_some() {
                return Err("当前任务还没结束，请先调用 finish。".into());
            }
            #[cfg(target_os = "macos")]
            if self.legacy_usb_wda
                && crate::ios_control::wired_id(self.device)
                    .await
                    .map_err(|error| error.to_string())?
                    .is_none()
            {
                return Err("iOS 16 至 17.3 的 WebDriverAgent 调试需要 USB 连接。".into());
            }
            ensure_driver(&mut self.server, &mut self.driver).await?;
            let caps = if self.platform == "ios-simulator" {
                let mut caps = xcuitest_caps(self.device, app)?;
                // A fresh simulator may need to build WebDriverAgent before it can start.
                caps["appium:wdaLaunchTimeout"] = json!(120_000);
                caps["appium:wdaStartupRetries"] = json!(1);
                caps
            } else if self.platform == "ios" {
                self.physical_ios_caps(app)?
            } else {
                json!({"platformName":"Android","appium:automationName":"UiAutomator2","appium:udid":self.device,"appium:appPackage":app,"appium:appActivity":string(args,"activity")?,"appium:noReset":true,"appium:newCommandTimeout":300})
            };
            let lease = Lease::claim(
                self.device,
                &self.agent,
                args["task"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(app),
            )?;
            let raw = self.server.open(caps).await?;
            self.lease = Some(lease);
            self.session = Some(if self.platform == "android" {
                format!("android-{raw}")
            } else {
                raw
            });
            // A no-reset session can attach to an app that is still in the background.
            if matches!(self.platform, "ios" | "ios-simulator") {
                let id = self.session.as_deref().expect("new driver session");
                let activation = self
                    .server
                    .session(
                        id,
                        Method::POST,
                        "/execute/sync",
                        Some(json!({
                            "script": "mobile: activateApp", "args": [{"bundleId": app}]
                        })),
                    )
                    .await;
                if let Err(error) = activation {
                    self.release().await?;
                    return Err(error);
                }
            }
            return Ok(text(format!("已连接 {}，应用 {app}", self.device)));
        }
        let id = self.session.as_deref().ok_or("请先调用 begin")?;
        match name {
            "screen" if args["image"] == true => Ok(
                json!({"content":[{"type":"image","mimeType":"image/png","data":STANDARD.encode(self.server.screenshot(id).await?)}]}),
            ),
            "screen" => {
                let value = self
                    .server
                    .session(id, Method::GET, "/source", None)
                    .await?;
                Ok(text(value.as_str().ok_or("驱动未返回控件树")?.to_owned()))
            }
            "type" | "tap" | "swipe" => {
                let number = |v: &Value, key: &str| -> Result<String> {
                    Ok(v[key]
                        .as_u64()
                        .ok_or_else(|| format!("无效坐标 {key}"))?
                        .to_string())
                };
                let step = match name {
                    "type" => vec!["input".into(), string(args, "text")?.into()],
                    "tap" => vec!["tap".into(), number(args, "x")?, number(args, "y")?],
                    _ => vec![
                        "swipe".into(),
                        number(&args["from"], "x")?,
                        number(&args["from"], "y")?,
                        number(&args["to"], "x")?,
                        number(&args["to"], "y")?,
                    ],
                };
                self.server.recorded_action(id, &step).await?;
                Ok(text("ok 操作已执行".into()))
            }
            _ => Err(format!("未知工具 {name}").into()),
        }
    }
}

pub async fn serve(platform: &str, device: &str) -> Result<()> {
    let simulator = cfg!(target_os = "macos") && platform == "ios-simulator";
    if (!matches!(platform, "ios" | "android") && !simulator)
        || device.is_empty()
        || device.starts_with('-')
    {
        return Err("设备参数无效".into());
    }
    if simulator {
        crate::identifier(device)?;
    }
    #[cfg(windows)]
    let core = if platform == "ios" && std::env::var_os("XWX_DEVICE_SERVER").is_none() {
        // Keep an existing Appium setup usable for iOS versions without CoreDevice.
        let row = crate::ios_core::setup(device).await.ok();
        row.as_ref()
            .and_then(|v| v["os"].as_str())
            .filter(|version| crate::ios_core::any_supported(version))
            .map(|_| crate::ios_core_mcp::Phone::default())
    } else {
        None
    };
    let mut phone = Phone {
        server: Server::local()?,
        device,
        platform,
        session: None,
        agent: "MCP".into(),
        #[cfg(target_os = "macos")]
        legacy_usb_wda: platform == "ios"
            && crate::ios_control::managed()
            && legacy_usb_wda_status(device)
                .await
                .is_ok_and(|status| status["legacyWda"] == true),
        #[cfg(target_os = "macos")]
        usb: None,
        #[cfg(target_os = "macos")]
        home_watch: None,
        #[cfg(windows)]
        core,
        driver: None,
        lease: None,
    };
    let result = protocol(&mut phone).await;
    let closed = phone.release().await;
    result.and(closed)
}

async fn protocol(phone: &mut Phone<'_>) -> Result<()> {
    let mut stdout = io::stdout().lock();
    let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
    let mut timer = tokio::time::interval(std::time::Duration::from_millis(250));
    loop {
        if phone.lease.as_ref().is_some_and(Lease::stopped) {
            phone.release().await?;
        }
        let line = tokio::select! {
            line=lines.next_line()=>match line? {Some(line)=>line,None=>break},
            _=timer.tick(), if phone.lease.is_some()=>continue,
        };
        if phone.lease.as_ref().is_some_and(Lease::stopped) {
            phone.release().await?;
        }
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => {
                writeln!(
                    stdout,
                    "{}",
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}})
                )?;
                stdout.flush()?;
                continue;
            }
        };
        let Some(id) = msg.get("id") else { continue };
        let params = &msg["params"];
        let result = match msg["method"].as_str() {
            Some("initialize") => {
                if let Some(name) = params["clientInfo"]["name"].as_str() {
                    phone.agent = name.chars().take(80).collect();
                }
                let requested = params["protocolVersion"].as_str().unwrap_or("");
                let version = match requested {
                    "2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25" => requested,
                    _ => "2025-11-25",
                };
                json!({"protocolVersion":version,"serverInfo":{"name":"xwx-phone","title":"XwX Deck 真机调试","version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{}}})
            }
            Some("ping") => json!({}),
            Some("tools/list") => phone.tools(),
            Some("tools/call") => match phone
                .call(params["name"].as_str().unwrap_or(""), &params["arguments"])
                .await
            {
                Ok(r) => r,
                Err(e) => json!({"isError":true,"content":[{"type":"text","text":e.to_string()}]}),
            },
            _ => {
                writeln!(
                    stdout,
                    "{}",
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}})
                )?;
                stdout.flush()?;
                continue;
            }
        };
        writeln!(
            stdout,
            "{}",
            json!({"jsonrpc":"2.0","id":id,"result":result})
        )?;
        stdout.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::helper_step;

    #[test]
    fn helper_versions_map_to_install_required_optional_and_ready() {
        assert_eq!(helper_step(None), "install_helper");
        assert_eq!(helper_step(Some("")), "update_helper_required");
        assert_eq!(helper_step(Some("0")), "update_helper_required");
        assert_eq!(helper_step(Some("5")), "update_helper");
        assert_eq!(helper_step(Some("6")), "ready");
        assert_eq!(helper_step(Some("7")), "ready");
    }
}
