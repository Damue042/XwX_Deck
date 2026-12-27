use crate::*;
#[cfg(target_os = "macos")]
#[path = "tools/apple_simulators.rs"]
mod apple_simulators;
#[path = "tools/client_jsonc.rs"]
mod client_jsonc;
#[path = "tools/codex_feedback.rs"]
mod codex_feedback;
#[cfg(any(target_os = "macos", windows))]
#[path = "tools/device_assets.rs"]
pub(crate) mod device_assets;
#[path = "tools/device_clients.rs"]
pub(crate) mod device_clients;
#[path = "tools/device_console.rs"]
mod device_console;
#[path = "tools/doctor.rs"]
mod doctor;
#[path = "tools/feishu/mod.rs"]
pub(crate) mod feishu;
#[path = "tools/hero_sms.rs"]
mod hero_sms;

#[cfg(target_os = "windows")]
pub(crate) fn legacy_setup_shortcut_target(_path: &std::path::Path, _arguments: &str) -> bool {
    false
}
pub(crate) mod config;
pub(crate) fn ops_update_channel(_root: &std::path::Path) -> String {
    "stable".into()
}
pub(crate) fn ops_configured(_root: &std::path::Path) -> bool {
    false
}
pub(crate) fn on_exit(app: &tauri::AppHandle) {
    device_console::shutdown(app);
}
#[allow(dead_code)]
pub(crate) async fn enrich_diagnostic_bundle(
    pilot: &Shared,
    _context: Option<&Value>,
    bundle: &mut Value,
    run_doctor_if_missing: bool,
) {
    let (subscriptions, isolated) = {
        let state = pilot.lock().await;
        (state.subscription_context(), state.is_isolated())
    };
    let sub_snapshot = subscriptions.snapshot().await;
    let mut by_platform: std::collections::BTreeMap<String, (usize, usize, usize)> =
        std::collections::BTreeMap::new();
    for item in sub_snapshot["accounts"].as_array().into_iter().flatten() {
        let platform = item["platform"].as_str().unwrap_or("unknown").to_owned();
        let status = item["status"].as_str().unwrap_or("");
        let entry = by_platform.entry(platform).or_insert((0, 0, 0));
        entry.0 += 1;
        if status == "connected" {
            entry.1 += 1;
        } else if status == "signed-out" || status == "expired" {
            entry.2 += 1;
        }
    }
    let counts_map: serde_json::Map<String, Value> = by_platform
        .into_iter()
        .map(|(platform, (total, connected, needs_login))| {
            (
                platform,
                json!({ "total": total, "connected": connected, "needsLogin": needs_login }),
            )
        })
        .collect();
    let flow = sub_snapshot.get("flow").filter(|v| v.is_object()).map(|f| {
        json!({
            "platform": f["platform"],
            "status": f["status"],
            "errorCode": f["errorCode"],
            "error": f["error"].as_str().map(crate::core::app_diagnostics::redact_text),
            "browserOpenFailed": f["browserOpenFailed"],
        })
    });
    bundle["subscriptions"] = json!({
        "countsByPlatform": counts_map,
        "installed": {
            "officialLogin": sub_snapshot["officialLoginInstalled"],
            "officialLocalLoginAvailable": sub_snapshot["officialLocalLoginAvailable"],
            "claude": sub_snapshot["claudeInstalled"],
            "grok": sub_snapshot["grokInstalled"],
            "kiroDetectedSso": sub_snapshot["kiroDetectedSso"],
        },
        "flow": flow,
    });
    let include_network = !isolated && !std::env::args().any(|a| a == "--rpc" || a == "--smoke");
    let existing_doctor = bundle["context"]
        .get("doctorCheck")
        .filter(|v| v.is_object())
        .cloned();
    if let Some(doc) = existing_doctor {
        bundle["doctorCheck"] = doc;
    } else if run_doctor_if_missing {
        bundle["doctorCheck"] = doctor::run_check(pilot).await;
    }
    if bundle["context"]["includeCodexDiagnostics"] == true {
        let (path, files) = {
            let state = pilot.lock().await;
            (state.config_path(), state.codex_feedback_files())
        };
        bundle["codexDiagnostics"] =
            codex_feedback::collect(&path, files, bundle, include_network).await;
    }
}
pub(crate) async fn enrich_diagnostic_bundle_for_app(
    _app: &tauri::AppHandle,
    pilot: &Shared,
    bundle: &mut Value,
    run_doctor_if_missing: bool,
) {
    enrich_diagnostic_bundle(pilot, None, bundle, run_doctor_if_missing).await;
}
pub(crate) async fn ops_checkin_startup(
    _root: &std::path::Path,
    _device_id: &str,
    _version: &str,
    _platform: &str,
    _arch: &str,
    _portable: bool,
) {
}
pub(crate) struct Startup;
impl Startup {
    pub(crate) fn prepare(_rpc: bool) -> Self {
        Self
    }
    pub(crate) fn builder(self, builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
        builder
            .manage(device_console::Console::default())
            .manage(feishu::Manager::default())
    }
}
pub(crate) async fn device_float_rpc(
    app: &tauri::AppHandle,
    root: PathBuf,
    args: &[Value],
) -> Result<Value, String> {
    device_console::call_from_float(app, root, args).await
}
pub(crate) async fn rpc(
    app: &tauri::AppHandle,
    pilot: &Shared,
    method: &str,
    args: &[Value],
) -> Option<Result<Value, String>> {
    if ![
        "deviceConsole",
        "feishuExport",
        "heroSms",
        "convertExcelFiles",
        "openExcelOutput",
        "chooseExcelFiles",
        "runConfigSync",
        "previewConfigSync",
        "previewConfigSyncDiff",
        "saveSyncConfig",
        "openConfigSyncPath",
        "runDoctorCheck",
    ]
    .contains(&method)
    {
        return None;
    }
    Some(
        async {
            match method {
                "deviceConsole" => {
                    let root = pilot.lock().await.data_root();
                    device_console::call(app, root, args).await
                }
                "feishuExport" => {
                    let root = pilot.lock().await.data_root();
                    feishu::call(app, pilot, root, args).await
                }
                "heroSms" => hero_sms::call(app, pilot, args).await,
                "convertExcelFiles" => {
                    let input = args.first().cloned().unwrap_or(Value::Null);
                    let (excel, provider) = pilot.lock().await.excel_context(&input);
                    let app = app.clone();
                    excel
                        .run(
                            input,
                            provider,
                            std::sync::Arc::new(move |event| {
                                let _ = app.emit("xwxdeck-excel-progress", event);
                            }),
                        )
                        .await
                }
                "openExcelOutput" => {
                    let (excel, _) = pilot.lock().await.excel_context(&Value::Null);
                    let path = excel.output_path(args.first().unwrap_or(&Value::Null))?;
                    app.opener()
                        .open_path(
                            path.parent().ok_or("无效输出目录")?.to_string_lossy(),
                            None::<&str>,
                        )
                        .map_err(|_| "无法打开输出目录")?;
                    Ok(Value::Null)
                }
                "chooseExcelFiles" => {
                    let paths = app
                        .dialog()
                        .file()
                        .set_title("选择 Excel 或 CSV 文件")
                        .add_filter("表格文件", &["xlsx", "csv"])
                        .blocking_pick_files()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|p| p.into_path().map_err(|_| "无效表格路径"))
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(json!(paths))
                }
                "runConfigSync" => {
                    let sync = pilot.lock().await.sync_context();
                    sync.run(args.first().cloned().unwrap_or(Value::Null)).await
                }
                "previewConfigSync" => {
                    let sync = pilot.lock().await.sync_context();
                    sync.preview(args.first().cloned().unwrap_or(Value::Null))
                        .await
                }
                "previewConfigSyncDiff" => {
                    let sync = pilot.lock().await.sync_context();
                    sync.preview_diff_async(args.first().cloned().unwrap_or(Value::Null))
                        .await
                }
                "saveSyncConfig" => {
                    let sync = pilot.lock().await.sync_context();
                    sync.save(args.first().cloned().unwrap_or(Value::Null))
                        .await
                }
                "openConfigSyncPath" => {
                    let sync = pilot.lock().await.sync_context();
                    let path = sync.open_path(args.first().unwrap_or(&Value::Null))?;
                    app.opener()
                        .open_path(path.to_string_lossy(), None::<&str>)
                        .map_err(|_| "无法打开同步文件".to_string())?;
                    Ok(Value::Null)
                }
                "runDoctorCheck" => Ok(doctor::run_check(pilot).await),
                _ => Err("此平台不支持此操作".into()),
            }
        }
        .await,
    )
}
/// Starts source-directory auto sync once the window has read its state.
fn start_auto_sync(app: &tauri::AppHandle) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let pilot = app.state::<Shared>().inner().clone();
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let sync = pilot.lock().await.sync_context();
            sync.start_auto_sync(std::sync::Arc::new(move |event| {
                let _ = app.emit("xwxdeck-sync-auto", event);
            }));
        });
    });
}
pub(crate) fn manager_ready(app: &tauri::AppHandle) {
    start_auto_sync(app);
}
pub(crate) async fn clear_stores(
    _app: &tauri::AppHandle,
    _root: &std::path::Path,
) -> Result<(), String> {
    Ok(())
}
#[cfg(target_os = "macos")]
pub(crate) fn store_ids(_root: &std::path::Path) -> Vec<[u8; 16]> {
    vec![]
}
pub(crate) fn migrate_root(_root: &std::path::Path) {}
pub(crate) fn smoke_script() -> Option<String> {
    std::env::args()
        .any(|arg| arg == "--smoke-tools-view")
        .then(|| include_str!("../../../tools/native/edition/tools-view-smoke.js").to_owned())
}
pub(crate) fn default_data_root() -> Result<(PathBuf, Option<PathBuf>), String> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let parent = if cfg!(target_os = "windows") {
        PathBuf::from(std::env::var_os("APPDATA").ok_or("无法读取 Windows 应用数据目录")?)
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        PathBuf::from(
            std::env::var_os("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config").into()),
        )
    };
    Ok((parent.join(config::DATA_DIRECTORY), None))
}

pub(crate) async fn isolated_rpc(
    pilot: &Shared,
    method: &str,
    args: &[Value],
) -> Option<Result<Value, String>> {
    #[cfg(target_os = "macos")]
    if method == "deviceConsole" {
        let op = args.first().and_then(Value::as_str).unwrap_or("");
        if apple_simulators::handles(op) {
            return Some(apple_simulators::call(op, args.get(1).unwrap_or(&Value::Null)).await);
        }
    }
    if ![
        "convertExcelFiles",
        "runConfigSync",
        "previewConfigSync",
        "previewConfigSyncDiff",
        "saveSyncConfig",
        "runDoctorCheck",
    ]
    .contains(&method)
    {
        return None;
    }
    let input = args.first().cloned().unwrap_or(Value::Null);
    Some(
        async {
            match method {
                "convertExcelFiles" => {
                    let (excel, provider) = pilot.lock().await.excel_context(&input);
                    excel
                        .run(input, provider, std::sync::Arc::new(|_| {}))
                        .await
                }
                "runConfigSync" => {
                    let sync = pilot.lock().await.sync_context();
                    sync.run(input).await
                }
                "previewConfigSync" => {
                    let sync = pilot.lock().await.sync_context();
                    sync.preview(input).await
                }
                "previewConfigSyncDiff" => {
                    let sync = pilot.lock().await.sync_context();
                    sync.preview_diff_async(input).await
                }
                "saveSyncConfig" => {
                    let sync = pilot.lock().await.sync_context();
                    sync.save(input).await
                }
                "runDoctorCheck" => Ok(doctor::run_check(pilot).await),
                _ => unreachable!(),
            }
        }
        .await,
    )
}

/// Embedded worker & command-line tools. Returns true when a command ran and the app should exit.
pub(crate) fn run_command_line() -> bool {
    #[cfg(any(target_os = "macos", windows))]
    if std::env::var_os("XWX_DECK_DEVICE_WORKER").is_some() {
        if let Err(error) = xwx_device::cli::run() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return true;
    }
    if std::env::var_os("XWX_DECK_FEISHU_WORKER").is_some() {
        xwx_feishu::cli::run();
        return true;
    }
    let mut cli = std::env::args_os().skip(1);
    let mode = cli.next();
    if mode.as_deref() == Some(std::ffi::OsStr::new("--feishu-export")) {
        let rest: Vec<String> = cli.map(|v| v.to_string_lossy().into_owned()).collect();
        feishu::run_cli(&rest);
    }
    #[cfg(any(target_os = "macos", windows))]
    if mode.as_deref() == Some(std::ffi::OsStr::new("--android-wireless")) {
        let args: Vec<_> = cli.map(|v| v.to_string_lossy().into_owned()).collect();
        let result = tauri::async_runtime::block_on(async {
            let root = default_data_root()?.0.join("device-tool");
            let mut worker = device_assets::worker().await?;
            worker
                .env("XWX_DEVICE_TOOL_ROOT", &root)
                .arg("--android-wireless")
                .args(&args)
                .status()
                .await
                .map_err(|e| e.to_string())
        });
        match result {
            Ok(status) => std::process::exit(status.code().unwrap_or(1)),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
    }
    #[cfg(target_os = "macos")]
    if mode.as_deref() == Some(std::ffi::OsStr::new("--ios-wireless")) {
        let (Some(device), Some(address), None) = (cli.next(), cli.next(), cli.next()) else {
            eprintln!("用法：--ios-wireless UDID IP");
            std::process::exit(2);
        };
        let data = serde_json::json!({"address": address.to_string_lossy()});
        match tauri::async_runtime::block_on(device_assets::call(
            "setWirelessAddress",
            &device.to_string_lossy(),
            Some(&data),
        )) {
            Ok(ip) => println!("已验证 iPhone 无线地址 {ip}"),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return true;
    }
    #[cfg(target_os = "macos")]
    if mode.as_deref() == Some(std::ffi::OsStr::new("--request-usb-trust")) {
        let (Some(device), None) = (cli.next(), cli.next()) else {
            std::process::exit(2)
        };
        match tauri::async_runtime::block_on(device_assets::call(
            "requestUsbTrust",
            &device.to_string_lossy(),
            None,
        )) {
            Ok(state) => println!("{}", state.as_str().unwrap_or("pending")),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return true;
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new("--device-mcp")) {
        let (Some(platform), Some(device), None) = (cli.next(), cli.next(), cli.next()) else {
            eprintln!("用法：--device-mcp ios|android|harmony DEVICE");
            std::process::exit(2);
        };
        run_device_mcp(platform, device);
    }
    false
}

fn run_device_mcp(platform: std::ffi::OsString, device: std::ffi::OsString) -> ! {
    let platform_str = platform.to_string_lossy();
    #[cfg(any(target_os = "macos", windows))]
    if matches!(platform_str.as_ref(), "android" | "harmony" | "ios") {
        let data_root = std::env::var_os("XWX_DECK_DATA_ROOT")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .map(Ok)
            .unwrap_or_else(|| default_data_root().map(|(p, _)| p))
            .unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1);
            });
        #[cfg(target_os = "macos")]
        {
            use std::os::unix::process::CommandExt;
            let mut worker = tauri::async_runtime::block_on(device_assets::worker())
                .unwrap_or_else(|e| {
                    eprintln!("{e}");
                    std::process::exit(1);
                });
            let error = worker
                .as_std_mut()
                .env("XWX_DECK_DATA_ROOT", &data_root)
                .env("XWX_DEVICE_TOOL_ROOT", data_root.join("device-tool"))
                .args([
                    "--device-mcp".as_ref(),
                    platform.as_os_str(),
                    device.as_os_str(),
                ])
                .exec();
            eprintln!("{error}");
            std::process::exit(1);
        }
        #[cfg(windows)]
        {
            let device_str = device.to_string_lossy();
            let result = tauri::async_runtime::block_on(async {
                let mut worker = device_assets::worker().await?;
                worker
                    .env("XWX_DECK_DATA_ROOT", &data_root)
                    .env("XWX_DEVICE_TOOL_ROOT", data_root.join("device-tool"))
                    .args(["--device-mcp", platform_str.as_ref(), &device_str])
                    .status()
                    .await
                    .map_err(|e| e.to_string())
            });
            match result {
                Ok(status) => std::process::exit(status.code().unwrap_or(1)),
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            }
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (&platform_str, &device);
        eprintln!("当前平台暂不支持真机 MCP。");
        std::process::exit(1);
    }
    #[cfg(any(target_os = "macos", windows))]
    {
        eprintln!("用法：--device-mcp ios|android|harmony DEVICE");
        std::process::exit(2);
    }
}
