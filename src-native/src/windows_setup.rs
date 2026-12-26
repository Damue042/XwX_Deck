//! Per-user Windows Setup updates. NSIS owns program files and preserves bulk
//! storage in XwXTrace. Small settings retain the edition's user-data namespace.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    fs,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
};
use windows::{core::PCWSTR, Win32::System::Registry::*};
type Result<T> = std::result::Result<T, String>;
const INSTALL_KEY: &str = r"Software\XwX Deck\Installation";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APP_FILE: &str = "XwX Deck.exe";
#[link(name = "kernel32")]
extern "system" {
    fn GetSystemDirectoryW(path: *mut u16, length: u32) -> u32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
    fn TerminateProcess(handle: *mut c_void, code: u32) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn WaitForSingleObject(handle: *mut c_void, timeout: u32) -> u32;
    fn GetLastError() -> u32;
    fn QueryFullProcessImageNameW(
        handle: *mut c_void,
        flags: u32,
        name: *mut u16,
        length: *mut u32,
    ) -> i32;
    fn K32EnumProcesses(processes: *mut u32, size: u32, needed: *mut u32) -> i32;
}
#[link(name = "msi")]
extern "system" {
    fn MsiGetProductInfoExW(
        product: *const u16,
        user: *const u16,
        context: u32,
        property: *const u16,
        value: *mut u16,
        length: *mut u32,
    ) -> u32;
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn path_wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}
fn registry(key: &str, name: &str) -> Option<String> {
    let mut data = vec![0u16; 32768];
    let mut size = (data.len() * 2) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(wide(key).as_ptr()),
            PCWSTR(wide(name).as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    Some(
        String::from_utf16_lossy(&data[..size as usize / 2])
            .trim_end_matches('\0')
            .into(),
    )
}
fn same_path(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a
            .as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy()),
        _ => match (
            a.parent().and_then(|p| fs::canonicalize(p).ok()),
            b.parent().and_then(|p| fs::canonicalize(p).ok()),
            a.file_name(),
            b.file_name(),
        ) {
            (Some(a), Some(b), Some(af), Some(bf)) => {
                a.as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
                    && af
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&bf.to_string_lossy())
            }
            _ => false,
        },
    }
}
#[derive(Clone)]
pub struct Installation {
    pub executable: PathBuf,
}
pub fn is_registered() -> bool {
    let Some(executable) = std::env::current_exe().ok() else {
        return false;
    };
    let Some(location) = registry(INSTALL_KEY, "Path").map(PathBuf::from) else {
        return false;
    };
    registry(INSTALL_KEY, "AppId").as_deref() == Some("app.xwxdeck.desktop")
        && registry(INSTALL_KEY, "InstallerType").as_deref() == Some("nsis-v1")
        && same_path(&location.join(APP_FILE), &executable)
}
pub fn installation() -> Option<Installation> {
    let executable = std::env::current_exe().ok()?;
    let location = PathBuf::from(registry(INSTALL_KEY, "Path")?);
    if registry(INSTALL_KEY, "AppId")? != "app.xwxdeck.desktop"
        || registry(INSTALL_KEY, "InstallerType")? != "nsis-v1"
        || !same_path(&location.join(APP_FILE), &executable)
        || !location.join("uninstall.exe").is_file()
        || hash(&executable).ok()? != registry(INSTALL_KEY, "BinarySha256")?
    {
        return None;
    }
    Some(Installation { executable })
}
#[link(name = "version")]
extern "system" {
    fn GetFileVersionInfoSizeW(path: *const u16, handle: *mut u32) -> u32;
    fn GetFileVersionInfoW(path: *const u16, handle: u32, length: u32, data: *mut c_void) -> i32;
    fn VerQueryValueW(
        data: *const c_void,
        query: *const u16,
        value: *mut *mut c_void,
        length: *mut u32,
    ) -> i32;
}
fn version_field(path: &Path, field: &str) -> Result<String> {
    let size = unsafe { GetFileVersionInfoSizeW(path_wide(path).as_ptr(), std::ptr::null_mut()) };
    if size == 0 || size > 1024 * 1024 {
        return Err("安装包缺少有效版本信息".into());
    }
    let mut data = vec![0u8; size as usize];
    if unsafe { GetFileVersionInfoW(path_wide(path).as_ptr(), 0, size, data.as_mut_ptr().cast()) }
        == 0
    {
        return Err("无法读取安装包身份".into());
    }
    let mut pointer = std::ptr::null_mut();
    let mut length = 0;
    if unsafe {
        VerQueryValueW(
            data.as_ptr().cast(),
            wide(r"\VarFileInfo\Translation").as_ptr(),
            &mut pointer,
            &mut length,
        )
    } == 0
        || length < 4
    {
        return Err("安装包缺少语言信息".into());
    }
    let pair = unsafe { std::slice::from_raw_parts(pointer.cast::<u16>(), 2) };
    let query = format!(r"\StringFileInfo\{:04x}{:04x}\{}", pair[0], pair[1], field);
    if unsafe {
        VerQueryValueW(
            data.as_ptr().cast(),
            wide(&query).as_ptr(),
            &mut pointer,
            &mut length,
        )
    } == 0
        || length == 0
        || length > 32768
    {
        return Err("安装包缺少产品信息".into());
    }
    Ok(String::from_utf16_lossy(unsafe {
        std::slice::from_raw_parts(pointer.cast::<u16>(), length as usize)
    })
    .trim_end_matches('\0')
    .into())
}
pub fn validate(source: &Path, version: &str) -> Result<()> {
    let info = fs::symlink_metadata(source).map_err(|e| e.to_string())?;
    if !source.is_absolute()
        || !info.is_file()
        || info.file_type().is_symlink()
        || source.extension().and_then(|s| s.to_str()) != Some("exe")
        || version_field(source, "ProductName")? != "XwX Deck Setup"
        || version_field(source, "ProductVersion")? != version
        || version_field(source, "OriginalFilename")? != "XwX-Deck-windows-x64-setup.exe"
        || version_field(source, "InstallScope")? != "per-user"
    {
        return Err("Setup 的产品、版本或按用户安装范围不匹配".into());
    }
    Ok(())
}
fn registered_target(target: &Path) -> Result<()> {
    let location = PathBuf::from(registry(INSTALL_KEY, "Path").ok_or("安装登记不存在")?);
    if registry(INSTALL_KEY, "AppId").as_deref() != Some("app.xwxdeck.desktop")
        || registry(INSTALL_KEY, "InstallerType").as_deref() != Some("nsis-v1")
        || !same_path(&location.join(APP_FILE), target)
    {
        return Err("程序与当前用户安装不匹配".into());
    }
    Ok(())
}
fn valid_product_code(code: &str) -> bool {
    code.len() == 38
        && code.starts_with('{')
        && code.ends_with('}')
        && code.bytes().enumerate().all(|(index, byte)| match index {
            0 => byte == b'{',
            37 => byte == b'}',
            9 | 14 | 19 | 24 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}
fn legacy_product_info(product: &str, property: &str) -> Option<String> {
    let mut value = vec![0u16; 32768];
    let mut length = value.len() as u32;
    // Only the current user's unmanaged MSI installation; never another user or machine scope.
    if unsafe {
        MsiGetProductInfoExW(
            wide(product).as_ptr(),
            std::ptr::null(),
            2,
            wide(property).as_ptr(),
            value.as_mut_ptr(),
            &mut length,
        )
    } != 0
    {
        return None;
    }
    Some(String::from_utf16_lossy(&value[..length as usize]))
}
fn legacy_product(target: &Path) -> Result<String> {
    let product = registry(INSTALL_KEY, "ProductCode")
        .filter(|value| valid_product_code(value))
        .ok_or("无法确认旧版产品编号")?;
    let location = registry(INSTALL_KEY, "Path").ok_or("旧版安装路径不存在")?;
    let msi_location = legacy_product_info(&product, "InstallLocation")
        .ok_or("旧版 Windows Installer 登记不可用")?;
    if legacy_product_info(&product, "InstalledProductName").as_deref() != Some("XwX Deck")
        || !same_path(&PathBuf::from(location).join(APP_FILE), target)
        || !same_path(&PathBuf::from(msi_location).join(APP_FILE), target)
    {
        return Err("旧版产品与安装路径不匹配".into());
    }
    Ok(product)
}
fn remove_legacy(target: &Path) -> Result<()> {
    let product = legacy_product(target)?;
    if other_instance(target) {
        return Err("请先从托盘退出旧版 XwX Deck，再继续升级；配置和数据保留".into());
    }
    let mut directory = vec![0u16; 32768];
    let length =
        unsafe { GetSystemDirectoryW(directory.as_mut_ptr(), directory.len() as u32) } as usize;
    if length == 0 || length >= directory.len() {
        return Err("无法定位 Windows Installer".into());
    }
    let installer =
        PathBuf::from(String::from_utf16_lossy(&directory[..length])).join("msiexec.exe");
    let status = Command::new(installer)
        .args(["/x", &product, "/passive", "/norestart"])
        .status()
        .map_err(|e| e.to_string())?;
    if !matches!(status.code(), Some(0 | 3010)) {
        return Err(format!(
            "旧版卸载未完成（Windows Installer：{:?}），请重试升级",
            status.code()
        ));
    }
    if legacy_product_info(&product, "InstalledProductName").is_some() {
        return Err("旧版仍在登记中，请重试升级".into());
    }
    Ok(())
}
fn check_unregistered_target(target: &Path) -> Result<()> {
    let uninstaller = target.parent().ok_or("无效安装位置")?.join("uninstall.exe");
    for (path, setup) in [(target, false), (uninstaller.as_path(), true)] {
        if !path.exists() {
            continue;
        }
        let info = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        let owned = info.is_file()
            && !info.file_type().is_symlink()
            && if setup {
                version_field(path, "ProductName").as_deref() == Ok("XwX Deck Setup")
                    && version_field(path, "OriginalFilename").as_deref()
                        == Ok("XwX-Deck-windows-x64-setup.exe")
                    && version_field(path, "InstallScope").as_deref() == Ok("per-user")
            } else {
                version_field(path, "ProductName").as_deref() == Ok("XwX Deck")
                    && version_field(path, "FileDescription").as_deref() == Ok("XwX Deck")
                    && version_field(path, "CompanyName").as_deref() == Ok("xwxdeck")
            };
        if !owned {
            return Err(format!(
                "无法确认 {} 属于 XwX Deck，请选择其他安装文件夹；原文件保留。",
                path.display()
            ));
        }
    }
    Ok(())
}
const RUNNING: &str = "XwX Deck 仍在运行，请退出后重试。";

fn check_target(
    target: &Path,
    uninstall: bool,
    legacy: bool,
    previous_install: bool,
    confirmed: bool,
) -> Result<()> {
    if !target.is_absolute() || target.file_name().and_then(|s| s.to_str()) != Some(APP_FILE) {
        return Err("无效安装目标".into());
    }
    if uninstall {
        registered_target(target)?;
    } else if legacy {
        legacy_product(target)?;
    } else if previous_install {
        if !target.exists() || check_unregistered_target(target).is_err() {
            return Ok(());
        }
    } else {
        check_unregistered_target(target)?;
    }
    let running = instances(target)?;
    if running.is_empty() {
        return Ok(());
    }
    if uninstall || !confirmed {
        return Err(RUNNING.into());
    }
    for pid in running {
        stop_instance(pid, target)?;
    }
    if !instances(target)?.is_empty() {
        return Err(RUNNING.into());
    }
    Ok(())
}

fn write_utf16le(path: &str, text: &str) -> std::io::Result<()> {
    let bytes = text
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    fs::write(path, bytes)
}

fn target_display_version(target: &Path) -> Option<String> {
    let raw = version_field(target, "ProductVersion").ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return None;
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
    {
        return None;
    }
    Some(trimmed.to_owned())
}
fn finish_uninstall(target: &Path) -> Result<()> {
    registered_target(target)?;
    if other_instance(target) {
        return Err("程序仍在运行".into());
    }
    if let Some(command) = registry(RUN_KEY, "XwX Deck") {
        let executable = command
            .strip_prefix('"')
            .and_then(|s| s.split_once('"').map(|v| v.0));
        if executable.is_some_and(|exe| same_path(Path::new(exe), target)) {
            let mut key = HKEY::default();
            unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(wide(RUN_KEY).as_ptr()),
                    Some(0),
                    KEY_SET_VALUE,
                    &mut key,
                )
            }
            .ok()
            .map_err(|e| e.to_string())?;
            let result = unsafe { RegDeleteValueW(key, PCWSTR(wide("XwX Deck").as_ptr())) };
            unsafe {
                let _ = RegCloseKey(key);
            }
            result.ok().map_err(|e| e.to_string())?;
        }
    }
    for slot in [
        ShortcutSlot::Primary,
        ShortcutSlot::Alternate,
        ShortcutSlot::Desktop,
    ] {
        let _ = owned_shortcut(target, true, slot, true)?;
    }
    Ok(())
}
fn remove_dir_contents_safe(dir: &Path) -> Result<()> {
    let entries = fs::read_dir(dir).map_err(|e| format!("无法读取目录 {}：{e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if meta.file_type().is_symlink() {
            if meta.is_dir() {
                fs::remove_dir(&path).map_err(|e| e.to_string())?;
            } else {
                fs::remove_file(&path).map_err(|e| e.to_string())?;
            }
        } else if meta.is_dir() {
            remove_dir_contents_safe(&path)?;
            fs::remove_dir(&path).map_err(|e| e.to_string())?;
        } else {
            fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
fn remove_owned_directory(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("无法检查目录 {}：{error}", path.display())),
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(format!("跳过非目录或符号链接：{}", path.display()));
            }
        }
    }
    remove_dir_contents_safe(path)?;
    fs::remove_dir(path).map_err(|e| format!("无法删除目录 {}：{e}", path.display()))
}
fn purge_setup_data_at(
    install_dir: &Path,
    data_roots: &[PathBuf],
    local_app_data: Option<&Path>,
) -> Result<()> {
    let mut errors = Vec::new();
    let mut try_remove = |path: &Path| {
        if let Err(error) = remove_owned_directory(path) {
            errors.push(error);
        }
    };
    try_remove(&install_dir.join("XwXTrace"));
    for root in data_roots {
        try_remove(root);
    }
    if let Some(local) = local_app_data {
        let app_local = local.join("XwX Deck");
        for sub in ["tool-cache", "device-tool", "EBWebView"] {
            try_remove(&app_local.join(sub));
        }
        if app_local.is_dir()
            && fs::symlink_metadata(&app_local).is_ok_and(|m| !m.file_type().is_symlink())
        {
            let _ = fs::remove_dir(&app_local);
        }
        let webview_local = local.join("app.xwxdeck.desktop");
        try_remove(&webview_local.join("EBWebView"));
        if webview_local.is_dir()
            && fs::symlink_metadata(&webview_local).is_ok_and(|m| !m.file_type().is_symlink())
        {
            let _ = fs::remove_dir(&webview_local);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("；"))
    }
}
fn purge_setup_data(target: &Path) -> Result<()> {
    if !target.is_absolute() || target.file_name().and_then(|s| s.to_str()) != Some(APP_FILE) {
        return Err("无效卸载目标".into());
    }
    if other_instance(target) {
        return Err("程序仍在运行，未删除配置与数据".into());
    }
    let install_dir = target.parent().ok_or("无效安装目录")?;
    let mut data_roots = Vec::new();
    if let Ok((active_root, _)) = crate::edition::default_data_root() {
        data_roots.push(active_root);
    }
    if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        let canonical_data = PathBuf::from(appdata).join(crate::edition::config::DATA_DIRECTORY);
        if !data_roots.iter().any(|p| same_path(p, &canonical_data)) {
            data_roots.push(canonical_data);
        }
    }
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    purge_setup_data_at(install_dir, &data_roots, local_app_data.as_deref())
}
#[derive(Clone, Copy)]
enum ShortcutSlot {
    Primary,
    Alternate,
    Desktop,
}
impl ShortcutSlot {
    fn name(self) -> &'static str {
        match self {
            Self::Alternate => "XwX Deck (当前安装).lnk",
            _ => "XwX Deck.lnk",
        }
    }
}
fn owned_shortcut(target: &Path, remove: bool, slot: ShortcutSlot, exact: bool) -> Result<bool> {
    use windows::Win32::{System::Com::*, UI::Shell::*};
    let folder = match slot {
        ShortcutSlot::Desktop => &FOLDERID_Desktop,
        _ => &FOLDERID_Programs,
    };
    let programs = unsafe { SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None) }
        .map_err(|e| e.to_string())?;
    let programs_path = unsafe { programs.to_string() }.map_err(|e| e.to_string())?;
    unsafe {
        CoTaskMemFree(Some(programs.0.cast()));
    }
    let shortcut = PathBuf::from(programs_path).join(slot.name());
    let previous_target = (!exact
        && !remove
        && registry(INSTALL_KEY, "AppId").as_deref() == Some("app.xwxdeck.desktop"))
    .then(|| registry(INSTALL_KEY, "Path").map(|path| PathBuf::from(path).join(APP_FILE)))
    .flatten();
    let owned = shortcut_owned_at(
        &shortcut,
        target,
        previous_target.as_deref(),
        !exact && !remove,
        crate::edition::legacy_setup_shortcut_target,
    )?;
    if remove && owned && shortcut.exists() {
        fs::remove_file(shortcut).map_err(|e| e.to_string())?;
    }
    Ok(owned)
}
// The path-taking helper is internal so tests use only their own synthetic links;
// worker arguments can select only the three fixed shell-folder slots above.
fn shortcut_owned_at(
    shortcut: &Path,
    target: &Path,
    previous_target: Option<&Path>,
    allow_legacy: bool,
    legacy: impl Fn(&Path, &str) -> bool,
) -> Result<bool> {
    use windows::Win32::{System::Com::*, UI::Shell::*};
    use windows_core::Interface;
    match fs::symlink_metadata(shortcut) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(true),
        Err(error) => return Err(error.to_string()),
        Ok(info) if !info.is_file() || info.file_type().is_symlink() => return Ok(false),
        _ => {}
    }
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(|e| e.to_string())?;
    let result = (|| -> Result<bool> {
        let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| e.to_string())?;
        let persist: IPersistFile = link.cast().map_err(|e| e.to_string())?;
        // A modified/unreadable link has no ownership proof; preserve it.
        if unsafe { persist.Load(PCWSTR(path_wide(shortcut).as_ptr()), STGM_READ) }.is_err() {
            return Ok(false);
        }
        let mut path = vec![0u16; 32768];
        // Let Windows expand environment variables stored in the shortcut target.
        if unsafe { link.GetPath(&mut path, std::ptr::null_mut(), 0) }.is_err() {
            return Ok(false);
        }
        let end = path.iter().position(|c| *c == 0).unwrap_or(path.len());
        let shortcut_target = PathBuf::from(String::from_utf16_lossy(&path[..end]));
        if same_path(&shortcut_target, target)
            || previous_target.is_some_and(|previous| same_path(&shortcut_target, previous))
        {
            return Ok(true);
        }
        if !allow_legacy {
            return Ok(false);
        }
        let mut arguments = vec![0u16; 32768];
        if unsafe { link.GetArguments(&mut arguments) }.is_err() {
            return Ok(false);
        }
        let end = arguments
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(arguments.len());
        Ok(legacy(
            &shortcut_target,
            &String::from_utf16_lossy(&arguments[..end]),
        ))
    })();
    unsafe {
        CoUninitialize();
    }
    result
}
fn hash(path: &Path) -> Result<String> {
    use std::io::Read;
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut bytes = [0u8; 65536];
    loop {
        let n = file.read(&mut bytes).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&bytes[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
pub fn spawn(source: &Path, expected: &str, version: &str, launch_hidden: bool) -> Result<()> {
    let installed = installation().ok_or("当前程序不是已登记的 Setup 安装，未自动安装")?;
    validate(source, version)?;
    if hash(source)? != expected {
        return Err("Setup SHA-256 不匹配".into());
    }
    let helper = source
        .parent()
        .ok_or("无效更新目录")?
        .join(format!("xwx-setup-update-{}.exe", std::process::id()));
    fs::copy(&installed.executable, &helper).map_err(|e| e.to_string())?;
    let mut command = Command::new(helper);
    command
        .arg("--install-setup-update")
        .arg(source)
        .arg("--replace-executable")
        .arg(installed.executable)
        .arg("--expected-sha256")
        .arg(expected)
        .arg("--expected-version")
        .arg(version)
        .arg("--parent-pid")
        .arg(std::process::id().to_string());
    if launch_hidden {
        command.arg("--launch-hidden");
    }
    // Resolve before changing working directories; preserve the caller's root.
    if let Some((flag, root)) = launch_root()? {
        command.arg(flag).arg(root);
    }
    if std::env::args().any(|a| a == "--smoke-setup-restart") {
        command.arg("--smoke-setup-restart");
    }
    command
        .creation_flags(0x08000000)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}
fn wait_parent(pid: u32) -> Result<()> {
    if pid == 0 || pid == std::process::id() {
        return Err("无效更新进程".into());
    }
    let handle = unsafe { OpenProcess(0x00100000, 0, pid) };
    if handle.is_null() {
        return if unsafe { GetLastError() } == 87 {
            Ok(())
        } else {
            Err("无法确认旧程序已退出".into())
        };
    }
    let result = unsafe { WaitForSingleObject(handle, 60000) };
    unsafe {
        CloseHandle(handle);
    }
    if result == 0 {
        Ok(())
    } else {
        Err("旧程序仍运行，未执行 Setup 更新".into())
    }
}
fn other_instance(target: &Path) -> bool {
    instances(target).map_or(true, |pids| !pids.is_empty())
}

fn matches_image(handle: *mut c_void, target: &Path) -> bool {
    let mut name = vec![0u16; 32768];
    let mut size = name.len() as u32;
    let result = unsafe { QueryFullProcessImageNameW(handle, 0, name.as_mut_ptr(), &mut size) };
    result != 0
        && same_path(
            &PathBuf::from(String::from_utf16_lossy(&name[..size as usize])),
            target,
        )
}

fn instances(target: &Path) -> Result<Vec<u32>> {
    let mut pids = vec![0u32; 32768];
    let mut needed = 0;
    if unsafe { K32EnumProcesses(pids.as_mut_ptr(), (pids.len() * 4) as u32, &mut needed) } == 0 {
        return Err(format!(
            "无法检查运行中的程序：{}",
            std::io::Error::last_os_error()
        ));
    }
    pids.truncate(needed as usize / 4);
    pids.retain(|&pid| {
        if pid == std::process::id() {
            return false;
        }
        let handle = unsafe { OpenProcess(0x1000, 0, pid) };
        if handle.is_null() {
            return false;
        }
        let matched = matches_image(handle, target);
        unsafe {
            CloseHandle(handle);
        }
        matched
    });
    Ok(pids)
}

fn stop_instance(pid: u32, target: &Path) -> Result<()> {
    // Recheck the path on the termination handle in case Windows reused the PID.
    let handle = unsafe { OpenProcess(0x1000 | 0x00100000 | 1, 0, pid) };
    if handle.is_null() {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(87) {
            return Ok(());
        }
        return Err(format!("无法关闭 XwX Deck：{error}。请从托盘退出后重试。"));
    }
    let result = if !matches_image(handle, target) {
        Ok(())
    } else if unsafe { TerminateProcess(handle, 1) } == 0 {
        let error = std::io::Error::last_os_error();
        if unsafe { WaitForSingleObject(handle, 0) } == 0 {
            Ok(())
        } else {
            Err(format!("无法关闭 XwX Deck：{error}。请从托盘退出后重试。"))
        }
    } else {
        match unsafe { WaitForSingleObject(handle, 10000) } {
            0 => Ok(()),
            258 => Err("等待 XwX Deck 退出超时，请重试。".into()),
            _ => Err(format!(
                "等待 XwX Deck 退出失败：{}",
                std::io::Error::last_os_error()
            )),
        }
    };
    unsafe {
        CloseHandle(handle);
    }
    result
}
pub fn worker() -> Option<i32> {
    for flag in [
        "--check-setup-target",
        "--check-setup-uninstall",
        "--finish-setup-uninstall",
        "--purge-setup-data",
        "--check-setup-shortcut",
        "--check-setup-alternate-shortcut",
        "--check-setup-desktop-shortcut",
        "--check-setup-payload",
        "--check-legacy-setup",
        "--remove-legacy-setup",
    ] {
        if let Some(target) = crate::argument(flag) {
            let target = PathBuf::from(target);
            let result = if flag == "--check-legacy-setup" {
                legacy_product(&target).map(|_| ())
            } else if flag == "--remove-legacy-setup" {
                remove_legacy(&target)
            } else if flag == "--finish-setup-uninstall" {
                finish_uninstall(&target)
            } else if flag == "--purge-setup-data" {
                purge_setup_data(&target)
            } else if flag == "--check-setup-payload" {
                std::env::current_exe()
                    .map_err(|e| e.to_string())
                    .and_then(|source| {
                        if hash(&target)? == hash(&source)? {
                            Ok(())
                        } else {
                            Err("程序内容不同".into())
                        }
                    })
            } else if [
                "--check-setup-shortcut",
                "--check-setup-alternate-shortcut",
                "--check-setup-desktop-shortcut",
            ]
            .contains(&flag)
            {
                let slot = match flag {
                    "--check-setup-alternate-shortcut" => ShortcutSlot::Alternate,
                    "--check-setup-desktop-shortcut" => ShortcutSlot::Desktop,
                    _ => ShortcutSlot::Primary,
                };
                let exact = std::env::args().any(|arg| arg == "--shortcut-exact-target");
                owned_shortcut(&target, false, slot, exact).and_then(|owned| {
                    if owned {
                        Ok(())
                    } else {
                        Err("保留已有的其他开始菜单入口".into())
                    }
                })
            } else {
                check_target(
                    &target,
                    flag == "--check-setup-uninstall",
                    std::env::args().any(|a| a == "--legacy-msi"),
                    std::env::args().any(|a| a == "--previous-install"),
                    std::env::args().any(|a| a == "--setup-close-confirmed"),
                )
            };
            return Some(match result {
                Ok(()) => 0,
                Err(e) => {
                    if flag == "--check-setup-target" {
                        if let Some(path) = crate::argument("--setup-error-file") {
                            if let Err(error) = write_utf16le(&path, &e) {
                                eprintln!("无法记录安装检查结果：{error}");
                            }
                        }
                        if e == RUNNING {
                            if let Some(path) = crate::argument("--setup-version-file") {
                                if let Some(version) = target_display_version(&target) {
                                    if let Err(error) = write_utf16le(&path, &version) {
                                        eprintln!("无法记录运行中版本：{error}");
                                    }
                                }
                            }
                        }
                    }
                    eprintln!("{e}");
                    if flag == "--check-setup-target" && e == RUNNING {
                        3
                    } else {
                        1
                    }
                }
            });
        }
    }
    let source = crate::argument("--install-setup-update")?;
    let mut parent_exited = false;
    let mut installed = false;
    let mut original_target: Option<(PathBuf, String)> = None;
    let result = (|| -> Result<Value> {
        let source = PathBuf::from(source);
        let target = PathBuf::from(crate::argument("--replace-executable").ok_or("缺少更新目标")?);
        let expected = crate::argument("--expected-sha256").ok_or("缺少校验值")?;
        let version = crate::argument("--expected-version").ok_or("缺少版本")?;
        let pid = crate::argument("--parent-pid")
            .ok_or("缺少旧进程")?
            .parse::<u32>()
            .map_err(|e| e.to_string())?;
        let helper = std::env::current_exe().map_err(|e| e.to_string())?;
        if source.parent() != helper.parent()
            || source
                .parent()
                .and_then(Path::file_name)
                .and_then(|s| s.to_str())
                != Some("updates")
        {
            return Err("Setup 更新路径不匹配".into());
        }
        // Helpers run outside INSTALLDIR, so verify its registered target directly.
        registered_target(&target)?;
        wait_parent(pid)?;
        parent_exited = true;
        // Brief settle wait so short-lived CLI helpers (e.g. --native-auth-token)
        // finish exiting instead of aborting the unattended Setup upgrade.
        for attempt in 0..25 {
            if !other_instance(&target) {
                break;
            }
            if attempt == 24 {
                return Err("旧程序仍运行，未执行 Setup 更新".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        let previous_hash = hash(&target)?;
        original_target = Some((target.clone(), previous_hash.clone()));
        validate(&source, &version)?;
        if hash(&source)? != expected {
            return Err("Setup 安装包已被修改".into());
        }
        let backup = target.with_extension(format!("exe.previous-{}", &previous_hash[..16]));
        // Preserve the executable before NSIS removes its temporary rollback files.
        // Never replace an existing recovery copy or automatically launch an old version.
        let existing_matches = backup.exists()
            && fs::symlink_metadata(&backup)
                .is_ok_and(|info| info.is_file() && !info.file_type().is_symlink())
            && hash(&backup).as_deref() == Ok(previous_hash.as_str());
        if !existing_matches {
            let mut recovery = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&backup)
                .map_err(|e| format!("无法保留恢复备份：{e}"))?;
            let mut previous = fs::File::open(&target).map_err(|e| e.to_string())?;
            std::io::copy(&mut previous, &mut recovery).map_err(|e| e.to_string())?;
            recovery.sync_all().map_err(|e| e.to_string())?;
            drop(recovery);
        }
        if hash(&backup)? != previous_hash {
            return Err("恢复备份校验失败".into());
        }
        let log = source.with_extension("install.log");
        let output = Command::new(&source)
            .arg("/S")
            .arg(format!("/LOG={}", log.display()))
            .creation_flags(0x08000000)
            .output()
            .map_err(|e| e.to_string())?;
        let code = output.status.code().unwrap_or(-1);
        if code != 0 {
            return Err(format!(
                "Setup 更新失败（{code}）；现有配置与数据保留，安装日志：{}",
                log.display()
            ));
        }
        registered_target(&target)?;
        if registry(INSTALL_KEY, "Version").as_deref() != Some(version.as_str())
            || !target.is_file()
            || hash(&target)? != registry(INSTALL_KEY, "BinarySha256").ok_or("缺少安装文件摘要")?
        {
            return Err("Setup 更新后版本或程序文件不匹配".into());
        }
        installed = true;
        let backup = target.with_extension(format!("exe.previous-{}", &previous_hash[..16]));
        if hash(&backup)? != previous_hash {
            return Err("安装前恢复备份校验失败".into());
        }
        let restart_pid = restart(&target)?;
        Ok(
            json!({"status":"installed","version":version,"restartPid":restart_pid,"rebootRequired":false}),
        )
    })();
    let value = match &result {
        Ok(v) => v.clone(),
        Err(e) => json!({"status":"error","error":e}),
    };
    save_result(&value);
    if result.is_err() && parent_exited && !installed {
        if let Some((target, expected_old)) = original_target {
            if !other_instance(&target) && hash(&target).as_deref() == Ok(expected_old.as_str()) {
                let mut command = Command::new(&target);
                if let Some(parent) = target.parent() {
                    command.current_dir(parent);
                }
                if std::env::args().any(|a| a == "--launch-hidden") {
                    command.arg("--launch-hidden");
                }
                if let Ok(Some((flag, root))) = launch_root() {
                    if flag != "--pilot-root"
                        || fs::read_to_string(root.join(".xwx-rust-pilot"))
                            .ok()
                            .as_deref()
                            == Some("isolated-rust-pilot-v1\n")
                    {
                        command.arg(flag).arg(root);
                    }
                }
                let _ = command
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .creation_flags(0x08000000)
                    .spawn();
            }
        }
    }
    Some(if result.is_ok() { 0 } else { 1 })
}

fn restart(target: &Path) -> Result<u32> {
    let mut command = Command::new(target);
    command.current_dir(target.parent().ok_or("无效安装目录")?);
    if std::env::args().any(|a| a == "--launch-hidden") {
        command.arg("--launch-hidden");
    }
    if let Some((flag, root)) = launch_root()? {
        if flag == "--pilot-root"
            && fs::read_to_string(root.join(".xwx-rust-pilot"))
                .ok()
                .as_deref()
                != Some("isolated-rust-pilot-v1\n")
        {
            return Err("隔离重启目录无效".into());
        }
        command.arg(flag).arg(root);
        if flag == "--pilot-root" && std::env::args().any(|a| a == "--smoke-setup-restart") {
            command.args(["--smoke", "--smoke-setup-restart", "--smoke-exit"]);
        }
    }
    let helper = std::env::current_exe().map_err(|e| e.to_string())?;
    crate::portable_update::launch_and_confirm(
        command,
        target,
        helper.parent().ok_or("无效更新目录")?,
    )
}
fn launch_root() -> Result<Option<(&'static str, PathBuf)>> {
    for flag in ["--pilot-root", "--data-root"] {
        if let Some(root) = crate::argument(flag) {
            return Ok(Some((
                flag,
                fs::canonicalize(root).map_err(|e| format!("无法保留数据目录：{e}"))?,
            )));
        }
    }
    Ok(None)
}
fn save_result(value: &Value) {
    if let Ok(helper) = std::env::current_exe() {
        let _ = fs::write(helper.with_extension("result.json"), value.to_string());
    }
}
pub fn previous_error(root: &Path) -> Option<String> {
    let mut files = fs::read_dir(root.join("updates"))
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name();
            if !name.to_str()?.starts_with("xwx-setup-update-")
                || !name.to_str()?.ends_with(".result.json")
            {
                return None;
            }
            Some((entry.metadata().ok()?.modified().ok()?, entry.path()))
        })
        .collect::<Vec<_>>();
    files.sort_by_key(|item| item.0);
    let value: Value = serde_json::from_slice(&fs::read(files.last()?.1.clone()).ok()?).ok()?;
    (value["status"] == "error").then(|| {
        value["error"]
            .as_str()
            .unwrap_or("Setup 更新失败，配置与数据保留")
            .into()
    })
}

#[cfg(test)]
mod legacy_tests {
    use super::*;

    fn save_link(path: &Path, target: &Path, arguments: &str) {
        use windows::Win32::{System::Com::*, UI::Shell::*};
        use windows_core::Interface;
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(PCWSTR(path_wide(target).as_ptr())).unwrap();
            link.SetArguments(PCWSTR(wide(arguments).as_ptr())).unwrap();
            link.SetWorkingDirectory(PCWSTR(path_wide(target.parent().unwrap()).as_ptr()))
                .unwrap();
            let persist: IPersistFile = link.cast().unwrap();
            persist
                .Save(PCWSTR(path_wide(path).as_ptr()), true)
                .unwrap();
            drop(persist);
            drop(link);
            CoUninitialize();
        }
    }

    #[test]
    fn shortcut_ownership_uses_synthetic_links_without_shell_folder_or_registry_writes() {
        let root = std::env::temp_dir().join(format!(
            "xwx-shortcut-unit-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let link = root.join("fixture.lnk");
        let target = root.join("current").join(APP_FILE);
        let previous = root.join("registered").join(APP_FILE);
        let legacy = root.join("legacy").join(APP_FILE);
        let foreign = root.join("foreign.exe");
        // same_path deliberately requires an existing parent for missing EXEs.
        for path in [&target, &previous, &legacy] {
            fs::create_dir(path.parent().unwrap()).unwrap();
        }
        let proof = |path: &Path, arguments: &str| path == legacy && arguments.is_empty();
        let owned = |previous: Option<&Path>, allow_legacy| {
            shortcut_owned_at(&link, &target, previous, allow_legacy, proof).unwrap()
        };
        assert!(owned(None, false)); // A free slot can be created/restored.
        save_link(&link, &target, "");
        assert!(owned(None, false));
        fs::write(&target, b"fixture executable").unwrap();
        std::env::set_var("XWX_SETUP_SHORTCUT_TEST_ROOT", &root);
        let env_target = Path::new("%XWX_SETUP_SHORTCUT_TEST_ROOT%")
            .join("current")
            .join(APP_FILE);
        save_link(&link, &env_target, "");
        assert!(owned(None, false));
        let staged = target.with_file_name(".xwx-deck-remove.exe");
        fs::rename(&target, &staged).unwrap();
        assert!(owned(None, false));
        std::env::remove_var("XWX_SETUP_SHORTCUT_TEST_ROOT");
        fs::remove_file(staged).unwrap();
        save_link(&link, &previous, "");
        assert!(owned(Some(&previous), true));
        assert!(!owned(None, false)); // Uninstall cannot claim registered/legacy paths.
        save_link(&link, &legacy, "");
        assert!(owned(None, true));
        assert!(!owned(None, false));
        save_link(&link, &legacy, "--hidden");
        assert!(!owned(None, true));
        save_link(&link, &foreign, "");
        let before = fs::read(&link).unwrap();
        assert!(!owned(Some(&previous), true));
        assert_eq!(fs::read(&link).unwrap(), before);
        fs::write(&link, b"unreadable foreign shortcut").unwrap();
        assert!(!owned(None, true));
        assert_eq!(fs::read(&link).unwrap(), b"unreadable foreign shortcut");
        fs::remove_file(link).unwrap();
        for path in [&target, &previous, &legacy] {
            fs::remove_dir(path.parent().unwrap()).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn legacy_product_codes_cannot_be_commands_or_partial_identifiers() {
        assert!(super::valid_product_code(
            "{2394B705-CBAE-43D9-8831-B9FB34AE4F24}"
        ));
        for code in [
            "",
            "/x OtherProduct",
            "{2394B705-CBAE-43D9-8831-B9FB34AE4F24} /quiet",
            "{2394B705-CBAE-43D9-8831-B9FB34AE4F2Z}",
        ] {
            assert!(!super::valid_product_code(code));
        }
    }

    #[test]
    fn purge_setup_data_removes_only_owned_directories_and_preserves_unrelated_files() {
        let root = std::env::temp_dir().join(format!(
            "xwx-purge-unit-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let install_dir = root.join("install");
        let trace_dir = install_dir.join("XwXTrace").join("traces");
        let unrelated_in_install = install_dir.join("user-notes.txt");
        let data_root = root.join("roaming").join("xwxdeck");
        let local_root = root.join("local");
        let local_app = local_root.join("XwX Deck");
        let preserved_local = local_app.join("unrelated-local-file.key");
        let tool_cache = local_app.join("tool-cache").join("abc");
        let device_tool = local_app.join("device-tool");
        let local_webview = local_app.join("EBWebView");
        let appid_webview = local_root.join("app.xwxdeck.desktop").join("EBWebView");

        for dir in [
            &trace_dir,
            &data_root,
            &tool_cache,
            &device_tool,
            &local_webview,
            &appid_webview,
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(trace_dir.join("session.jsonl"), b"{}").unwrap();
        fs::write(&unrelated_in_install, b"keep-me").unwrap();
        fs::write(data_root.join("settings.json"), b"{}").unwrap();
        fs::write(&preserved_local, b"keep-unrelated-local-file").unwrap();
        fs::write(tool_cache.join("xwx-device.exe"), b"bin").unwrap();
        fs::write(device_tool.join("adb.exe"), b"bin").unwrap();
        fs::write(local_webview.join("cache.dat"), b"cache").unwrap();
        fs::write(appid_webview.join("cache.dat"), b"cache").unwrap();

        purge_setup_data_at(
            &install_dir,
            std::slice::from_ref(&data_root),
            Some(&local_root),
        )
        .unwrap();

        assert!(!install_dir.join("XwXTrace").exists());
        assert!(!data_root.exists());
        assert!(!local_app.join("tool-cache").exists());
        assert!(!local_app.join("device-tool").exists());
        assert!(!local_app.join("EBWebView").exists());
        assert!(!local_root.join("app.xwxdeck.desktop").exists());
        // Unrelated files in install dir and LOCALAPPDATA container must survive.
        assert_eq!(fs::read(&unrelated_in_install).unwrap(), b"keep-me");
        assert_eq!(
            fs::read(&preserved_local).unwrap(),
            b"keep-unrelated-local-file"
        );

        // When no unrelated file remains in LOCALAPPDATA\XwX Deck, the empty container is removed.
        fs::remove_file(&preserved_local).unwrap();
        purge_setup_data_at(&install_dir, &[data_root], Some(&local_root)).unwrap();
        assert!(!local_app.exists());

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn purge_setup_data_refuses_symlink_or_non_directory_target() {
        let root = std::env::temp_dir().join(format!(
            "xwx-purge-file-unit-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let install_dir = root.join("install");
        fs::create_dir_all(&install_dir).unwrap();
        // A regular file named XwXTrace is refused rather than silently deleted.
        let non_dir = install_dir.join("XwXTrace");
        fs::write(&non_dir, b"not-a-directory").unwrap();
        let err = purge_setup_data_at(&install_dir, &[], None).unwrap_err();
        assert!(err.contains("跳过非目录或符号链接"));
        assert_eq!(fs::read(&non_dir).unwrap(), b"not-a-directory");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn previous_install_check_ignores_missing_or_foreign_files() {
        let root = std::env::temp_dir().join(format!(
            "xwx-prev-check-unit-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let target = root.join(APP_FILE);
        assert!(check_target(&target, false, false, true, false).is_ok());
        fs::write(&target, b"unrelated executable bytes").unwrap();
        assert!(check_target(&target, false, false, true, false).is_ok());
        assert!(check_target(&target, false, false, false, false).is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
