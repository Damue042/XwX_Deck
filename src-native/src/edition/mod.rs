use crate::*;
#[cfg(any(target_os = "macos", windows))]
#[path = "tools/android.rs"]
pub(crate) mod android;
#[cfg(any(target_os = "macos", windows))]
#[path = "tools/android_mcp.rs"]
mod android_mcp;
#[cfg(any(target_os = "macos", windows))]
#[path = "tools/client_jsonc.rs"]
mod client_jsonc;
#[cfg(any(target_os = "macos", windows))]
#[path = "tools/device_activity.rs"]
mod device_activity;
#[cfg(any(target_os = "macos", windows))]
#[path = "tools/device_assets.rs"]
pub(crate) mod device_assets;
#[cfg(any(target_os = "macos", windows))]
#[path = "tools/device_clients.rs"]
mod device_clients;
#[cfg(any(target_os = "macos", windows))]
#[path = "tools/device_console.rs"]
mod device_console;

#[cfg(target_os = "windows")]
pub(crate) fn legacy_setup_shortcut_target(_path: &std::path::Path, _arguments: &str) -> bool {
    false
}
pub(crate) mod config;
pub(crate) struct Startup;
impl Startup {
    pub(crate) fn prepare(_rpc: bool) -> Self {
        Self
    }
    pub(crate) fn builder(self, builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
        #[cfg(any(target_os = "macos", windows))]
        {
            builder.manage(device_console::Console::default())
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            builder
        }
    }
}
pub(crate) async fn rpc(
    app: &tauri::AppHandle,
    pilot: &Shared,
    method: &str,
    args: &[Value],
) -> Option<Result<Value, String>> {
    if ![
        "deviceConsole",
        "convertExcelFiles",
        "openExcelOutput",
        "chooseExcelFiles",
        "runConfigSync",
        "previewConfigSync",
        "saveSyncConfig",
        "openConfigSyncPath",
    ]
    .contains(&method)
    {
        return None;
    }
    Some(
        async {
            match method {
                #[cfg(any(target_os = "macos", windows))]
                "deviceConsole" => {
                    let root = pilot.lock().await.data_root();
                    device_console::call(app, root, args).await
                }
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
pub(crate) fn manager_ready(_app: &tauri::AppHandle) {
    start_auto_sync(_app);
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
pub(crate) fn smoke_script() -> Option<&'static str> {
    std::env::args()
        .any(|arg| arg == "--smoke-tools-view")
        .then_some(include_str!(
            "../../../tools/native/edition/tools-view-smoke.js"
        ))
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
    if !["convertExcelFiles", "runConfigSync"].contains(&method) {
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
                _ => unreachable!(),
            }
        }
        .await,
    )
}

/// Device command-line tools. Returns true when a command ran and the app should exit.
pub(crate) fn run_command_line() -> bool {
    #[cfg(any(target_os = "macos", windows))]
    if std::env::var_os("XWX_DECK_DEVICE_WORKER").is_some() {
        if let Err(error) = xwx_device::cli::run() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return true;
    }
    let mut cli = std::env::args_os().skip(1);
    let mode = cli.next();
    #[cfg(any(target_os = "macos", windows))]
    if mode.as_deref() == Some(std::ffi::OsStr::new("--android-wireless")) {
        let args: Vec<_> = cli.map(|v| v.to_string_lossy().into_owned()).collect();
        let result = tauri::async_runtime::block_on(async {
            let root = default_data_root()?.0.join("device-tool");
            let android = android::Android::default();
            let (id, _) = match args.as_slice() {
                [mode] if mode == "qr" => android.pair_qr(&root).await?,
                [mode, serial] if mode == "from-usb" => android.usb_to_wifi(&root, serial).await?,
                _ => {
                    return Err(
                        "用法：--android-wireless qr 或 --android-wireless from-usb SERIAL"
                            .to_owned(),
                    )
                }
            };
            Ok(id)
        });
        match result {
            Ok(id) => println!("{id}"),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return true;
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
            eprintln!("用法：--device-mcp ios|android DEVICE");
            std::process::exit(2);
        };
        run_device_mcp(platform, device);
    }
    false
}

fn run_device_mcp(platform: std::ffi::OsString, device: std::ffi::OsString) -> ! {
    let platform_str = platform.to_string_lossy();
    #[cfg(any(target_os = "macos", windows))]
    let device_str = device.to_string_lossy();
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = device;
    if platform_str == "android" {
        #[cfg(any(target_os = "macos", windows))]
        {
            let data_root = std::env::var_os("XWX_DECK_DATA_ROOT")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .map(Ok)
                .unwrap_or_else(|| default_data_root().map(|(p, _)| p))
                .unwrap_or_else(|e| {
                    eprintln!("{e}");
                    std::process::exit(1);
                });
            if let Err(error) = tauri::async_runtime::block_on(android_mcp::serve(
                data_root.join("device-tool"),
                &device_str,
            )) {
                eprintln!("{error}");
                std::process::exit(1);
            }
            std::process::exit(0);
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            eprintln!("当前平台暂不支持 Android 真机 MCP");
            std::process::exit(1);
        }
    }
    if platform_str == "ios" {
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
            let result = tauri::async_runtime::block_on(async {
                let mut worker = device_assets::worker().await?;
                worker
                    .args(["--device-mcp", "ios", &device_str])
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
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            eprintln!("当前平台暂不支持 iPhone / iPad 真机 MCP。");
            std::process::exit(1);
        }
    }
    eprintln!("用法：--device-mcp ios|android DEVICE");
    std::process::exit(2);
}
