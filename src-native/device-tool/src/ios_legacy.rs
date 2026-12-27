//! iOS 15.0 – 17.3 真机兼容通道（usbmuxd + DeveloperDiskImage + testmanagerd + WDA）。
//! 跨平台编译（Windows 与 macOS 共用同一套纯 Rust 实现），用于 Windows 兼容 iOS 17.4 以下设备，
//! 并可在 macOS 上直接对低版本真机执行端到端验证。
use base64::{engine::general_purpose::STANDARD, Engine};
use idevice::{
    provider::{IdeviceProvider, UsbmuxdProvider},
    services::{
        afc::opcode::AfcFopenMode,
        dvt::{
            message::{Aux, AuxValue, Message, MessageHeader, PayloadHeader},
            process_control::ProcessControlClient,
            remote_server::RemoteServerClient,
            xctest::{listener::XCUITestListener, TestConfig, XCUITestService},
        },
        house_arrest::HouseArrestClient,
        installation_proxy::InstallationProxyClient,
        lockdown::LockdownClient,
        mobile_image_mounter::ImageMounter,
        wda::{WdaClient, WdaPorts},
    },
    usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdConnection, UsbmuxdDevice},
    IdeviceError, IdeviceService, ReadWrite,
};
use serde_json::{json, Value};
use std::{
    io::{Cursor, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};

pub type R<T> = std::result::Result<T, String>;

const LABEL: &str = "XwX Deck";
pub const BUNDLE: &str = "app.xwxdeck.device.xctrunner";
pub const WDA_PORT: u16 = 18101;
pub const MJPEG_PORT: u16 = 18102;
pub const MIN_COMPATIBLE_HELPER_VERSION: u32 = 1;
pub const LATEST_HELPER_VERSION: u32 = 6;

const NOT_FOUND: &str = "没有找到这台设备，请插上数据线并解锁。";
const DRIVER_MISSING: &str =
    "连接 iPhone 需要 Apple 的驱动。请从 Microsoft Store 安装「Apple 设备」（或安装 iTunes），然后重新插上手机。";
const LEGACY_DDI_MIRROR_BASE: &str =
    "https://raw.githubusercontent.com/doronz88/DeveloperDiskImage/e2aaeac89ca8fa56c2fa1f144d182994e07a525b/DeveloperDiskImages/";

const SUPPORTED_LEGACY_DDI_VERSIONS: &[&str] = &[
    "15.0", "15.1", "15.2", "15.3", "15.4", "15.5", "15.6", "15.7", "15.8", "16.0", "16.1", "16.2",
    "16.3", "16.4", "16.5", "16.6", "16.7",
];

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn parse_version(os: &str) -> (u32, u32) {
    let mut parts = os.trim().split('.').map(|v| v.parse::<u32>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

/// iOS 15.0 – 17.3 通过本模块走 usbmuxd + testmanagerd + XwX Phone 通道。
pub fn supported(os: &str) -> bool {
    let v = parse_version(os);
    ((15, 0)..(17, 4)).contains(&v)
}

/// iOS 16.0 及以上才要求在手机上开启「开发者模式」，iOS 15 没有此开关。
pub fn needs_developer_mode(os: &str) -> bool {
    parse_version(os).0 >= 16
}

/// iOS 17.0 起使用 Personalized 开发者磁盘映像，iOS 15–16 使用传统 DeveloperDiskImage.dmg。
pub fn uses_personalized_ddi(os: &str) -> bool {
    parse_version(os).0 >= 17
}

/// 将设备系统版本（如 `15.4.1`、`16.7.10`）映射到固定镜像中的传统 DDI 目录名。
pub fn ddi_version_key(os: &str) -> Option<&'static str> {
    let (major, minor) = parse_version(os);
    if !(15..=16).contains(&major) {
        return None;
    }
    let exact = format!("{major}.{minor}");
    if let Some(&found) = SUPPORTED_LEGACY_DDI_VERSIONS.iter().find(|&&v| v == exact) {
        return Some(found);
    }
    SUPPORTED_LEGACY_DDI_VERSIONS
        .iter()
        .copied()
        .rev()
        .find(|v| parse_version(v).0 == major && parse_version(v).1 <= minor)
        .or_else(|| {
            SUPPORTED_LEGACY_DDI_VERSIONS
                .iter()
                .copied()
                .find(|v| parse_version(v).0 == major)
        })
}

pub fn configured_bundle() -> Option<String> {
    std::env::var("XWX_PHONE_BUNDLE_ID")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

pub fn is_valid_helper_bundle_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
        && (id == BUNDLE
            || id
                .strip_prefix(BUNDLE)
                .is_some_and(|suffix| suffix.starts_with('.') && suffix.len() > 1)
            || id.ends_with(".xctrunner"))
}

pub fn is_custom_helper_bundle(bundle: &str) -> bool {
    bundle != BUNDLE
        && !bundle
            .strip_prefix(BUNDLE)
            .is_some_and(|suffix| suffix.starts_with('.') && suffix.len() > 1)
}

fn remembered_bundle_file(udid: &str) -> Option<PathBuf> {
    let udid = sanitize_udid(udid).ok()?;
    #[cfg(windows)]
    {
        let local = std::env::var_os("LOCALAPPDATA")?;
        return Some(
            PathBuf::from(local)
                .join("XwX Deck/device-tool/device-runners")
                .join(udid),
        );
    }
    #[cfg(not(windows))]
    {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join("Library/Application Support/xwx-deck/device-runners")
                .join(udid),
        )
    }
}

pub fn remembered_bundle(udid: &str) -> Option<String> {
    let path = remembered_bundle_file(udid)?;
    let raw = std::fs::read_to_string(path).ok()?;
    let trimmed = raw.trim();
    is_valid_helper_bundle_id(trimmed).then(|| trimmed.to_owned())
}

fn save_remembered_bundle(udid: &str, bundle: &str) -> R<()> {
    if !is_valid_helper_bundle_id(bundle) {
        return Ok(());
    }
    let Some(file) = remembered_bundle_file(udid) else {
        return Ok(());
    };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    std::fs::write(file, bundle.as_bytes()).map_err(err)
}

pub fn select_helper_bundle<'a>(bundles: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    select_helper_bundle_for(None, bundles)
}

pub fn select_helper_bundle_for<'a>(
    udid: Option<&str>,
    bundles: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let custom = configured_bundle();
    let remembered = udid.and_then(remembered_bundle);
    let mut remembered_match = None;
    let mut exact = None;
    let mut suffixed: Vec<&'a str> = Vec::new();
    for id in bundles {
        if custom.as_deref() == Some(id) {
            return Some(id);
        }
        if remembered.as_deref() == Some(id) {
            remembered_match = Some(id);
        }
        if id == BUNDLE {
            exact = Some(id);
        } else if id
            .strip_prefix(BUNDLE)
            .is_some_and(|suffix| suffix.starts_with('.') && suffix.len() > 1)
        {
            suffixed.push(id);
        }
    }
    if let Some(id) = remembered_match {
        return Some(id);
    }
    if let Some(id) = exact {
        return Some(id);
    }
    suffixed.sort_unstable();
    suffixed.into_iter().next()
}

pub fn helper_step(version: Option<&str>) -> &'static str {
    let Some(version) = version else {
        return "install_helper";
    };
    let parsed = version.trim().parse::<u32>().unwrap_or(0);
    if parsed < MIN_COMPATIBLE_HELPER_VERSION {
        "update_helper_required"
    } else if parsed < LATEST_HELPER_VERSION {
        "update_helper"
    } else {
        "ready"
    }
}

async fn mux() -> R<UsbmuxdConnection> {
    UsbmuxdConnection::default()
        .await
        .map_err(|_| DRIVER_MISSING.to_owned())
}

pub async fn usb_device(udid: &str) -> R<UsbmuxdDevice> {
    let mut all = mux().await?.get_devices().await.map_err(err)?;
    all.retain(|d| d.connection_type == Connection::Usb);
    all.into_iter()
        .find(|d| d.udid.eq_ignore_ascii_case(udid))
        .ok_or_else(|| NOT_FOUND.to_owned())
}

pub fn provider_for(dev: &UsbmuxdDevice) -> UsbmuxdProvider {
    dev.to_provider(UsbmuxdAddr::default(), LABEL)
}

pub async fn device_os(udid: &str) -> R<String> {
    let dev = usb_device(udid).await?;
    let p = provider_for(&dev);
    let mut lockdown = LockdownClient::connect(&p).await.map_err(err)?;
    if let Ok(pairing) = p.get_pairing_file().await {
        let _ = lockdown.start_session(&pairing).await;
    }
    Ok(lockdown
        .get_value(Some("ProductVersion"), None)
        .await
        .ok()
        .and_then(|v| v.as_string().map(str::to_owned))
        .unwrap_or_default())
}

pub async fn is_legacy_device(udid: &str) -> bool {
    device_os(udid).await.is_ok_and(|os| supported(&os))
}

// ---------- 开发者磁盘映像（iOS 15–16） ----------

pub fn legacy_ddi_dir(root: &Path, os: &str) -> R<PathBuf> {
    let key = ddi_version_key(os)
        .ok_or_else(|| format!("未找到与 iOS {os} 匹配的传统开发者磁盘映像版本。"))?;
    Ok(root.join("ios-ddi-legacy").join(key))
}

fn find_legacy_ddi_files(folder: &Path, os: &str) -> Option<(PathBuf, PathBuf)> {
    let mut candidates = vec![folder.to_path_buf()];
    if let Some(key) = ddi_version_key(os) {
        candidates.push(folder.join(key));
        candidates.push(folder.join("DeveloperDiskImages").join(key));
    }
    let trimmed = os.trim();
    if !trimmed.is_empty() {
        candidates.push(folder.join(trimmed));
    }
    for dir in candidates {
        let dmg = dir.join("DeveloperDiskImage.dmg");
        let sig = dir.join("DeveloperDiskImage.dmg.signature");
        if dmg.is_file() && sig.is_file() {
            return Some((dmg, sig));
        }
    }
    None
}

pub fn has_legacy_ddi(root: &Path, os: &str) -> bool {
    legacy_ddi_dir(root, os)
        .ok()
        .is_some_and(|dir| find_legacy_ddi_files(&dir, os).is_some())
}

pub async fn is_ddi_mounted(provider: &dyn IdeviceProvider, os: &str) -> bool {
    let Ok(mut mounter) = ImageMounter::connect(provider).await else {
        return false;
    };
    let image_type = if uses_personalized_ddi(os) {
        "Personalized"
    } else {
        "Developer"
    };
    mounter.lookup_image(image_type).await.is_ok()
}

pub async fn download_legacy_ddi(root: &Path, os: &str) -> R<PathBuf> {
    let key = ddi_version_key(os)
        .ok_or_else(|| format!("未找到与 iOS {os} 匹配的传统开发者磁盘映像版本。"))?;
    let final_dir = root.join("ios-ddi-legacy").join(key);
    if find_legacy_ddi_files(&final_dir, os).is_some() {
        return Ok(final_dir);
    }
    let staging = root
        .join("ios-ddi-legacy")
        .join(format!("{key}.download-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(err)?;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(err)?;
    for file in ["DeveloperDiskImage.dmg", "DeveloperDiskImage.dmg.signature"] {
        let url = format!("{LEGACY_DDI_MIRROR_BASE}{key}/{file}");
        let bytes = client
            .get(&url)
            .header("User-Agent", LABEL)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| format!("下载 iOS {key} 开发者磁盘映像（{file}）失败：{e}"))?
            .bytes()
            .await
            .map_err(|e| format!("读取 iOS {key} 开发者磁盘映像（{file}）失败：{e}"))?;
        if bytes.is_empty() {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(format!("下载的 iOS {key} 映像文件 {file} 为空。"));
        }
        let target = staging.join(file);
        std::fs::File::create(&target)
            .and_then(|mut f| f.write_all(&bytes))
            .map_err(err)?;
    }

    let _ = std::fs::remove_dir_all(&final_dir);
    std::fs::rename(&staging, &final_dir).map_err(err)?;
    Ok(final_dir)
}

pub async fn mount_legacy_ddi(udid: &str, folder: &Path, os: &str) -> R<()> {
    let (dmg_path, sig_path) = find_legacy_ddi_files(folder, os).ok_or_else(|| {
        format!(
            "在所选目录中未找到适用于 iOS {os} 的 DeveloperDiskImage.dmg 和 DeveloperDiskImage.dmg.signature。"
        )
    })?;
    let dmg =
        std::fs::read(&dmg_path).map_err(|e| format!("读取 {} 失败：{e}", dmg_path.display()))?;
    let sig =
        std::fs::read(&sig_path).map_err(|e| format!("读取 {} 失败：{e}", sig_path.display()))?;

    let dev = usb_device(udid).await?;
    let p = provider_for(&dev);
    let mut mounter = ImageMounter::connect(&p).await.map_err(err)?;
    if mounter.lookup_image("Developer").await.is_ok() {
        return Ok(());
    }
    // 重新建立一次 lockdown 连接可避免部分低版本设备在 LookupImage 后挂起挂载请求。
    let _ = LockdownClient::connect(&p).await;
    mounter.mount_developer(&dmg, sig).await.map_err(|e| {
        let raw = e.to_string();
        let lower = raw.to_ascii_lowercase();
        if lower.contains("password") || lower.contains("locked") {
            "请先解锁手机，再重新挂载开发者磁盘映像。".to_owned()
        } else {
            format!("挂载 iOS {os} 开发者磁盘映像失败：{raw}")
        }
    })
}

// ---------- XwX Phone 助手检测与安装 ----------

pub async fn find_installed_helper(provider: &dyn IdeviceProvider) -> R<Option<(String, String)>> {
    find_installed_helper_for(provider, None).await
}

pub async fn find_installed_helper_for(
    provider: &dyn IdeviceProvider,
    udid: Option<&str>,
) -> R<Option<(String, String)>> {
    let mut proxy = InstallationProxyClient::connect(provider)
        .await
        .map_err(err)?;
    let apps = proxy.get_apps(Some("User"), None).await.map_err(err)?;
    let bundle_id =
        select_helper_bundle_for(udid, apps.keys().map(String::as_str)).map(str::to_owned);
    let Some(bundle_id) = bundle_id else {
        return Ok(None);
    };
    let version = apps
        .get(&bundle_id)
        .and_then(plist::Value::as_dictionary)
        .and_then(|d| d.get("CFBundleVersion"))
        .and_then(plist::Value::as_string)
        .unwrap_or("")
        .to_owned();
    Ok(Some((bundle_id, version)))
}

pub async fn list_user_apps(udid: &str) -> R<Vec<(String, String)>> {
    let dev = usb_device(udid).await?;
    let p = provider_for(&dev);
    let mut proxy = InstallationProxyClient::connect(&p).await.map_err(err)?;
    let apps = proxy.get_apps(Some("User"), None).await.map_err(err)?;
    let mut list = Vec::new();
    for (bundle, info) in apps {
        if let Some(dict) = info.as_dictionary() {
            let name = dict
                .get("CFBundleDisplayName")
                .or_else(|| dict.get("CFBundleName"))
                .and_then(plist::Value::as_string)
                .unwrap_or(&bundle)
                .to_owned();
            list.push((bundle, name));
        }
    }
    list.sort_by_key(|a| a.1.to_lowercase());
    Ok(list)
}

fn extract_ipa_bundle_id(ipa_path: &Path) -> R<Option<String>> {
    use std::io::Read;
    let file = std::fs::File::open(ipa_path).map_err(err)?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("安装包不是有效的 IPA 压缩文件：{e}"))?;
    for idx in 0..archive.len() {
        let mut entry = archive.by_index(idx).map_err(err)?;
        let name = entry.name().replace('\\', "/");
        let parts: Vec<&str> = name.split('/').collect();
        if parts.len() == 3
            && parts[0] == "Payload"
            && parts[1].ends_with(".app")
            && parts[2] == "Info.plist"
        {
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).map_err(err)?;
            let val = plist::Value::from_reader(Cursor::new(bytes))
                .map_err(|e| format!("无法解析安装包内的 Info.plist：{e}"))?;
            let dict = val.as_dictionary().ok_or("无效的手机助手 Info.plist")?;
            let bundle = dict
                .get("CFBundleIdentifier")
                .and_then(plist::Value::as_string)
                .filter(|id| is_valid_helper_bundle_id(id))
                .ok_or("请选择已签名的 XwX Phone 或 WebDriverAgentRunner IPA（Bundle ID 须以 .xctrunner 结尾）")?;
            if let Some(exec) = dict
                .get("CFBundleExecutable")
                .and_then(plist::Value::as_string)
            {
                if exec != "WebDriverAgentRunner-Runner" && exec != "XwXDevice" {
                    return Err("请选择 WebDriverAgentRunner 或 XwX Phone 测试助手安装包".into());
                }
            }
            return Ok(Some(bundle.to_owned()));
        }
    }
    Ok(None)
}

pub async fn install_helper_package(udid: &str, ipa_path: &Path) -> R<()> {
    if !ipa_path.is_file() {
        return Err(format!("找不到 XwX Phone 安装包：{}", ipa_path.display()));
    }
    let bundle_id = extract_ipa_bundle_id(ipa_path)?;
    let dev = usb_device(udid).await?;
    let p = provider_for(&dev);
    idevice::utils::installation::install_package(&p, ipa_path, None)
        .await
        .map_err(|e| format_install_error(&e.to_string()))?;
    if let Some(bundle) = bundle_id {
        let _ = save_remembered_bundle(udid, &bundle);
    }
    Ok(())
}

pub async fn install_helper(udid: &str) -> R<()> {
    let ipa = std::env::var_os("XWX_PHONE_INSTALL_PACKAGE")
        .map(PathBuf::from)
        .ok_or("尚未准备好 XwX Phone 安装包，请重试安装。")?;
    install_helper_package(udid, &ipa).await?;
    ensure_wda(udid).await
}

fn format_install_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("provisioning")
        || lower.contains("0xe8008015")
        || lower.contains("not valid")
        || lower.contains("signature")
    {
        format!("XwX Phone 安装失败：设备尚未包含在当前签名描述文件中或签名校验未通过（{raw}）。")
    } else if lower.contains("password") || lower.contains("locked") {
        "请先解锁手机，再重试安装 XwX Phone。".to_owned()
    } else {
        format!("XwX Phone 安装失败：{raw}")
    }
}

// ---------- testmanagerd + WDA 守护与启停 ----------

fn daemon_state_dir() -> PathBuf {
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local).join("XwX Deck/device-tool/ios-legacy-wda");
    }
    std::env::temp_dir().join("xwx-ios-legacy-wda")
}

fn sanitize_udid(udid: &str) -> R<&str> {
    if udid.is_empty() || !udid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err("设备编号无效".into());
    }
    Ok(udid)
}

fn error_file(udid: &str) -> R<PathBuf> {
    let udid = sanitize_udid(udid)?;
    Ok(daemon_state_dir().join(format!("{udid}.err")))
}

fn write_daemon_error(udid: &str, msg: &str) {
    if let Ok(path) = error_file(udid) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, msg);
    }
}

fn clear_daemon_error(udid: &str) {
    if let Ok(path) = error_file(udid) {
        let _ = std::fs::remove_file(path);
    }
}

fn read_daemon_error(udid: &str) -> Option<String> {
    let path = error_file(udid).ok()?;
    let text = std::fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn format_launch_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("code 103")
        || lower.contains("untrusted")
        || lower.contains("not been explicitly trusted")
        || lower.contains("vpn & device management")
        || lower.contains("security")
    {
        "请在手机上打开「设置 → 通用 → VPN 与设备管理」，信任开发者应用后点「重试启动」。"
            .to_owned()
    } else if lower.contains("locked") || lower.contains("passcode") || lower.contains("password") {
        "请先解锁手机，再点「重试启动」。".to_owned()
    } else if lower.contains("developer mode") {
        "请在手机上打开「设置 → 隐私与安全性 → 开发者模式」，重启并确认开启后重试。".to_owned()
    } else if lower.contains("service not found") || lower.contains("invalidservice") {
        "手机的开发者服务未就绪，请重新挂载开发者磁盘映像后再试。".to_owned()
    } else {
        format!("XwX Phone 启动失败：{raw}")
    }
}

struct LegacyRunnerListener;

impl XCUITestListener for LegacyRunnerListener {
    async fn test_bundle_ready(&mut self) -> Result<(), IdeviceError> {
        eprintln!("[ios_legacy] xctest: test_bundle_ready");
        Ok(())
    }
    async fn test_bundle_ready_with_protocol_version(
        &mut self,
        protocol_version: u64,
        minimum_version: u64,
    ) -> Result<(), IdeviceError> {
        eprintln!("[ios_legacy] xctest: test_bundle_ready_with_protocol_version({protocol_version}, {minimum_version})");
        Ok(())
    }
    async fn test_runner_ready_with_capabilities(&mut self) -> Result<(), IdeviceError> {
        eprintln!("[ios_legacy] xctest: test_runner_ready_with_capabilities");
        Ok(())
    }
    async fn did_begin_executing_test_plan(&mut self) -> Result<(), IdeviceError> {
        eprintln!("[ios_legacy] xctest: did_begin_executing_test_plan");
        Ok(())
    }
    async fn did_finish_executing_test_plan(&mut self) -> Result<(), IdeviceError> {
        eprintln!("[ios_legacy] xctest: did_finish_executing_test_plan");
        Ok(())
    }
    async fn log_message(&mut self, message: &str) -> Result<(), IdeviceError> {
        eprintln!("[ios_legacy] xctest log: {message}");
        Ok(())
    }
    async fn log_debug_message(&mut self, message: &str) -> Result<(), IdeviceError> {
        eprintln!("[ios_legacy] xctest debug: {message}");
        Ok(())
    }
    async fn did_fail_to_bootstrap(&mut self, description: &str) -> Result<(), IdeviceError> {
        eprintln!("[ios_legacy] xctest did_fail_to_bootstrap: {description}");
        Err(IdeviceError::UnexpectedResponse(format!(
            "test runner failed to bootstrap: {description}"
        )))
    }
    async fn initialization_for_ui_testing_did_fail(
        &mut self,
        description: &str,
    ) -> Result<(), IdeviceError> {
        eprintln!("[ios_legacy] xctest ui init failed: {description}");
        Err(IdeviceError::UnexpectedResponse(format!(
            "UI testing initialization failed: {description}"
        )))
    }
}

fn build_wda_runner_env(bundle_id: &str) -> plist::Dictionary {
    let mut env = plist::Dictionary::new();
    env.insert(
        "USE_PORT".into(),
        plist::Value::String(WDA_PORT.to_string()),
    );
    env.insert("USE_IP".into(), plist::Value::String("127.0.0.1".into()));
    env.insert(
        "MJPEG_SERVER_PORT".into(),
        plist::Value::String(MJPEG_PORT.to_string()),
    );
    env.insert(
        "MJPEG_SERVER_FRAMERATE".into(),
        plist::Value::String("12".into()),
    );
    env.insert(
        "MJPEG_SERVER_SCALING_FACTOR".into(),
        plist::Value::String("60".into()),
    );
    env.insert(
        "WDA_PRODUCT_BUNDLE_IDENTIFIER".into(),
        plist::Value::String(bundle_id.to_owned()),
    );
    env
}

/// 在后台守护进程中启动并维持 `testmanagerd` + `XwX Phone`（WDA）会话。
pub async fn serve_wda(udid: &str) -> R<()> {
    sanitize_udid(udid)?;
    clear_daemon_error(udid);
    let result = serve_wda_inner(udid).await;
    if let Err(ref msg) = result {
        write_daemon_error(udid, msg);
    }
    result
}

fn archive_nsuuid(id: &uuid::Uuid) -> R<Vec<u8>> {
    let mut class = plist::Dictionary::new();
    class.insert(
        "$classes".into(),
        plist::Value::Array(vec![plist::Value::String("NSUUID".into())]),
    );
    class.insert("$classname".into(), plist::Value::String("NSUUID".into()));

    let mut obj = plist::Dictionary::new();
    obj.insert("$class".into(), plist::Value::Uid(plist::Uid::new(2)));
    obj.insert(
        "NS.uuidbytes".into(),
        plist::Value::Data(id.as_bytes().to_vec()),
    );

    let mut top = plist::Dictionary::new();
    top.insert("root".into(), plist::Value::Uid(plist::Uid::new(1)));

    let mut archive = plist::Dictionary::new();
    archive.insert(
        "$archiver".into(),
        plist::Value::String("NSKeyedArchiver".into()),
    );
    archive.insert(
        "$objects".into(),
        plist::Value::Array(vec![
            plist::Value::String("$null".into()),
            plist::Value::Dictionary(obj),
            plist::Value::Dictionary(class),
        ]),
    );
    archive.insert("$top".into(), plist::Value::Dictionary(top));
    archive.insert("$version".into(), plist::Value::Integer(100000u64.into()));

    let mut out = Vec::new();
    plist::to_writer_binary(&mut out, &plist::Value::Dictionary(archive)).map_err(err)?;
    Ok(out)
}

async fn connect_lockdown_socket(
    provider: &dyn IdeviceProvider,
    services: &[&str],
) -> R<Box<dyn ReadWrite>> {
    let pairing = provider.get_pairing_file().await.map_err(err)?;
    let mut lockdown = LockdownClient::connect(provider).await.map_err(err)?;
    lockdown.start_session(&pairing).await.map_err(err)?;
    let mut last = String::new();
    for &name in services {
        match lockdown.start_service(name).await {
            Ok((port, ssl)) => {
                let mut idev = provider.connect(port).await.map_err(err)?;
                if ssl {
                    idev.start_session(&pairing, false).await.map_err(err)?;
                }
                return idev
                    .get_socket()
                    .ok_or_else(|| format!("无法获取服务 {name} 的连接"));
            }
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("无法连接设备开发者服务：{last}"))
}

async fn connect_lockdown_dtx(
    provider: &dyn IdeviceProvider,
    services: &[&str],
) -> R<RemoteServerClient<Box<dyn ReadWrite>>> {
    Ok(RemoteServerClient::new(
        connect_lockdown_socket(provider, services).await?,
    ))
}

struct RawDtxFrame {
    identifier: u32,
    conversation_index: u32,
    channel: i32,
    expects_reply: bool,
    msg: Message,
}

async fn read_raw_dtx(stream: &mut Box<dyn ReadWrite>) -> R<RawDtxFrame> {
    let mut raw = Vec::new();
    let (identifier, conversation_index, channel, expects_reply) = loop {
        let mut hdr = [0u8; 32];
        stream.read_exact(&mut hdr).await.map_err(err)?;
        let frag_id = u16::from_le_bytes([hdr[8], hdr[9]]);
        let frag_cnt = u16::from_le_bytes([hdr[10], hdr[11]]);
        let length = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);
        let identifier = u32::from_le_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]);
        let conversation_index = u32::from_le_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]);
        let wire_channel = i32::from_le_bytes([hdr[24], hdr[25], hdr[26], hdr[27]]);
        let channel = if conversation_index.is_multiple_of(2) {
            -wire_channel
        } else {
            wire_channel
        };
        let expects_reply = u32::from_le_bytes([hdr[28], hdr[29], hdr[30], hdr[31]]) == 1;
        raw.extend_from_slice(&hdr);
        if frag_cnt > 1 && frag_id == 0 {
            continue;
        }
        let mut payload = vec![0u8; length as usize];
        stream.read_exact(&mut payload).await.map_err(err)?;
        raw.extend_from_slice(&payload);
        if frag_id + 1 >= frag_cnt {
            break (identifier, conversation_index, channel, expects_reply);
        }
    };
    let mut cursor: &[u8] = &raw;
    let msg = Message::from_reader(&mut cursor).await.map_err(err)?;
    Ok(RawDtxFrame {
        identifier,
        conversation_index,
        channel,
        expects_reply,
        msg,
    })
}

async fn write_dtx_method(
    stream: &mut Box<dyn ReadWrite>,
    channel: i32,
    id: u32,
    selector: &str,
    args: Vec<AuxValue>,
    expects_reply: bool,
) -> R<()> {
    let aux = (!args.is_empty()).then(|| Aux::from_values(args));
    let msg = Message::new(
        MessageHeader::new(0, 1, id, 0, channel, expects_reply),
        PayloadHeader::method_invocation(),
        aux,
        Some(plist::Value::String(selector.to_owned())),
    );
    let data_bytes = msg.serialize();
    stream.write_all(&data_bytes).await.map_err(err)?;
    stream.flush().await.map_err(err)
}

async fn write_dtx_raw_reply(
    stream: &mut Box<dyn ReadWrite>,
    channel: i32,
    incoming_id: u32,
    incoming_conv: u32,
    data_bytes: &[u8],
) -> R<()> {
    let msg_type: u8 = if data_bytes.is_empty() { 0 } else { 3 };
    let aux_len: u32 = 0;
    let total_len: u32 = data_bytes.len() as u32;
    let payload_total = (16 + data_bytes.len()) as u32;
    let conv = incoming_conv + 1;
    let wire_channel = if conv.is_multiple_of(2) {
        channel
    } else {
        -channel
    };
    let mut buf = Vec::with_capacity(48 + data_bytes.len());
    buf.extend_from_slice(&0x1F3D5B79_u32.to_le_bytes());
    buf.extend_from_slice(&32_u32.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&1_u16.to_le_bytes());
    buf.extend_from_slice(&payload_total.to_le_bytes());
    buf.extend_from_slice(&incoming_id.to_le_bytes());
    buf.extend_from_slice(&conv.to_le_bytes());
    buf.extend_from_slice(&wire_channel.to_le_bytes());
    buf.extend_from_slice(&0_u32.to_le_bytes());
    buf.extend_from_slice(&[msg_type, 0, 0, 0]);
    buf.extend_from_slice(&aux_len.to_le_bytes());
    buf.extend_from_slice(&total_len.to_le_bytes());
    buf.extend_from_slice(&0_u32.to_le_bytes());
    buf.extend_from_slice(data_bytes);
    stream.write_all(&buf).await.map_err(err)?;
    stream.flush().await.map_err(err)
}

/// iOS 15–16 专用 testmanagerd 启动流程：
/// 1. 通过 HouseArrest 写入 `.xctestconfiguration`；
/// 2. 使用 `dtxproxy:XCTestManager_IDEInterface:XCTestManager_DaemonConnectionInterface` 建立 ctrl / main 通道；
/// 3. 正确回复 runner 在 channel -1 上发出的 `_XCT_testRunnerReadyWithCapabilities:`（返回 XCTestConfiguration archive），
///    并发送 `_IDE_startExecutingTestPlanWithProtocolVersion:` 启动 WDA。
async fn run_xctest_ios15_16(
    provider: Arc<dyn IdeviceProvider>,
    cfg: TestConfig,
    ios_major: u8,
) -> R<()> {
    const DTX_PROXY: &str =
        "dtxproxy:XCTestManager_IDEInterface:XCTestManager_DaemonConnectionInterface";
    const XCODE_PROTO: i64 = 36;

    let session_id = uuid::Uuid::new_v4();
    let session_upper = session_id.to_string().to_uppercase();
    let xctest_rel_path = format!("/tmp/{session_upper}.xctestconfiguration");
    let xctest_cfg = cfg
        .build_xctest_configuration(session_id, ios_major)
        .map_err(err)?;
    let xctest_bytes = xctest_cfg.to_archive_bytes().map_err(err)?;

    // 1. 将 XCTestConfiguration 写入 runner 应用沙盒容器的 /tmp 目录。
    {
        let house_arrest = HouseArrestClient::connect(&*provider)
            .await
            .map_err(|e| format!("连接应用容器服务失败：{e}"))?;
        let mut afc = house_arrest
            .vend_container(&cfg.runner_bundle_id)
            .await
            .map_err(|e| format!("访问 XwX Phone 容器失败：{e}"))?;
        let _ = afc.mk_dir("/tmp").await;
        let mut file = afc
            .open(&xctest_rel_path, AfcFopenMode::WrOnly)
            .await
            .map_err(|e| format!("创建测试配置文件失败：{e}"))?;
        file.write_entire(&xctest_bytes)
            .await
            .map_err(|e| format!("写入测试配置文件失败：{e}"))?;
        let _ = file.close().await;
    }

    // 2. 建立 testmanagerd（ctrl + raw main）与 DVT ProcessControl 三条通道。
    let tm_services: &[&str] = &[
        "com.apple.testmanagerd.lockdown.secure",
        "com.apple.testmanagerd.lockdown",
    ];
    let mut ctrl = connect_lockdown_dtx(&*provider, tm_services).await?;
    let mut main_sock = connect_lockdown_socket(&*provider, tm_services).await?;
    let mut dvt = connect_lockdown_dtx(
        &*provider,
        &[
            "com.apple.instruments.remoteserver.DVTSecureSocketProxy",
            "com.apple.instruments.remoteserver",
        ],
    )
    .await?;

    let mut ctrl_ch = ctrl
        .make_channel(DTX_PROXY)
        .await
        .map_err(|e| format!("打开 testmanagerd 控制通道失败：{e}"))?;
    ctrl_ch
        .call_method(
            Some("_IDE_initiateControlSessionWithProtocolVersion:"),
            Some(vec![AuxValue::archived_value(plist::Value::Integer(
                XCODE_PROTO.into(),
            ))]),
            true,
        )
        .await
        .map_err(err)?;
    let _ = timeout(Duration::from_secs(10), ctrl_ch.read_message()).await;

    // 在 raw main_sock 上打开 dtxproxy channel 1 并注册 session UUID。
    let mut next_msg_id = 1u32;
    let mut alloc_id = || {
        let id = next_msg_id;
        next_msg_id += 1;
        id
    };
    // 消费 testmanagerd 连接后发出的初始 capabilities 通知（若有）。
    let _ = timeout(Duration::from_millis(500), read_raw_dtx(&mut main_sock)).await;

    let open_id = alloc_id();
    write_dtx_method(
        &mut main_sock,
        0,
        open_id,
        "_requestChannelWithCode:identifier:",
        vec![AuxValue::U32(1), AuxValue::archived_value(DTX_PROXY)],
        true,
    )
    .await?;
    // 等待 channel 1 打开确认
    let open_deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < open_deadline {
        let f = timeout(Duration::from_secs(5), read_raw_dtx(&mut main_sock))
            .await
            .map_err(|_| "打开 testmanagerd 会话通道超时".to_owned())??;
        if f.identifier == open_id && f.conversation_index == 1 {
            break;
        }
    }

    let init_id = alloc_id();
    write_dtx_method(
        &mut main_sock,
        1,
        init_id,
        "_IDE_initiateSessionWithIdentifier:forClient:atPath:protocolVersion:",
        vec![
            AuxValue::Array(archive_nsuuid(&session_id)?),
            AuxValue::archived_value(LABEL),
            AuxValue::archived_value(
                "/Applications/Xcode.app/Contents/Developer/usr/bin/xcodebuild",
            ),
            AuxValue::archived_value(plist::Value::Integer(XCODE_PROTO.into())),
        ],
        true,
    )
    .await?;
    let init_deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < init_deadline {
        let f = timeout(Duration::from_secs(5), read_raw_dtx(&mut main_sock))
            .await
            .map_err(|_| "初始化 testmanagerd 测试会话超时".to_owned())??;
        if f.identifier == init_id && f.conversation_index == 1 {
            break;
        }
    }

    // 3. 构造启动环境变量，经 DVT ProcessControl 启动 XwX Phone。
    let config_name = cfg.config_name().to_owned();
    let mut env = plist::Dictionary::new();
    env.insert("CA_ASSERT_MAIN_THREAD_TRANSACTIONS".into(), "0".into());
    env.insert("CA_DEBUG_TRANSACTIONS".into(), "0".into());
    env.insert(
        "DYLD_FRAMEWORK_PATH".into(),
        format!(
            "{}/Frameworks:/Developer/Library/Frameworks:/Developer/Library/PrivateFrameworks",
            cfg.runner_app_path
        )
        .into(),
    );
    env.insert(
        "DYLD_LIBRARY_PATH".into(),
        format!("{}/Frameworks:/Developer/usr/lib", cfg.runner_app_path).into(),
    );
    env.insert(
        "DYLD_INSERT_LIBRARIES".into(),
        "/Developer/usr/lib/libMainThreadChecker.dylib".into(),
    );
    env.insert("MTC_CRASH_ON_REPORT".into(), "1".into());
    env.insert("NSUnbufferedIO".into(), "YES".into());
    env.insert("OS_ACTIVITY_DT_MODE".into(), "YES".into());
    env.insert("SQLITE_ENABLE_THREAD_ASSERTIONS".into(), "1".into());
    env.insert(
        "XCTestBundlePath".into(),
        format!("{}/PlugIns/{}.xctest", cfg.runner_app_path, config_name).into(),
    );
    env.insert(
        "XCTestConfigurationFilePath".into(),
        format!("{}{}", cfg.runner_app_container, xctest_rel_path).into(),
    );
    env.insert("XCTestSessionIdentifier".into(), session_upper.into());
    env.insert(
        "XCODE_DBG_XPC_EXCLUSIONS".into(),
        "com.apple.dt.xctestSymbolicator".into(),
    );
    if let Some(extra) = cfg.runner_env.as_ref() {
        for (k, v) in extra.iter() {
            env.insert(k.clone(), v.clone());
        }
    }

    let mut args = plist::Dictionary::new();
    args.insert("0".into(), "-NSTreatUnknownArgumentsAsOpen".into());
    args.insert("1".into(), "NO".into());
    args.insert("2".into(), "-ApplePersistenceIgnoreState".into());
    args.insert("3".into(), "YES".into());

    let mut proc_ctrl = ProcessControlClient::new(&mut dvt)
        .await
        .map_err(|e| format!("连接设备进程控制服务失败：{e}"))?;
    let pid = proc_ctrl
        .launch_app(&cfg.runner_bundle_id, Some(env), Some(args), false, true)
        .await
        .map_err(|e| format_launch_error(&e.to_string()))?;

    // 4. 向 testmanagerd 授权该 PID 的测试会话。
    tokio::time::sleep(Duration::from_millis(200)).await;
    ctrl_ch
        .call_method(
            Some("_IDE_authorizeTestSessionWithProcessID:"),
            Some(vec![AuxValue::archived_value(plist::Value::Integer(
                (pid as i64).into(),
            ))]),
            true,
        )
        .await
        .map_err(err)?;
    let _ = timeout(Duration::from_secs(10), ctrl_ch.read_message()).await;

    // 5. 处理 runner 接管连接后的全部 DTX 消息，并在就绪时回复 XCTestConfiguration + 启动测试计划。
    let mut started_plan = false;
    loop {
        let frame = read_raw_dtx(&mut main_sock).await?;
        let method = frame.msg.data.as_ref().and_then(plist::Value::as_string);
        match method {
            Some("_requestChannelWithCode:identifier:") => {
                if frame.expects_reply {
                    write_dtx_raw_reply(
                        &mut main_sock,
                        frame.channel,
                        frame.identifier,
                        frame.conversation_index,
                        &[],
                    )
                    .await?;
                }
            }
            Some("_XCT_testRunnerReadyWithCapabilities:") => {
                if frame.expects_reply {
                    write_dtx_raw_reply(
                        &mut main_sock,
                        frame.channel,
                        frame.identifier,
                        frame.conversation_index,
                        &xctest_bytes,
                    )
                    .await?;
                }
                if !started_plan {
                    started_plan = true;
                    let plan_id = alloc_id();
                    write_dtx_method(
                        &mut main_sock,
                        frame.channel,
                        plan_id,
                        "_IDE_startExecutingTestPlanWithProtocolVersion:",
                        vec![AuxValue::archived_value(plist::Value::Integer(
                            XCODE_PROTO.into(),
                        ))],
                        false,
                    )
                    .await?;
                }
            }
            Some("_XCT_testBundleReadyWithProtocolVersion:minimumVersion:")
            | Some("_XCT_testBundleReady") => {
                if frame.expects_reply {
                    write_dtx_raw_reply(
                        &mut main_sock,
                        frame.channel,
                        frame.identifier,
                        frame.conversation_index,
                        &[],
                    )
                    .await?;
                }
                if !started_plan {
                    started_plan = true;
                    let plan_id = alloc_id();
                    write_dtx_method(
                        &mut main_sock,
                        frame.channel,
                        plan_id,
                        "_IDE_startExecutingTestPlanWithProtocolVersion:",
                        vec![AuxValue::archived_value(plist::Value::Integer(
                            XCODE_PROTO.into(),
                        ))],
                        false,
                    )
                    .await?;
                }
            }
            Some("_XCT_didFailToBootstrap:")
            | Some("_XCT_initializationForUITestingDidFailWithError:") => {
                return Err(format_launch_error(&format!(
                    "test runner bootstrap failed ({}): {:?}",
                    method.unwrap_or(""),
                    frame.msg.aux
                )));
            }
            Some("_XCT_didFinishExecutingTestPlan") => {
                return Ok(());
            }
            _ => {
                if frame.expects_reply {
                    write_dtx_raw_reply(
                        &mut main_sock,
                        frame.channel,
                        frame.identifier,
                        frame.conversation_index,
                        &[],
                    )
                    .await?;
                }
            }
        }
    }
}

async fn serve_wda_inner(udid: &str) -> R<()> {
    let dev = usb_device(udid).await?;
    let provider: Arc<dyn IdeviceProvider> = Arc::new(provider_for(&dev));
    let os = device_os(udid).await?;
    let ios_major = parse_version(&os).0 as u8;
    let Some((bundle_id, _)) = find_installed_helper_for(&*provider, Some(udid)).await? else {
        return Err("手机上尚未安装 XwX Phone，请先安装。".into());
    };
    let mut proxy = InstallationProxyClient::connect(&*provider)
        .await
        .map_err(err)?;
    let mut cfg = TestConfig::from_installation_proxy(&mut proxy, &bundle_id, None)
        .await
        .map_err(|e| format!("读取 XwX Phone 应用信息失败：{e}"))?;
    cfg.runner_env = Some(build_wda_runner_env(&bundle_id));

    let runner_provider = provider.clone();
    let mut task = tokio::spawn(async move {
        if ios_major < 17 {
            run_xctest_ios15_16(runner_provider, cfg, ios_major).await
        } else {
            let svc = XCUITestService::new(runner_provider);
            let mut listener = LegacyRunnerListener;
            svc.run(cfg, &mut listener, None)
                .await
                .map_err(|e| format_launch_error(&e.to_string()))
        }
    });

    let wda = WdaClient::new(&*provider)
        .with_ports(WdaPorts {
            http: WDA_PORT,
            mjpeg: MJPEG_PORT,
        })
        .with_timeout(Duration::from_secs(3));
    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        if task.is_finished() {
            let res = task.await.map_err(err)?;
            return match res {
                Ok(()) => Err("XwX Phone 提前退出，请解锁手机后重试。".into()),
                Err(msg) => Err(msg),
            };
        }
        if wda.status().await.is_ok() {
            clear_daemon_error(udid);
            break;
        }
        if Instant::now() >= deadline {
            task.abort();
            return Err("XwX Phone 启动超时。请确认手机已解锁并信任开发者应用后重试。".into());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    // 保持 testmanagerd 会话存活，直到 WDA 退出或 USB 断开。
    let mut ticker = tokio::time::interval(Duration::from_secs(5));
    ticker.tick().await;
    loop {
        tokio::select! {
            res = &mut task => {
                return match res {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(msg)) => Err(msg),
                    Err(e) => Err(e.to_string()),
                };
            }
            _ = ticker.tick() => {
                if usb_device(udid).await.is_err() {
                    task.abort();
                    return Ok(());
                }
            }
        }
    }
}

pub async fn running(udid: &str) -> bool {
    wda_status(udid).await.is_ok()
}

pub async fn wda_status(udid: &str) -> R<Value> {
    let dev = usb_device(udid).await?;
    let p = provider_for(&dev);
    let client = WdaClient::new(&p)
        .with_ports(WdaPorts {
            http: WDA_PORT,
            mjpeg: MJPEG_PORT,
        })
        .with_timeout(Duration::from_secs(2));
    client.status().await.map_err(err)
}

pub async fn ensure_wda(udid: &str) -> R<()> {
    sanitize_udid(udid)?;
    if running(udid).await {
        return Ok(());
    }
    clear_daemon_error(udid);

    let exe = std::env::current_exe().map_err(err)?;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["--ios-legacy-wda", udid])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW | DETACHED_PROCESS
        cmd.creation_flags(0x08000000 | 0x00000008);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("无法启动旧版 iOS 调试守护进程：{e}"))?;

    let deadline = Instant::now() + Duration::from_secs(75);
    while Instant::now() < deadline {
        if running(udid).await {
            return Ok(());
        }
        if let Some(msg) = read_daemon_error(udid) {
            return Err(msg);
        }
        if let Ok(Some(status)) = child.try_wait() {
            if let Some(msg) = read_daemon_error(udid) {
                return Err(msg);
            }
            if running(udid).await {
                return Ok(());
            }
            return Err(format!(
                "XwX Phone 启动进程提前退出（{status}），请解锁手机后重试。"
            ));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    if let Some(msg) = read_daemon_error(udid) {
        return Err(msg);
    }
    Err("等待 XwX Phone 响应超时。请确认手机已解锁并信任开发者应用后重试。".into())
}

pub async fn stop_wda(udid: &str) -> R<()> {
    if !running(udid).await {
        return Ok(());
    }
    let _ = wda_request(udid, "GET", "/wda/shutdown", None, Duration::from_secs(3)).await;
    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if !running(udid).await {
            break;
        }
    }
    Ok(())
}

pub async fn restart_wda(udid: &str) -> R<()> {
    let _ = stop_wda(udid).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    ensure_wda(udid).await
}

// ---------- 直连 usbmuxd 的 WDA HTTP / MJPEG / 触控 ----------

pub async fn wda_request(
    udid: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
    req_timeout: Duration,
) -> R<Value> {
    let dev = usb_device(udid).await?;
    let p = provider_for(&dev);
    timeout(req_timeout, wda_request_on_provider(&p, method, path, body))
        .await
        .map_err(|_| format!("等待手机响应超时（{method} {path}）"))?
}

async fn read_http_response(stream: &mut Box<dyn ReadWrite>) -> R<(u16, Vec<u8>)> {
    let mut raw = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end = loop {
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        let n = stream.read(&mut chunk).await.map_err(err)?;
        if n == 0 {
            return Err("XwX Phone 响应头不完整".into());
        }
        raw.extend_from_slice(&chunk[..n]);
        if raw.len() > 64 * 1024 {
            return Err("XwX Phone 响应头过长".into());
        }
    };
    let head = std::str::from_utf8(&raw[..header_end]).map_err(err)?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or("XwX Phone 响应缺少状态行")?;
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or("XwX Phone 响应状态码无效")?;
    let mut chunked = false;
    let mut content_length: Option<usize> = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            } else if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().ok();
            }
        }
    }
    let body_start = header_end + 4;
    if let Some(len) = content_length {
        while raw.len() < body_start + len {
            let n = stream.read(&mut chunk).await.map_err(err)?;
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&chunk[..n]);
        }
        let end = (body_start + len).min(raw.len());
        return Ok((status_code, raw[body_start..end].to_vec()));
    }
    if chunked {
        while !raw[body_start..].windows(5).any(|w| w == b"0\r\n\r\n") {
            let n = stream.read(&mut chunk).await.map_err(err)?;
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&chunk[..n]);
        }
        return Ok((status_code, decode_chunked(&raw[body_start..])?));
    }
    let mut rest = Vec::new();
    let _ = stream.read_to_end(&mut rest).await;
    raw.extend_from_slice(&rest);
    Ok((status_code, raw[body_start..].to_vec()))
}

async fn wda_request_on_provider(
    provider: &dyn IdeviceProvider,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> R<Value> {
    let idev = provider.connect(WDA_PORT).await.map_err(err)?;
    let mut stream = idev
        .get_socket()
        .ok_or_else(|| "无法连接到 XwX Phone 端口".to_owned())?;
    let payload = match body {
        Some(v) => serde_json::to_vec(&v).map_err(err)?,
        None => Vec::new(),
    };
    let mut req =
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{WDA_PORT}\r\nConnection: close\r\n");
    if !payload.is_empty() {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        ));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await.map_err(err)?;
    if !payload.is_empty() {
        stream.write_all(&payload).await.map_err(err)?;
    }
    stream.flush().await.map_err(err)?;

    let (status_code, body_bytes) = read_http_response(&mut stream).await?;
    if body_bytes.is_empty() {
        if (200..300).contains(&status_code) {
            return Ok(Value::Null);
        }
        return Err(format!("XwX Phone 返回 HTTP {status_code}"));
    }
    let parsed: Value = serde_json::from_slice(&body_bytes)
        .map_err(|e| format!("解析 XwX Phone 响应失败（HTTP {status_code}）：{e}"))?;
    let value = parsed.get("value").cloned().unwrap_or(parsed.clone());
    if !(200..300).contains(&status_code) || value.get("error").is_some() {
        let msg = value["message"]
            .as_str()
            .or_else(|| value["error"].as_str())
            .unwrap_or("操作失败");
        return Err(format!("XwX Phone 返回错误（HTTP {status_code}）：{msg}"));
    }
    Ok(value)
}

#[cfg(test)]
fn parse_http_response(raw: &[u8]) -> R<(u16, Vec<u8>)> {
    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("XwX Phone 响应头不完整")?;
    let head = std::str::from_utf8(&raw[..header_end]).map_err(err)?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or("XwX Phone 响应缺少状态行")?;
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or("XwX Phone 响应状态码无效")?;
    let mut chunked = false;
    let mut content_length: Option<usize> = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            } else if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().ok();
            }
        }
    }
    let body = &raw[header_end + 4..];
    if chunked {
        return Ok((status_code, decode_chunked(body)?));
    }
    if let Some(len) = content_length {
        return Ok((status_code, body[..body.len().min(len)].to_vec()));
    }
    Ok((status_code, body.to_vec()))
}

fn decode_chunked(mut data: &[u8]) -> R<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(pos) = data.windows(2).position(|w| w == b"\r\n") {
        let size_str = std::str::from_utf8(&data[..pos]).map_err(err)?;
        let size_hex = size_str.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_hex, 16).map_err(err)?;
        data = &data[pos + 2..];
        if size == 0 {
            break;
        }
        if data.len() < size {
            out.extend_from_slice(data);
            break;
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size..];
        if data.starts_with(b"\r\n") {
            data = &data[2..];
        }
    }
    Ok(out)
}

async fn open_session(udid: &str) -> R<String> {
    let body = json!({
        "capabilities": {
            "alwaysMatch": {
                "shouldWaitForQuiescence": false,
                "shouldTerminateApp": false
            }
        }
    });
    let dev = usb_device(udid).await?;
    let p = provider_for(&dev);
    let idev = p.connect(WDA_PORT).await.map_err(err)?;
    let mut stream = idev
        .get_socket()
        .ok_or_else(|| "无法连接到 XwX Phone 端口".to_owned())?;
    let payload = serde_json::to_vec(&body).map_err(err)?;
    let req = format!(
        "POST /session HTTP/1.1\r\nHost: 127.0.0.1:{WDA_PORT}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        payload.len()
    );
    stream.write_all(req.as_bytes()).await.map_err(err)?;
    stream.write_all(&payload).await.map_err(err)?;
    stream.flush().await.map_err(err)?;
    let (status_code, body_bytes) =
        timeout(Duration::from_secs(15), read_http_response(&mut stream))
            .await
            .map_err(|_| "创建 WDA 会话超时".to_owned())??;
    let parsed: Value = serde_json::from_slice(&body_bytes).map_err(err)?;
    if !(200..300).contains(&status_code) {
        let msg = parsed["value"]["message"]
            .as_str()
            .unwrap_or("创建会话失败");
        return Err(format!(
            "XwX Phone 创建会话失败（HTTP {status_code}）：{msg}"
        ));
    }
    parsed["sessionId"]
        .as_str()
        .or_else(|| parsed["value"]["sessionId"].as_str())
        .map(str::to_owned)
        .ok_or_else(|| "手机没有返回控制会话".to_owned())
}

pub async fn screenshot_png(udid: &str) -> R<Vec<u8>> {
    let val = wda_request(udid, "GET", "/screenshot", None, Duration::from_secs(10)).await?;
    let b64 = val.as_str().ok_or("手机没有返回截图数据")?;
    STANDARD.decode(b64).map_err(err)
}

pub async fn preview_jpeg(udid: &str) -> R<Vec<u8>> {
    let png = screenshot_png(udid).await?;
    let img = image::load_from_memory(&png).map_err(err)?;
    let mut out = Cursor::new(Vec::new());
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 78);
    enc.encode_image(&img).map_err(err)?;
    Ok(out.into_inner())
}

pub async fn window_size(udid: &str) -> R<(f64, f64)> {
    if let Ok(size) = wda_request(udid, "GET", "/window/size", None, Duration::from_secs(5)).await {
        let w = size["width"].as_f64().unwrap_or(0.0);
        let h = size["height"].as_f64().unwrap_or(0.0);
        if w >= 1.0 && h >= 1.0 {
            return Ok((w, h));
        }
    }
    let sid = open_session(udid).await?;
    let size = wda_request(
        udid,
        "GET",
        &format!("/session/{sid}/window/size"),
        None,
        Duration::from_secs(5),
    )
    .await;
    let _ = wda_request(
        udid,
        "DELETE",
        &format!("/session/{sid}"),
        None,
        Duration::from_secs(3),
    )
    .await;
    let size = size?;
    let w = size["width"]
        .as_f64()
        .filter(|n| *n >= 1.0)
        .ok_or("无法读取设备屏幕宽度")?;
    let h = size["height"]
        .as_f64()
        .filter(|n| *n >= 1.0)
        .ok_or("无法读取设备屏幕高度")?;
    Ok((w, h))
}

async fn send_frame(out: &mut tokio::io::Stdout, frame: &[u8]) -> R<()> {
    out.write_all(format!("Content-Length: {}\r\n\r\n", frame.len()).as_bytes())
        .await
        .map_err(err)?;
    out.write_all(frame).await.map_err(err)?;
    out.flush().await.map_err(err)
}

async fn wait_stop(stop: &mut Option<tokio::sync::oneshot::Receiver<()>>) {
    if let Some(rx) = stop.as_mut() {
        let _ = rx.await;
        *stop = None;
    } else {
        std::future::pending::<()>().await;
    }
}

/// 推流旧版 iOS 画面到 stdout（优先直连 WDA MJPEG 端口 18102，失败时自动退回连续截图）。
pub async fn stream_frames(
    udid: &str,
    mut stop: Option<tokio::sync::oneshot::Receiver<()>>,
) -> R<()> {
    ensure_wda(udid).await?;
    let dev = usb_device(udid).await?;
    let p = provider_for(&dev);
    let mut out = tokio::io::stdout();

    if let Ok(idev) = p.connect(MJPEG_PORT).await {
        if let Some(mut stream) = idev.get_socket() {
            if stream
                .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
                .await
                .is_ok()
            {
                let mut seen = Vec::new();
                let mut buf = [0u8; 65536];
                let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
                let mut got_mjpeg = false;
                while tokio::time::Instant::now() < deadline {
                    let read_res = tokio::select! {
                        _ = wait_stop(&mut stop) => return Ok(()),
                        res = tokio::time::timeout_at(deadline, stream.read(&mut buf)) => res,
                    };
                    match read_res {
                        Ok(Ok(0)) | Err(_) | Ok(Err(_)) => break,
                        Ok(Ok(n)) => {
                            seen.extend_from_slice(&buf[..n]);
                            if seen
                                .windows(15)
                                .any(|w| w.eq_ignore_ascii_case(b"content-length:"))
                            {
                                got_mjpeg = true;
                                break;
                            }
                            if seen.len() > 64 * 1024 {
                                break;
                            }
                        }
                    }
                }
                if got_mjpeg {
                    if out.write_all(&seen).await.is_err() {
                        return Ok(());
                    }
                    let _ = out.flush().await;
                    let copied = tokio::select! {
                        _ = wait_stop(&mut stop) => return Ok(()),
                        res = tokio::io::copy(&mut stream, &mut out) => res,
                    };
                    return match copied {
                        Ok(_) => Err("手机画面连接已关闭".into()),
                        Err(e) => Err(e.to_string()),
                    };
                }
            }
        }
    }

    // MJPEG 端口不可用时自动退回 WDA `/screenshot` 连续截图。
    loop {
        let frame = tokio::select! {
            _ = wait_stop(&mut stop) => return Ok(()),
            res = preview_jpeg(udid) => res?,
        };
        if send_frame(&mut out, &frame).await.is_err() {
            return Ok(());
        }
    }
}

/// 执行工作台的归一化坐标触控 / 按键 / 输入操作（与 Windows CoreDevice 操作契约一致）。
pub async fn desktop_action(udid: &str, data: &Value) -> R<Value> {
    ensure_wda(udid).await?;
    let op = data["op"].as_str().ok_or("缺少操作类型")?;
    let mut receipt = data["action"].clone();

    if op == "home" {
        wda_request(
            udid,
            "POST",
            "/wda/homescreen",
            Some(json!({})),
            Duration::from_secs(10),
        )
        .await?;
        return Ok(json!({"device": udid, "ok": true, "action": receipt}));
    }

    let coord = |k: &str| {
        data[k]
            .as_f64()
            .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
            .ok_or_else(|| format!("无效触屏坐标：{k}"))
    };

    let (w, h) = if matches!(op, "tap" | "hold" | "swipe" | "drag" | "zoom") {
        let (w, h) = window_size(udid).await?;
        receipt["screen"] = json!({"width": w, "height": h, "unit": "pt"});
        (w, h)
    } else {
        (0.0, 0.0)
    };
    let pt_x = |nx: f64| (nx.clamp(0.0, 1.0) * (w - 1.0)).round() as i64;
    let pt_y = |ny: f64| (ny.clamp(0.0, 1.0) * (h - 1.0)).round() as i64;

    let sid = open_session(udid).await?;
    let base = format!("/session/{sid}");
    let res = match op {
        "tap" => {
            let (x, y) = (pt_x(coord("x")?), pt_y(coord("y")?));
            receipt["from"] = json!({"x": x, "y": y});
            wda_request(
                udid,
                "POST",
                &format!("{base}/wda/tap"),
                Some(json!({"x": x, "y": y})),
                Duration::from_secs(10),
            )
            .await
        }
        "hold" => {
            let (x, y) = (pt_x(coord("x")?), pt_y(coord("y")?));
            let duration = data["duration"].as_f64().unwrap_or(0.7).clamp(0.1, 5.0);
            receipt["from"] = json!({"x": x, "y": y});
            wda_request(
                udid,
                "POST",
                &format!("{base}/wda/touchAndHold"),
                Some(json!({"x": x, "y": y, "duration": duration})),
                Duration::from_secs(12),
            )
            .await
        }
        "swipe" | "drag" => {
            let (fx, fy) = (pt_x(coord("x")?), pt_y(coord("y")?));
            let (tx, ty) = (pt_x(coord("endX")?), pt_y(coord("endY")?));
            receipt["from"] = json!({"x": fx, "y": fy});
            receipt["to"] = json!({"x": tx, "y": ty});
            let duration_ms = (data["duration"].as_f64().unwrap_or(0.35).clamp(0.05, 10.0) * 1000.0)
                .round() as u64;
            let hold_ms = if op == "drag" {
                data["holdMs"]
                    .as_f64()
                    .unwrap_or(600.0)
                    .clamp(0.0, 5000.0)
                    .round() as u64
            } else {
                0
            };
            let actions = json!({
                "actions": [{
                    "type": "pointer",
                    "id": "finger1",
                    "parameters": {"pointerType": "touch"},
                    "actions": [
                        {"type": "pointerMove", "duration": 0, "x": fx, "y": fy},
                        {"type": "pointerDown", "button": 0},
                        {"type": "pause", "duration": hold_ms},
                        {"type": "pointerMove", "duration": duration_ms, "x": tx, "y": ty},
                        {"type": "pointerUp", "button": 0}
                    ]
                }]
            });
            wda_request(
                udid,
                "POST",
                &format!("{base}/actions"),
                Some(actions),
                Duration::from_secs(15),
            )
            .await
        }
        "zoom" => {
            let scale = data["scale"]
                .as_f64()
                .filter(|n| n.is_finite() && *n > 0.0)
                .ok_or("无效缩放比例")?;
            wda_request(
                udid,
                "POST",
                &format!("{base}/wda/pinch"),
                Some(json!({"scale": scale, "velocity": if scale >= 1.0 { 1.0 } else { -1.0 }})),
                Duration::from_secs(10),
            )
            .await
        }
        "input" => {
            let submit = data["submit"] == true;
            let raw = data["text"].as_str().ok_or("缺少文字")?;
            let mut text = if submit {
                raw.strip_suffix('\n').unwrap_or(raw).to_owned()
            } else {
                raw.to_owned()
            };
            if submit {
                text.push('\n');
            }
            wda_request(
                udid,
                "POST",
                &format!("{base}/wda/keys"),
                Some(json!({"value": [text]})),
                Duration::from_secs(10),
            )
            .await
        }
        _ => Err("不支持的 iPhone 操作".into()),
    };
    let _ = wda_request(udid, "DELETE", &base, None, Duration::from_secs(3)).await;
    res?;
    Ok(json!({"device": udid, "ok": true, "action": receipt}))
}

pub async fn launch_app(udid: &str, bundle_id: &str) -> R<()> {
    ensure_wda(udid).await?;
    let sid = open_session(udid).await?;
    let res = wda_request(
        udid,
        "POST",
        &format!("/session/{sid}/wda/apps/launch"),
        Some(json!({"bundleId": bundle_id})),
        Duration::from_secs(12),
    )
    .await;
    let _ = wda_request(
        udid,
        "DELETE",
        &format!("/session/{sid}"),
        None,
        Duration::from_secs(3),
    )
    .await;
    res.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_version_bounds_and_ddi_mapping() {
        assert!(!supported("14.8.1"));
        assert!(supported("15.0"));
        assert!(supported("15.4.1"));
        assert!(supported("16.7.10"));
        assert!(supported("17.0"));
        assert!(supported("17.3.1"));
        assert!(!supported("17.4"));
        assert!(!supported("18.6"));
        assert!(!supported(""));

        assert!(!needs_developer_mode("15.4.1"));
        assert!(!needs_developer_mode("15.8.3"));
        assert!(needs_developer_mode("16.0"));
        assert!(needs_developer_mode("17.3.1"));

        assert!(!uses_personalized_ddi("15.4.1"));
        assert!(!uses_personalized_ddi("16.7.10"));
        assert!(uses_personalized_ddi("17.0"));
        assert!(uses_personalized_ddi("17.3.1"));

        assert_eq!(ddi_version_key("15.4.1"), Some("15.4"));
        assert_eq!(ddi_version_key("15.8.3"), Some("15.8"));
        assert_eq!(ddi_version_key("15.9"), Some("15.8"));
        assert_eq!(ddi_version_key("16.7.10"), Some("16.7"));
        assert_eq!(ddi_version_key("17.0"), None);
    }

    #[test]
    fn helper_version_and_bundle_selection() {
        assert_eq!(helper_step(None), "install_helper");
        assert_eq!(helper_step(Some("")), "update_helper_required");
        assert_eq!(helper_step(Some("0")), "update_helper_required");
        assert_eq!(helper_step(Some("5")), "update_helper");
        assert_eq!(helper_step(Some("6")), "ready");
        assert_eq!(helper_step(Some("7")), "ready");

        assert_eq!(
            select_helper_bundle([
                "com.other.app",
                "app.xwxdeck.device.xctrunner.TEAM1",
                BUNDLE
            ]),
            Some(BUNDLE)
        );
        assert_eq!(
            select_helper_bundle(["com.other.app", "app.xwxdeck.device.xctrunner.TEAM1"]),
            Some("app.xwxdeck.device.xctrunner.TEAM1")
        );
        assert!(is_valid_helper_bundle_id(
            "com.example.WebDriverAgentRunner.xctrunner"
        ));
        assert!(is_custom_helper_bundle(
            "com.example.WebDriverAgentRunner.xctrunner"
        ));
        assert!(!is_custom_helper_bundle(BUNDLE));
        assert!(!is_custom_helper_bundle(
            "app.xwxdeck.device.xctrunner.TEAM1"
        ));
        assert!(!is_valid_helper_bundle_id("com.example.ordinary.app"));

        let dir = tempfile::tempdir().unwrap();
        let ipa = dir.path().join("custom-wda.ipa");
        {
            let file = std::fs::File::create(&ipa).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("Payload/WebDriverAgentRunner-Runner.app/Info.plist", opts)
                .unwrap();
            let mut dict = plist::Dictionary::new();
            dict.insert(
                "CFBundleIdentifier".into(),
                plist::Value::String("com.example.WebDriverAgentRunner.xctrunner".into()),
            );
            dict.insert(
                "CFBundleExecutable".into(),
                plist::Value::String("WebDriverAgentRunner-Runner".into()),
            );
            plist::Value::Dictionary(dict)
                .to_writer_xml(&mut zip)
                .unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(
            extract_ipa_bundle_id(&ipa).unwrap(),
            Some("com.example.WebDriverAgentRunner.xctrunner".to_owned())
        );
    }

    #[test]
    fn http_response_parser_handles_plain_and_chunked() {
        let plain = b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\n\r\n{\"value\":123}";
        let (code, body) = parse_http_response(plain).unwrap();
        assert_eq!(code, 200);
        assert_eq!(body, b"{\"value\":123}");

        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n7\r\n{\"value\r\n6\r\n\":456}\r\n0\r\n\r\n";
        let (code, body) = parse_http_response(chunked).unwrap();
        assert_eq!(code, 200);
        assert_eq!(body, b"{\"value\":456}");
    }

    #[test]
    fn launch_error_maps_untrusted_certificate_to_chinese_guidance() {
        let msg = format_launch_error(
            "test runner failed to bootstrap: NSError code 103 (untrusted developer certificate)",
        );
        assert!(msg.contains("VPN 与设备管理"));
    }

    /// 实机验收入口：需要连接一台 iOS 15.0–17.3 真机并通过环境变量传入 `XWX_LEGACY_LIVE_UDID` 与可选 `XWX_LEGACY_LIVE_IPA`。
    #[tokio::test]
    #[ignore]
    async fn live_physical_legacy_ios_verification() {
        let udid = std::env::var("XWX_LEGACY_LIVE_UDID").expect("set XWX_LEGACY_LIVE_UDID");
        let os = device_os(&udid).await.expect("read device OS");
        println!(
            "[live] udid={udid} os={os} legacy_supported={}",
            supported(&os)
        );
        assert!(
            supported(&os),
            "device os {os} is not in legacy range 15.0..17.4"
        );

        let dev = usb_device(&udid).await.expect("find usb device");
        let p = provider_for(&dev);

        let ddi_mounted_before = is_ddi_mounted(&p, &os).await;
        println!("[live] ddi_mounted_before={ddi_mounted_before}");
        if !ddi_mounted_before && !uses_personalized_ddi(&os) {
            let root = std::env::temp_dir().join("xwx-live-legacy-test");
            let dir = download_legacy_ddi(&root, &os)
                .await
                .expect("download legacy ddi");
            println!("[live] downloaded ddi to {}", dir.display());
            mount_legacy_ddi(&udid, &dir, &os)
                .await
                .expect("mount legacy ddi");
        }
        assert!(is_ddi_mounted(&p, &os).await, "DDI should be mounted");
        println!("[live] ddi_mounted_after=true");

        let before = find_installed_helper(&p)
            .await
            .expect("query installed helper");
        println!("[live] helper_before={before:?}");
        if let Ok(ipa) = std::env::var("XWX_LEGACY_LIVE_IPA") {
            println!("[live] installing IPA {ipa} ...");
            install_helper_package(&udid, Path::new(&ipa))
                .await
                .expect("install IPA");
        }
        let after = find_installed_helper(&p)
            .await
            .expect("query installed helper after");
        println!("[live] helper_after={after:?}");
        assert!(after.is_some(), "XwX Phone must be installed");

        let daemon_handle = tokio::spawn({
            let udid = udid.clone();
            async move { serve_wda(&udid).await }
        });
        let deadline = Instant::now() + Duration::from_secs(75);
        let status = loop {
            if daemon_handle.is_finished() {
                let res = daemon_handle.await.unwrap();
                panic!("serve_wda exited early: {res:?}");
            }
            if let Ok(st) = wda_status(&udid).await {
                break st;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for WDA /status"
            );
            tokio::time::sleep(Duration::from_millis(300)).await;
        };
        println!("[live] WDA /status OK: {status}");

        let (w, h) = window_size(&udid).await.expect("GET /window/size");
        println!("[live] window_size={w}x{h}");
        assert!(w > 200.0 && h > 400.0);

        let png = screenshot_png(&udid).await.expect("GET /screenshot");
        println!("[live] screenshot PNG bytes={}", png.len());
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));

        let jpg = preview_jpeg(&udid).await.expect("JPEG preview");
        println!("[live] preview JPEG bytes={}", jpg.len());
        assert!(jpg.starts_with(&[0xFF, 0xD8]));

        // Check MJPEG port 18102 delivers a real JPEG frame!
        let mjpeg_dev = p
            .connect(MJPEG_PORT)
            .await
            .expect("connect MJPEG port 18102");
        let mut mjpeg_stream = mjpeg_dev.get_socket().expect("mjpeg socket");
        mjpeg_stream
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .expect("write mjpeg request");
        let mut mjpeg_buf = Vec::new();
        let mut chunk = [0u8; 32768];
        let mjpeg_deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        while tokio::time::Instant::now() < mjpeg_deadline {
            let n = tokio::time::timeout_at(mjpeg_deadline, mjpeg_stream.read(&mut chunk))
                .await
                .expect("mjpeg read timeout")
                .expect("mjpeg read io");
            assert!(n > 0, "mjpeg closed before frame");
            mjpeg_buf.extend_from_slice(&chunk[..n]);
            if mjpeg_buf.windows(2).any(|w| w == [0xFF, 0xD8]) && mjpeg_buf.len() > 2048 {
                break;
            }
        }
        println!(
            "[live] MJPEG port 18102 received {} bytes (contains JPEG SOI)",
            mjpeg_buf.len()
        );
        assert!(mjpeg_buf.windows(2).any(|w| w == [0xFF, 0xD8]));

        let active = wda_request(
            &udid,
            "GET",
            "/wda/activeAppInfo",
            None,
            Duration::from_secs(5),
        )
        .await
        .expect("GET /wda/activeAppInfo");
        println!("[live] activeAppInfo={active}");

        stop_wda(&udid).await.expect("stop WDA");
        daemon_handle.abort();
        println!("[live] ALL LIVE CHECKS PASSED ON iOS {os}!");
    }
}
