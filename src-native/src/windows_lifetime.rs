//! A normal GUI launch must not inherit a launcher's kill-on-close job.
use std::ffi::c_void;
use windows::{
    core::{Interface, BSTR},
    Win32::{
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, IServiceProvider,
                CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
            },
            Variant::VARIANT,
        },
        UI::Shell::{
            IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows,
            SID_STopLevelBrowser, ShellWindows, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH,
        },
    },
};

#[repr(C)]
#[derive(Default)]
#[cfg(test)]
struct BasicLimits {
    process_time: i64,
    job_time: i64,
    flags: u32,
    minimum: usize,
    maximum: usize,
    active: u32,
    affinity: usize,
    priority: u32,
    scheduling: u32,
}
#[repr(C)]
#[derive(Default)]
#[cfg(test)]
struct Limits {
    basic: BasicLimits,
    io: [u64; 6],
    process: usize,
    job: usize,
    peak_process: usize,
    peak_job: usize,
}
#[link(name = "kernel32")]
unsafe extern "system" {
    #[cfg(test)]
    fn QueryInformationJobObject(
        job: *mut c_void,
        class: u32,
        info: *mut c_void,
        size: u32,
        returned: *mut u32,
    ) -> i32;
    fn IsProcessInJob(process: *mut c_void, job: *mut c_void, result: *mut i32) -> i32;
    #[cfg(test)]
    fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> *mut c_void;
    #[cfg(test)]
    fn SetInformationJobObject(job: *mut c_void, class: u32, info: *const c_void, size: u32)
        -> i32;
    #[cfg(test)]
    fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
}
#[cfg(test)]
const KILL_ON_CLOSE: u32 = 0x2000;

fn in_job() -> Result<bool, String> {
    let mut result = 0;
    if unsafe { IsProcessInJob(-1isize as *mut c_void, std::ptr::null_mut(), &mut result) } == 0 {
        return Err(format!(
            "无法核对启动进程归属：{}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(result != 0)
}

// Use the desktop Explorer, not a Shell.Application instance in this job.
// Source: Microsoft's Execute in Explorer sample.
fn launch_from_explorer(arguments: &str) -> Result<(), String> {
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let result = (|| -> windows::core::Result<()> {
            let shell_windows: IShellWindows =
                CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
            let empty = VARIANT::default();
            let mut hwnd = 0;
            let desktop = shell_windows.FindWindowSW(
                &empty,
                &empty,
                SWC_DESKTOP,
                &mut hwnd,
                SWFO_NEEDDISPATCH,
            )?;
            let services: IServiceProvider = desktop.cast()?;
            let browser: IShellBrowser = services.QueryService(&SID_STopLevelBrowser)?;
            let background: windows::Win32::System::Com::IDispatch = browser
                .QueryActiveShellView()?
                .GetItemObject(SVGIO_BACKGROUND)?;
            let folder: IShellFolderViewDual = background.cast()?;
            let shell: IShellDispatch2 = folder.Application()?.cast()?;
            shell.ShellExecute(
                &BSTR::from(executable.as_os_str().to_string_lossy().as_ref()),
                &VARIANT::from(arguments),
                &empty,
                &VARIANT::from("open"),
                &VARIANT::from(1i32),
            )
        })();
        CoUninitialize();
        result.map_err(|e| format!("无法通过资源管理器独立启动 XwX Deck：{e}"))
    }
}

fn should_detach_launch(args: &[std::ffi::OsString], update_handoff: bool) -> bool {
    // Explorer's child may have its own compatibility job. It has already
    // crossed the launcher's boundary and must not hand off repeatedly.
    // An update-restarted child owns the startup readiness challenge and PID
    // tracked by the update helper; handing off via Explorer drops the env vars
    // and exits early, falsely failing launch_and_confirm().
    if update_handoff || args.iter().any(|arg| arg == "--independent-launch") {
        return false;
    }
    // RPC, validation and update helpers retain their explicit process owner.
    args.is_empty() || args.len() == 1 && (args[0] == "--hidden" || args[0] == "--launch-hidden")
}

pub(crate) fn detach_normal_launch() -> Result<bool, String> {
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    let update_handoff = std::env::var_os("XWX_DECK_UPDATE_READY_DIR").is_some()
        || std::env::var_os("XWX_DECK_UPDATE_READY_NONCE").is_some();
    if !should_detach_launch(&args, update_handoff) {
        return Ok(false);
    }
    if !in_job()? {
        return Ok(false);
    }
    // A harmless inner job can still be nested in a kill-on-close outer job.
    // One job's limit flags cannot prove independence from the full chain.
    args.push("--independent-launch".into());
    let arguments = args
        .iter()
        .map(|arg| arg.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    launch_from_explorer(&arguments)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::File,
        os::windows::io::{AsRawHandle, FromRawHandle},
        path::Path,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    fn wait(path: &Path) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !path.exists() {
            assert!(
                Instant::now() < deadline,
                "lifetime fixture timed out: {}",
                path.display()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    #[test]
    fn lifetime_fixture() {
        let root = std::env::var_os("XWX_LIFETIME_FIXTURE_ROOT")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                let args: Vec<_> = std::env::args_os().collect();
                args.iter()
                    .position(|a| a == "--logfile")
                    .and_then(|at| args.get(at + 1))
                    .and_then(|file| Path::new(file).parent().map(Path::to_path_buf))
            });
        let Some(root) = root else {
            return;
        };
        if std::env::var_os("XWX_LIFETIME_FIXTURE_ROOT").is_some() {
            wait(&root.join("go"));
            assert!(in_job().unwrap());
            launch_from_explorer(&format!(
                "--exact windows_lifetime::tests::lifetime_fixture --nocapture --logfile \"{}\"",
                root.join("detached.log").display()
            ))
            .unwrap();
            wait(&root.join("never-written"));
        } else {
            let mut limits = Limits::default();
            if in_job().unwrap() {
                assert_ne!(
                    unsafe {
                        QueryInformationJobObject(
                            std::ptr::null_mut(),
                            9,
                            (&mut limits as *mut Limits).cast(),
                            std::mem::size_of::<Limits>() as u32,
                            std::ptr::null_mut(),
                        )
                    },
                    0
                );
            }
            std::fs::write(root.join("job-flags"), limits.basic.flags.to_string()).unwrap();
            assert_eq!(limits.basic.flags & KILL_ON_CLOSE, 0);
            std::fs::write(root.join("ready"), b"outside launcher job").unwrap();
            wait(&root.join("job-closed"));
            std::fs::write(root.join("survived"), b"alive after launcher job closed").unwrap();
        }
    }
    #[test]
    fn independent_gui_survives_launcher_job_shutdown() {
        let root = std::env::temp_dir().join(format!(
            "xwx-lifetime-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        assert!(!handle.is_null());
        let job = unsafe { File::from_raw_handle(handle) };
        let mut limits = Limits::default();
        limits.basic.flags = KILL_ON_CLOSE;
        assert_ne!(
            unsafe {
                SetInformationJobObject(
                    handle,
                    9,
                    (&limits as *const Limits).cast(),
                    std::mem::size_of::<Limits>() as u32,
                )
            },
            0
        );
        let mut relay = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "windows_lifetime::tests::lifetime_fixture",
                "--nocapture",
            ])
            .env("XWX_LIFETIME_FIXTURE_ROOT", &root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(File::create(root.join("relay.log")).unwrap())
            .spawn()
            .unwrap();
        assert_ne!(
            unsafe { AssignProcessToJobObject(handle, relay.as_raw_handle()) },
            0
        );
        std::fs::write(root.join("go"), b"go").unwrap();
        wait(&root.join("ready"));
        drop(job);
        // Windows may report exit code 0 for job-close termination.
        relay.wait().unwrap();
        std::fs::write(root.join("job-closed"), b"closed").unwrap();
        wait(&root.join("survived"));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn update_restart_challenge_never_detaches_via_explorer() {
        let hidden = vec![std::ffi::OsString::from("--launch-hidden")];
        assert!(should_detach_launch(&[], false));
        assert!(should_detach_launch(&hidden, false));
        assert!(!should_detach_launch(&[], true));
        assert!(!should_detach_launch(&hidden, true));
        assert!(!should_detach_launch(
            &[std::ffi::OsString::from("--independent-launch")],
            false
        ));
    }
}
