//! Portable replacement runs in a copied native executable after safe shutdown.
#[cfg(target_os = "windows")]
mod windows {
    use sha2::{Digest, Sha256};
    use std::os::windows::process::CommandExt;
    use std::{
        fs,
        io::Read,
        path::{Path, PathBuf},
        process::Command,
        time::Duration,
    };
    fn hash(path: &Path) -> Result<String, String> {
        let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        let mut buffer = [0u8; 65536];
        loop {
            let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
        }
        Ok(format!("{:x}", hash.finalize()))
    }
    fn regular(path: &Path) -> Result<(), String> {
        let info = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !path.is_absolute()
            || !info.is_file()
            || info.file_type().is_symlink()
            || path.extension().and_then(|s| s.to_str()) != Some("exe")
        {
            return Err("无效便携版路径".into());
        }
        Ok(())
    }
    const STARTUP_TIMEOUT: Duration = Duration::from_secs(45);
    const READY_GRACE: Duration = Duration::from_secs(1);

    fn read_startup_json(path: &Path) -> Result<serde_json::Value, String> {
        let info = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !info.is_file() || info.file_type().is_symlink() || info.len() > 8192 {
            return Err("Invalid startup receipt file".into());
        }
        serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
            .map_err(|_| "Invalid startup receipt contents".into())
    }

    fn startup_directory(path: &Path, nonce: &str) -> Result<(), String> {
        if nonce.len() != 64
            || !nonce.bytes().all(|c| c.is_ascii_hexdigit())
            || !path.is_absolute()
            || path.file_name().and_then(|v| v.to_str())
                != Some(format!("startup-{nonce}").as_str())
            || path
                .parent()
                .and_then(Path::file_name)
                .and_then(|v| v.to_str())
                != Some("updates")
        {
            return Err("Invalid startup receipt directory".into());
        }
        for directory in [path, path.parent().unwrap()] {
            let info = fs::symlink_metadata(directory).map_err(|e| e.to_string())?;
            if !info.is_dir() || info.file_type().is_symlink() {
                return Err("Startup receipt directory must be a regular directory".into());
            }
        }
        Ok(())
    }

    // Called only through the main window's IPC after React commits a usable
    // shell and receives the native runtime state. Spawn success is insufficient.
    pub fn acknowledge_startup() -> Result<(), String> {
        let directory = std::env::var_os("XWX_DECK_UPDATE_READY_DIR");
        let nonce = std::env::var("XWX_DECK_UPDATE_READY_NONCE").ok();
        let (directory, nonce) = match (directory, nonce) {
            (None, None) => return Ok(()),
            (Some(directory), Some(nonce)) => (PathBuf::from(directory), nonce),
            _ => return Err("Incomplete update startup challenge".into()),
        };
        startup_directory(&directory, &nonce)?;
        let challenge = read_startup_json(&directory.join("challenge.json"))?;
        let executable = std::env::current_exe().map_err(|e| e.to_string())?;
        let requested = PathBuf::from(
            challenge["executable"]
                .as_str()
                .ok_or("Missing startup executable")?,
        );
        let actual = fs::canonicalize(&executable).map_err(|e| e.to_string())?;
        let requested = fs::canonicalize(requested).map_err(|e| e.to_string())?;
        let actual_hash = hash(&executable)?;
        if challenge["nonce"] != nonce
            || !actual
                .to_string_lossy()
                .eq_ignore_ascii_case(&requested.to_string_lossy())
            || challenge["sha256"] != actual_hash
        {
            return Err("Update startup challenge does not match this application".into());
        }
        let receipt =
            serde_json::json!({"nonce":nonce,"pid":std::process::id(),"sha256":actual_hash});
        let ready = directory.join("ready.json");
        if ready.exists() {
            return if read_startup_json(&ready)? == receipt {
                Ok(())
            } else {
                Err("A different application already acknowledged startup".into())
            };
        }
        use std::io::Write;
        let _ = fs::remove_file(directory.join("ready.tmp"));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(directory.join("ready.tmp"))
            .map_err(|e| e.to_string())?;
        file.write_all(receipt.to_string().as_bytes())
            .map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        fs::rename(directory.join("ready.tmp"), ready).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn launch_and_confirm(
        mut command: Command,
        target: &Path,
        updates: &Path,
    ) -> Result<u32, String> {
        regular(target)?;
        let target = fs::canonicalize(target).map_err(|e| e.to_string())?;
        let updates = fs::canonicalize(updates).map_err(|e| e.to_string())?;
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).map_err(|e| e.to_string())?;
        let nonce: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let directory = updates.join(format!("startup-{nonce}"));
        fs::create_dir(&directory).map_err(|e| e.to_string())?;
        startup_directory(&directory, &nonce)?;
        let expected = hash(&target)?;
        let challenge = serde_json::json!({"nonce":nonce,"executable":target,"sha256":expected});
        fs::write(directory.join("challenge.json"), challenge.to_string())
            .map_err(|e| e.to_string())?;
        let mut child = command
            .env("XWX_DECK_UPDATE_READY_DIR", &directory)
            .env("XWX_DECK_UPDATE_READY_NONCE", &nonce)
            .env("XWX_DECK_UPDATE_EXPECTED_SHA256", &expected)
            .creation_flags(0x08000000)
            .spawn()
            .map_err(|e| format!("自动启动失败：{e}"))?;
        let started = std::time::Instant::now();
        let mut acknowledged = None;
        loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                return Err(format!(
                    "新版启动未完成，进程已退出（{status}）。新文件与恢复备份均保留，请手动检查。"
                ));
            }
            let ready = directory.join("ready.json");
            if ready.exists() {
                let receipt = read_startup_json(&ready)?;
                if receipt["nonce"] != nonce
                    || receipt["pid"].as_u64() != Some(u64::from(child.id()))
                    || receipt["sha256"] != expected
                {
                    return Err("新版启动确认不匹配。新文件与恢复备份均保留，请手动检查。".into());
                }
                if acknowledged.is_none() && hash(&target)? != expected {
                    return Err("新版文件在启动期间发生变化，已保留恢复备份。".into());
                }
                let at = acknowledged.get_or_insert_with(std::time::Instant::now);
                if at.elapsed() >= READY_GRACE {
                    if hash(&target)? != expected {
                        return Err("启动确认后的文件校验失败，已保留恢复备份。".into());
                    }
                    fs::write(directory.join("confirmed.json"), receipt.to_string())
                        .map_err(|e| e.to_string())?;
                    return Ok(child.id());
                }
            }
            if started.elapsed() >= STARTUP_TIMEOUT {
                return Err(
                    "等待新版就绪超时。新程序可能仍在运行，新文件与恢复备份均保留，请手动检查。"
                        .into(),
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn spawn(source: &Path, launch_hidden: bool) -> Result<(), String> {
        regular(source)?;
        let target = std::env::current_exe().map_err(|e| e.to_string())?;
        regular(&target)?;
        if target.starts_with(source.parent().ok_or("无效下载目录")?) {
            return Err("临时验证程序不能替换自身".into());
        }
        let helper = source
            .parent()
            .unwrap()
            .join(format!("xwx-native-update-{}.exe", std::process::id()));
        fs::copy(&target, &helper).map_err(|e| e.to_string())?;
        let mut command = Command::new(&helper);
        command
            .args(["--install-update"])
            .arg(source)
            .arg("--replace-executable")
            .arg(&target)
            .arg("--expected-sha256")
            .arg(hash(source)?)
            .arg("--parent-pid")
            .arg(std::process::id().to_string());
        if launch_hidden {
            command.arg("--launch-hidden");
        }
        let args: Vec<_> = std::env::args().collect();
        for flag in ["--pilot-root", "--data-root"] {
            if let Some(value) = args.windows(2).find(|pair| pair[0] == flag) {
                let root = fs::canonicalize(&value[1]).map_err(|e| e.to_string())?;
                command.arg(flag).arg(root);
            }
        }
        command
            .creation_flags(0x08000000)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    pub const AUTOMATIC_INSTALL_IDLE_MS: u64 = 900_000;
    pub fn idle_ready(idle_ms: u64) -> bool {
        idle_ms >= AUTOMATIC_INSTALL_IDLE_MS
    }
    pub fn idle_for_automatic_install() -> bool {
        #[repr(C)]
        struct LastInput {
            size: u32,
            time: u32,
        }
        #[link(name = "user32")]
        extern "system" {
            fn GetLastInputInfo(info: *mut LastInput) -> i32;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetTickCount() -> u32;
        }
        let mut input = LastInput {
            size: std::mem::size_of::<LastInput>() as u32,
            time: 0,
        };
        unsafe {
            GetLastInputInfo(&mut input) != 0
                && idle_ready(u64::from(GetTickCount().wrapping_sub(input.time)))
        }
    }
    fn relaunch_unchanged(target: &Path, args: &[String]) {
        let mut command = Command::new(target);
        if let Some(parent) = target.parent() {
            command.current_dir(parent);
        }
        if args.iter().any(|arg| arg == "--launch-hidden") {
            command.arg("--launch-hidden");
        }
        for flag in ["--pilot-root", "--data-root"] {
            if let Some(value) = args.windows(2).find(|pair| pair[0] == flag) {
                if let Ok(root) = fs::canonicalize(&value[1]) {
                    if flag != "--pilot-root"
                        || fs::read_to_string(root.join(".xwx-rust-pilot"))
                            .ok()
                            .as_deref()
                            == Some("isolated-rust-pilot-v1\n")
                    {
                        command.arg(flag).arg(root);
                    }
                }
            }
        }
        let _ = command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(0x08000000)
            .spawn();
    }
    fn save_result(status: &str, error: Option<&str>) {
        if let Ok(path) = std::env::current_exe() {
            let mut value = serde_json::json!({ "status": status });
            if let Some(error) = error {
                value["error"] = serde_json::json!(error);
            }
            let _ = fs::write(path.with_extension("result.json"), value.to_string());
        }
    }
    pub fn previous_error(root: &Path) -> Option<String> {
        let mut files = fs::read_dir(root.join("updates"))
            .ok()?
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let name = entry.file_name();
                let name = name.to_str()?;
                if !name.starts_with("xwx-native-update-") {
                    return None;
                }
                let is_result = name.ends_with(".result.json");
                let is_error = name.ends_with(".error.txt");
                if !is_result && !is_error {
                    return None;
                }
                let modified = entry.metadata().ok()?.modified().ok()?;
                // Prefer structured .result.json over legacy .error.txt on identical timestamps.
                Some((modified, is_result, entry.path()))
            })
            .collect::<Vec<_>>();
        files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let (_, is_result, latest) = files.last()?;
        if *is_result {
            let value: serde_json::Value = serde_json::from_slice(&fs::read(latest).ok()?).ok()?;
            return (value["status"] == "error").then(|| {
                value["error"]
                    .as_str()
                    .unwrap_or("便携版更新失败，原程序与数据保留")
                    .into()
            });
        }
        let text = fs::read_to_string(latest).ok()?;
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }
    pub fn worker() -> Option<i32> {
        let args: Vec<_> = std::env::args().collect();
        if !args.iter().any(|s| s == "--install-update") {
            return None;
        }
        let argument = |name: &str| {
            args.windows(2)
                .find(|a| a[0] == name)
                .map(|a| a[1].clone())
                .ok_or_else(|| format!("Missing {name}"))
        };
        let mut parent_exited = false;
        let mut replaced_target = false;
        let mut original_target: Option<(PathBuf, String)> = None;
        let result = (|| -> Result<(), String> {
            let source = PathBuf::from(argument("--install-update")?);
            let target = PathBuf::from(argument("--replace-executable")?);
            let expected = argument("--expected-sha256")?;
            let pid = argument("--parent-pid")?
                .parse::<u32>()
                .map_err(|e| e.to_string())?;
            regular(&source)?;
            regular(&target)?;
            let executable = std::env::current_exe().map_err(|e| e.to_string())?;
            if pid == 0
                || source == target
                || source.parent() != executable.parent()
                || source
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|s| s.to_str())
                    != Some("updates")
                || hash(&source)? != expected
            {
                return Err("更新路径或 SHA-256 不匹配".into());
            }
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
                fn WaitForSingleObject(handle: *mut std::ffi::c_void, millis: u32) -> u32;
                fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
                fn GetLastError() -> u32;
            }
            // SYNCHRONIZE (0x00100000) lets WaitForSingleObject wake immediately upon exit.
            let handle = unsafe { OpenProcess(0x00100000, 0, pid) };
            if handle.is_null() {
                if unsafe { GetLastError() } != 87 {
                    return Err("无法确认旧程序已退出".into());
                }
            } else {
                let waited = unsafe { WaitForSingleObject(handle, 60_000) };
                unsafe {
                    CloseHandle(handle);
                }
                if waited != 0 {
                    return Err("旧程序仍运行，未替换".into());
                }
            }
            parent_exited = true;
            let target_hash = hash(&target)?;
            original_target = Some((target.clone(), target_hash.clone()));
            if hash(&source)? != expected {
                return Err("安装包已被修改".into());
            }
            let backup = target.with_extension(format!("exe.previous-{}", &target_hash[..16]));
            if backup.exists() {
                if fs::symlink_metadata(&backup)
                    .is_ok_and(|info| info.is_file() && !info.file_type().is_symlink())
                    && hash(&backup).as_deref() == Ok(target_hash.as_str())
                {
                    let _ = fs::remove_file(&backup);
                } else {
                    return Err("检测到已有更新恢复备份，请先检查".into());
                }
            }
            for attempt in 0..20 {
                match fs::rename(&target, &backup) {
                    Ok(()) => break,
                    Err(e) if attempt < 19 && e.kind() == std::io::ErrorKind::PermissionDenied => {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    Err(e) => return Err(e.to_string()),
                }
            }
            let replaced = (|| -> Result<(), String> {
                fs::copy(&source, &target).map_err(|e| e.to_string())?;
                if hash(&target)? != expected {
                    return Err("替换后校验失败".into());
                }
                Ok(())
            })();
            if let Err(e) = replaced {
                let _ = fs::remove_file(&target);
                fs::rename(&backup, &target).map_err(|e| e.to_string())?;
                return Err(e);
            }
            replaced_target = true;
            let mut command = Command::new(&target);
            command.current_dir(target.parent().unwrap());
            if args.iter().any(|arg| arg == "--launch-hidden") {
                command.arg("--launch-hidden");
            }
            for flag in ["--pilot-root", "--data-root"] {
                if let Some(value) = args.windows(2).find(|pair| pair[0] == flag) {
                    let root = fs::canonicalize(&value[1]).map_err(|e| e.to_string())?;
                    if flag == "--pilot-root"
                        && fs::read_to_string(root.join(".xwx-rust-pilot"))
                            .ok()
                            .as_deref()
                            != Some("isolated-rust-pilot-v1\n")
                    {
                        return Err("隔离数据目录无效".into());
                    }
                    command.arg(flag).arg(root);
                }
            }
            launch_and_confirm(command, &target, source.parent().unwrap())
                .map_err(|error| format!("{error} 恢复备份：{}", backup.display()))?;
            Ok(())
        })();
        if let Err(error) = result {
            if let Ok(path) = std::env::current_exe() {
                let _ = fs::write(path.with_extension("error.txt"), &error);
            }
            save_result("error", Some(&error));
            // Only reopen the original executable when the parent already exited
            // and replacement never committed (exact pre-swap bytes still on disk).
            if parent_exited && !replaced_target {
                if let Some((target, expected_old)) = original_target {
                    if regular(&target).is_ok()
                        && hash(&target).as_deref() == Ok(expected_old.as_str())
                    {
                        relaunch_unchanged(&target, &args);
                    }
                }
            }
            Some(1)
        } else {
            save_result("ok", None);
            Some(0)
        }
    }
}
#[cfg(target_os = "windows")]
pub use windows::{
    acknowledge_startup, idle_for_automatic_install, idle_ready, launch_and_confirm,
    previous_error, spawn, worker,
};

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::windows::{idle_ready, previous_error, AUTOMATIC_INSTALL_IDLE_MS};

    #[test]
    fn unattended_update_requires_fifteen_idle_minutes_without_clock_window() {
        assert!(!idle_ready(0));
        assert!(!idle_ready(AUTOMATIC_INSTALL_IDLE_MS - 1));
        assert!(idle_ready(AUTOMATIC_INSTALL_IDLE_MS));
        assert!(idle_ready(AUTOMATIC_INSTALL_IDLE_MS + 60_000));
    }

    #[test]
    fn successful_portable_result_clears_older_error_artifact() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("xwx-portable-err-{}-{nonce}", std::process::id()));
        let updates = root.join("updates");
        std::fs::create_dir_all(&updates).unwrap();
        std::fs::write(updates.join("xwx-native-update-1.error.txt"), "旧失败原因").unwrap();
        assert_eq!(previous_error(&root).as_deref(), Some("旧失败原因"));
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(
            updates.join("xwx-native-update-2.result.json"),
            r#"{"status":"ok"}"#,
        )
        .unwrap();
        assert_eq!(previous_error(&root), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
