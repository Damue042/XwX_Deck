//! Optional device CLI. Deck does not start this program during normal startup.
#[cfg(windows)]
#[path = "windows_workbench.rs"]
mod windows_workbench;
#[cfg(target_os = "macos")]
#[path = "workbench.rs"]
mod workbench;
#[path = "worker_cli.rs"]
mod worker_cli;
use reqwest::Method;
use serde_json::{json, Value};
use std::fs;
use xwx_device::{identifier, Result, Server};
const HELP: &str = "xwx-device ios UDID APP_BUNDLE TEAM_ID WDA_BUNDLE\nxwx-device android SERIAL PACKAGE ACTIVITY\nxwx-device SESSION screenshot FILE.png | source | tap X Y | swipe X1 Y1 X2 Y2 | input TEXT | find TYPE LABEL | click ELEMENT | value ELEMENT | mirror | close\nSet XWX_DEVICE_RECORD to append successful coordinate gestures and text to a JSONL file.\nxwx-device SESSION replay FILE.jsonl\nThe local Appium server defaults to http://127.0.0.1:4723.";

/// Deck reads this tool's stdout until the pipe closes. A detached helper that keeps the
/// inherited pipe open would block that read forever, so stdio must never be inherited.
#[cfg(windows)]
fn stop_stdio_inheritance() {
    use core::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(which: u32) -> *mut c_void;
        fn SetHandleInformation(handle: *mut c_void, mask: u32, flags: u32) -> i32;
    }
    const STD_INPUT_HANDLE: u32 = -10i32 as u32;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const STD_ERROR_HANDLE: u32 = -12i32 as u32;
    const HANDLE_FLAG_INHERIT: u32 = 1;
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        unsafe {
            let handle = GetStdHandle(which);
            if handle.is_null() || handle as isize == -1 {
                continue;
            }
            SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn resolve_device_tool_root() -> Result<std::path::PathBuf> {
    if let Some(dir) = std::env::var_os("XWX_DEVICE_TOOL_ROOT").filter(|v| !v.is_empty()) {
        return Ok(std::path::PathBuf::from(dir));
    }
    if let Some(dir) = std::env::var_os("XWX_DECK_DATA_ROOT").filter(|v| !v.is_empty()) {
        return Ok(std::path::PathBuf::from(dir).join("device-tool"));
    }
    #[cfg(windows)]
    {
        if let Some(base) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            return Ok(std::path::PathBuf::from(base)
                .join("xwx-deck")
                .join("device-tool"));
        }
        Err("找不到 APPDATA 目录".into())
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME").ok_or("找不到用户目录")?;
        Ok(std::path::PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("xwx-deck")
            .join("device-tool"))
    }
}

#[tokio::main]
pub async fn run() -> Result<()> {
    #[cfg(windows)]
    stop_stdio_inheritance();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.as_slice() == ["--self-info"] {
        println!(
            "{}",
            json!({
                "toolId": "device-console",
                "version": env!("CARGO_PKG_VERSION"),
                "protocolVersion": 1,
                "platforms": ["ios", "android", "harmony"],
            })
        );
        return Ok(());
    }
    if args.first().map(String::as_str) == Some("--worker") {
        worker_cli::run(args.get(1).map(String::as_str).unwrap_or_default());
        return Ok(());
    }
    #[cfg(any(windows, target_os = "macos"))]
    if args.as_slice() == ["--console-daemon"] {
        return xwx_device::console_daemon::serve().await;
    }
    #[cfg(any(windows, target_os = "macos"))]
    if args.first().map(String::as_str) == Some("--android-wireless") {
        let root = resolve_device_tool_root()?;
        let id = xwx_device::console_daemon::run_android_wireless(root, &args[1..])
            .await
            .map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;
        println!("{id}");
        return Ok(());
    }
    #[cfg(any(windows, target_os = "macos"))]
    if args.first().map(String::as_str) == Some("--ios-signer-server") {
        if args.len() > 2 {
            return Err("用法：--ios-signer-server [BIND_ADDR]".into());
        }
        let addr = args.get(1).map(String::as_str).unwrap_or("127.0.0.1:18990");
        let fallback = std::env::var_os("XWX_IOS_FALLBACK_IPA")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from);
        return xwx_device::console_daemon::run_ios_signer_server(addr, fallback)
            .await
            .map_err(Into::into);
    }
    #[cfg(any(windows, target_os = "macos"))]
    if args.first().map(String::as_str) == Some("--ios-auto-sign") {
        if args.len() < 2 || args.len() > 4 {
            return Err("用法：--ios-auto-sign UDID [DEVICE_NAME] [OUTPUT_IPA]".into());
        }
        let udid = &args[1];
        let name = args.get(2).map(String::as_str);
        let output = args.get(3).map(std::path::PathBuf::from);
        let fallback = std::env::var_os("XWX_IOS_FALLBACK_IPA")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from);
        let out = xwx_device::console_daemon::run_ios_auto_sign(
            udid,
            name,
            fallback.as_deref(),
            output.as_deref(),
        )
        .await
        .map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;
        println!("{out}");
        return Ok(());
    }
    #[cfg(any(windows, target_os = "macos"))]
    if let [mode, device] = args.as_slice() {
        if mode == "--ios-legacy-wda" {
            let device = device.clone();
            return std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn(move || {
                    tokio::runtime::Builder::new_multi_thread()
                        .enable_all()
                        .thread_stack_size(16 << 20)
                        .build()
                        .map_err(|e| e.to_string())?
                        .block_on(xwx_device::ios_legacy::serve_wda(&device))
                })?
                .join()
                .map_err(|_| "线程异常退出")?
                .map_err(Into::into);
        }
    }
    #[cfg(target_os = "macos")]
    if let [mode, op, device] = args.as_slice() {
        if mode == "--workbench" {
            if let Err(error) = workbench::run(op, device).await {
                eprintln!("{error}");
                std::process::exit(1);
            }
            return Ok(());
        }
    }
    #[cfg(target_os = "macos")]
    if let [mode, device, address] = args.as_slice() {
        if mode == "--ios-wireless" || mode == "--ios-wireless-relay" {
            let ip = address.parse()?;
            if mode == "--ios-wireless" {
                xwx_device::ios_wifi::remember(device, ip)
                    .await
                    .map_err(|e| e.to_string())?;
                println!("已验证无线地址 {ip}，拔线后将使用同一台 iPhone。");
            } else {
                xwx_device::ios_wifi::serve(device, ip)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            return Ok(());
        }
    }
    if args.is_empty() || args == ["--help"] {
        println!("{HELP}");
        return Ok(());
    }
    #[cfg(windows)]
    if args
        .first()
        .is_some_and(|a| a == "--ios" || a == "--workbench")
    {
        let workbench = args[0] == "--workbench";
        let args = args[1..].to_vec();
        // 调试构建的服务 future 较大，放到 64 MB 栈的线程里执行。
        return std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(move || {
                tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .thread_stack_size(16 << 20)
                    .build()
                    .map_err(|e| e.to_string())?
                    .block_on(async {
                        if workbench {
                            windows_workbench::run(&args).await
                        } else {
                            ios_cli(&args).await
                        }
                    })
            })?
            .join()
            .map_err(|_| "线程异常退出")?
            .map_err(Into::into);
    }
    if let [mode, platform, device] = args.as_slice() {
        if mode == "--device-mcp" {
            #[cfg(any(windows, target_os = "macos"))]
            if platform == "android" {
                let root = resolve_device_tool_root()?;
                return xwx_device::console_daemon::run_android_mcp(root, device)
                    .await
                    .map_err(Into::into);
            }
            #[cfg(any(windows, target_os = "macos"))]
            if platform == "harmony" {
                let root = resolve_device_tool_root()?;
                return xwx_device::console_daemon::run_harmony_mcp(root, device)
                    .await
                    .map_err(Into::into);
            }
            #[cfg(windows)]
            if platform == "ios" {
                return xwx_device::ios_core::run_mcp(device.clone()).map_err(Into::into);
            }
            return xwx_device::mcp::serve(platform, device).await;
        }
    }
    let server = Server::local()?;
    let result = match args.as_slice() {
        [cmd, serial, package, activity] if cmd == "android" => {
            let caps = json!({"platformName":"Android","appium:automationName":"UiAutomator2","appium:udid":serial,"appium:appPackage":package,"appium:appActivity":activity,"appium:noReset":true,"appium:newCommandTimeout":300});
            println!("android-{}", server.open(caps).await?);
            return Ok(());
        }
        [cmd, udid, bundle, team, wda] if cmd == "ios" => {
            let caps = json!({"platformName":"iOS","appium:automationName":"XCUITest","appium:udid":udid,"appium:bundleId":bundle,"appium:xcodeOrgId":team,"appium:updatedWDABundleId":wda,"appium:xcodeSigningId":"Apple Development","appium:noReset":true,"appium:shouldTerminateApp":false,"appium:waitForIdleTimeout":0,"appium:newCommandTimeout":300});
            println!("{}", server.open(caps).await?);
            return Ok(());
        }
        [id, op] if op == "close" => server.session(id, Method::DELETE, "", None).await?,
        [id, op] if op == "source" => server.session(id, Method::GET, "/source", None).await?,
        [id, op, file] if op == "screenshot" => {
            fs::write(file, server.screenshot(id).await?)?;
            json!(file)
        }
        [id, op, kind, label] if op == "find" => {
            if id.starts_with("android-") {
                let using = match kind.as_str() {
                    "id" => "id",
                    "accessibility" => "accessibility id",
                    _ => return Err("Use id or accessibility for Android".into()),
                };
                let value = server
                    .session(
                        id,
                        Method::POST,
                        "/element",
                        Some(json!({"using":using,"value":label})),
                    )
                    .await?;
                println!(
                    "{}",
                    value["element-6066-11e4-a52e-4f735466cecf"]
                        .as_str()
                        .ok_or("Driver omitted element ID")?
                );
                return Ok(());
            }
            if !kind.bytes().all(|c| c.is_ascii_alphabetic()) {
                return Err("Invalid element type".into());
            }
            let selector =
                format!("type == 'XCUIElementType{kind}' AND (name == %@ OR label == %@)");
            let quoted = serde_json::to_string(label)?;
            let v=server.session(id,Method::POST,"/element",Some(json!({"using":"-ios predicate string","value":selector.replace("%@",&quoted)}))).await?;
            v["element-6066-11e4-a52e-4f735466cecf"].clone()
        }
        [id, op, elem] if op == "click" || op == "value" => {
            identifier(elem)?;
            if op == "click" {
                server
                    .session(
                        id,
                        Method::POST,
                        &format!("/element/{elem}/click"),
                        Some(json!({})),
                    )
                    .await?
            } else {
                server
                    .session(
                        id,
                        Method::GET,
                        &format!(
                            "/element/{elem}/attribute/{}",
                            if id.starts_with("android-") {
                                "text"
                            } else {
                                "value"
                            }
                        ),
                        None,
                    )
                    .await?
            }
        }
        [id, op] if op == "mirror" => {
            mirror(server, id.clone()).await?;
            return Ok(());
        }
        [id, op, file] if op == "replay" => {
            let content = fs::read_to_string(file)?;
            let steps = content
                .lines()
                .map(serde_json::from_str::<Vec<String>>)
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for step in &steps {
                server.action(id, step).await?;
            }
            json!({"executed":steps.len()})
        }
        [id, step @ ..] if !step.is_empty() => server.recorded_action(id, step).await?,
        _ => return Err(HELP.into()),
    };
    if let Some(s) = result.as_str() {
        println!("{s}")
    } else {
        println!("{result}")
    }
    Ok(())
}
async fn mirror(server: Server, id: String) -> Result<()> {
    use axum::{
        http::{header, StatusCode},
        routing::get,
        Router,
    };
    use std::sync::Arc;
    identifier(&id)?;
    let server = Arc::new(server);
    let mut token = [0u8; 24];
    getrandom::fill(&mut token).map_err(|e| e.to_string())?;
    let prefix = token.iter().map(|v| format!("{v:02x}")).collect::<String>();
    let frame_server = server.clone();
    let frame_id = id.clone();
    let app = Router::new()
        .route(
            &format!("/{prefix}/"),
            get(|| async { axum::response::Html(include_str!("../mirror.html")) }),
        )
        .route(
            &format!("/{prefix}/frame"),
            get(move || {
                let server = frame_server.clone();
                let id = frame_id.clone();
                async move {
                    server
                        .screenshot(&id)
                        .await
                        .map(|bytes| {
                            (
                                [
                                    (header::CONTENT_TYPE, "image/png"),
                                    (header::CACHE_CONTROL, "no-store"),
                                ],
                                bytes,
                            )
                        })
                        .map_err(|_| StatusCode::BAD_GATEWAY)
                }
            }),
        )
        .route(
            &format!("/{prefix}/action"),
            axum::routing::post(move |body: String| {
                let server = server.clone();
                let id = id.clone();
                async move {
                    mirror_action(&server, &id, &body)
                        .await
                        .map(|details| {
                            (
                                [(header::CONTENT_TYPE, "application/json")],
                                details.to_string(),
                            )
                        })
                        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    println!("http://{}/{prefix}/", listener.local_addr()?);
    axum::serve(listener, app).await?;
    Ok(())
}
async fn mirror_action(server: &Server, id: &str, body: &str) -> Result<Value> {
    let command: Value = serde_json::from_str(body)?;
    let kind = command["kind"].as_str().ok_or("Missing action")?;
    let mut step = vec![kind.to_string()];
    let mut details = json!({});
    match kind {
        "input" => step.push(command["text"].as_str().ok_or("Missing text")?.into()),
        "tap" | "swipe" | "multiTap" => {
            let rect = server
                .session(id, Method::GET, "/window/rect", None)
                .await?;
            let width = rect["width"].as_f64().ok_or("Missing width")?;
            let height = rect["height"].as_f64().ok_or("Missing height")?;
            if (width / height
                - command["aspect"]
                    .as_f64()
                    .ok_or("Missing screen dimensions")?)
            .abs()
                > 0.05
            {
                return Err("画面方向已改变，请等待下一帧".into());
            }
            let points = command["points"].as_array().ok_or("Missing points")?;
            if points.len() != if kind == "swipe" { 4 } else { 2 } {
                return Err("Invalid points".into());
            }
            for (i, v) in points.iter().enumerate() {
                let n = v
                    .as_f64()
                    .filter(|n| (0.0..1.0).contains(n))
                    .ok_or("Point outside screen")?;
                step.push(
                    (n * if i % 2 == 0 { width } else { height })
                        .floor()
                        .to_string(),
                );
            }
            details = json!({"width":width,"height":height,"unit":"logicalPoint",
                "coordinates":step[1..].iter().map(|n|n.parse::<i64>()).collect::<std::result::Result<Vec<_>,_>>()?});
            if kind == "multiTap" {
                let count = command["count"].as_u64().ok_or("缺少连点次数")?;
                step.push(count.to_string());
                details["count"] = json!(count);
                details["requestedDownMs"] = json!(45);
                details["requestedGapMs"] = json!(80);
            }
        }
        _ => return Err("Unknown action".into()),
    }
    server.recorded_action(id, &step).await?;
    Ok(details)
}

/// Windows 上逐项验证 iPhone 能力：xwx-device --ios OP [UDID] [参数...]
#[cfg(windows)]
async fn ios_cli(args: &[String]) -> std::result::Result<(), String> {
    use std::time::Duration;
    use xwx_device::ios_core as ios;
    let num = |i: usize| -> std::result::Result<f64, String> {
        args.get(i)
            .ok_or("缺少参数")?
            .parse::<f64>()
            .map_err(|e| e.to_string())
    };
    let ms = |i: usize| num(i).map(|n| Duration::from_millis(n as u64));
    let root = std::env::temp_dir().join("xwx-ios-cli");
    let op = args.first().map(String::as_str).unwrap_or("");
    if op == "list" {
        println!(
            "{}",
            serde_json::to_string_pretty(&ios::phones().await?).unwrap()
        );
        return Ok(());
    }
    let udid = args.get(1).ok_or("缺少 UDID")?.as_str();
    match op {
        "setup" => println!("{}", ios::setup(udid).await?),
        "pair" => ios::pair(udid).await?,
        "download" => ios::download_disk_image(&root).await?,
        "mount" => ios::mount_disk_image(udid, &root).await?,
        _ => {
            let s = ios::session(udid).await?;
            match op {
                "frames" => {
                    let count = num(2).unwrap_or(60.0) as usize;
                    let mut rx = s.subscribe();
                    s.request_key_frame();
                    let mut out = Vec::new();
                    let start = std::time::Instant::now();
                    for n in 0..count {
                        let f = tokio::time::timeout(Duration::from_secs(6), rx.recv())
                            .await
                            .map_err(|_| s.error().unwrap_or_else(|| "6 秒内没有画面".into()))?
                            .map_err(|e| e.to_string())?;
                        if n < 5 || f.key {
                            println!("frame {n} key={} bytes={}", f.key, f.data.len());
                        }
                        out.extend_from_slice(&f.data);
                    }
                    let file = std::env::temp_dir().join("xwx-ios-cli.h264");
                    std::fs::write(&file, out).map_err(|e| e.to_string())?;
                    println!(
                        "{count} 帧，用时 {:?}，写入 {}",
                        start.elapsed(),
                        file.display()
                    );
                }
                "tap" => s.tap(num(2)?, num(3)?, ms(4).unwrap_or_default()).await?,
                "swipe" => {
                    s.swipe(
                        (num(2)?, num(3)?),
                        (num(4)?, num(5)?),
                        ms(6)?,
                        ms(7).unwrap_or_default(),
                    )
                    .await?
                }
                "pinch" => s.pinch(num(2)?, num(3)?, num(4)?, num(5)?, ms(6)?).await?,
                "home" => s.home().await?,
                "type" => {
                    s.type_text(args.get(2).ok_or("缺少文字")?, args.get(3).is_some())
                        .await?
                }
                "shot" | "preview" => {
                    let (name, image) = if op == "preview" {
                        ("xwx-ios-preview.jpg", s.preview().await?)
                    } else {
                        ("xwx-ios-cli.png", s.screenshot().await?)
                    };
                    let file = std::env::temp_dir().join(name);
                    std::fs::write(&file, &image).map_err(|e| e.to_string())?;
                    println!("{} ({} bytes)", file.display(), image.len());
                }
                "apps" => {
                    for (id, name) in s.apps(args.get(2).is_some()).await? {
                        println!("{id}\t{name}");
                    }
                }
                "launch" => s.launch(args.get(2).ok_or("缺少 Bundle ID")?).await?,
                "uninstall" => s.uninstall(args.get(2).ok_or("缺少 Bundle ID")?).await?,
                _ => return Err(format!("未知操作 {op}")),
            }
            ios::close(udid).await;
        }
    }
    println!("ok");
    Ok(())
}
