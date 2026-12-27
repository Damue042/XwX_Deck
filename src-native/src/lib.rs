mod core;
mod edition;
mod embedded_assets;
mod embedded_fonts;
mod isolated_webview;
mod language;
#[cfg(target_os = "macos")]
mod macos_update;
mod portable_update;
mod renderer_preferences;
#[cfg(feature = "update-validation")]
mod update_validation;
#[cfg(target_os = "macos")]
mod webcrypto_store;
mod webview_cache;
#[cfg(windows)]
mod windows_lifetime;
#[cfg(target_os = "windows")]
mod windows_menus;
#[cfg(target_os = "windows")]
mod windows_recovery;
#[cfg(target_os = "windows")]
mod windows_reveal;
#[cfg(target_os = "windows")]
mod windows_setup;
#[cfg(target_os = "windows")]
mod windows_tray;
use core::{Pilot, Shared};
use serde_json::{json, Value};
use std::{
    io::{BufRead, Write},
    path::PathBuf,
};
use tauri::{Emitter, Manager};
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

mod desktop_notifications {
    use serde_json::Value;
    use std::path::Path;
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    use std::sync::OnceLock;
    use std::sync::{Arc, Mutex};

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    type ActionCallback = Arc<dyn Fn(&str) + Send + Sync>;

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    static ACTION_HANDLER: OnceLock<ActionCallback> = OnceLock::new();
    static LAST_REMINDER: Mutex<Option<Value>> = Mutex::new(None);

    #[cfg(target_os = "windows")]
    const AUMID: &str = "app.xwxdeck.desktop";
    #[cfg(target_os = "windows")]
    const TOAST_TAG: &str = "official-quota";
    #[cfg(target_os = "windows")]
    const TOAST_GROUP: &str = "xwx-deck";
    #[cfg(target_os = "windows")]
    static ACTIVE_WIN_TOAST: Mutex<Option<windows::UI::Notifications::ToastNotification>> =
        Mutex::new(None);

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    fn dispatch_action(action: &str) {
        if let Some(handler) = ACTION_HANDLER.get() {
            handler(action);
        }
    }

    #[cfg(target_os = "windows")]
    fn escape_xml(input: &str) -> String {
        let mut out = String::with_capacity(input.len());
        for ch in input.chars() {
            match ch {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\'' => out.push_str("&apos;"),
                _ => out.push(ch),
            }
        }
        out
    }

    #[cfg(target_os = "windows")]
    fn build_toast_xml(title: &str, body: &str, disable_label: &str, open_label: &str) -> String {
        let actions = if !disable_label.is_empty() && !open_label.is_empty() {
            format!(
                r#"<actions><action content="{}" arguments="disable-preserve-official-login" activationType="foreground" /><action content="{}" arguments="open" activationType="foreground" /></actions>"#,
                escape_xml(disable_label),
                escape_xml(open_label),
            )
        } else {
            String::new()
        };
        format!(
            r#"<toast launch="open"><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual>{}</toast>"#,
            escape_xml(title),
            escape_xml(body),
            actions,
        )
    }

    #[cfg(target_os = "windows")]
    fn register_aumid(data_root: &Path) {
        use windows::core::{w, PCWSTR};
        use windows::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, REG_SZ,
        };
        use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

        unsafe {
            let _ = SetCurrentProcessExplicitAppUserModelID(w!("app.xwxdeck.desktop"));
        }
        let icon_path = data_root.join("notification-icon.png");
        if !icon_path.exists() {
            let _ = std::fs::write(&icon_path, include_bytes!("../../assets/icon.png"));
        }
        let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
        let subkey = wide(&format!(r"Software\Classes\AppUserModelId\{AUMID}"));
        let mut key = HKEY::default();
        let created =
            unsafe { RegCreateKeyW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), &mut key) };
        if created.is_err() {
            return;
        }
        let set_sz = |name: &str, value: &str| {
            let name_w = wide(name);
            let val_w = wide(value);
            let bytes =
                unsafe { std::slice::from_raw_parts(val_w.as_ptr().cast::<u8>(), val_w.len() * 2) };
            unsafe {
                let _ = RegSetValueExW(key, PCWSTR(name_w.as_ptr()), None, REG_SZ, Some(bytes));
            }
        };
        set_sz("DisplayName", "XwX Deck");
        if icon_path.is_file() {
            set_sz("IconUri", &icon_path.to_string_lossy());
        }
        unsafe {
            let _ = RegCloseKey(key);
        }
    }

    #[cfg(target_os = "macos")]
    extern "C" {
        fn deck_macos_init_notifications(callback: extern "C" fn(*const std::ffi::c_char));
        fn deck_macos_notify_official_quota(
            title: *const std::ffi::c_char,
            body: *const std::ffi::c_char,
            disable_label: *const std::ffi::c_char,
            open_label: *const std::ffi::c_char,
        ) -> std::ffi::c_int;
        fn deck_macos_clear_official_quota_notification();
    }

    #[cfg(target_os = "macos")]
    extern "C" fn macos_notification_callback(action: *const std::ffi::c_char) {
        if action.is_null() {
            return;
        }
        if let Ok(value) = unsafe { std::ffi::CStr::from_ptr(action) }.to_str() {
            dispatch_action(value);
        }
    }

    pub fn init(data_root: &Path, isolated: bool, on_action: Arc<dyn Fn(&str) + Send + Sync>) {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        let _ = ACTION_HANDLER.set(on_action);
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let _ = on_action;
        #[cfg(not(target_os = "windows"))]
        let _ = data_root;
        if !isolated {
            #[cfg(target_os = "windows")]
            register_aumid(data_root);
            #[cfg(target_os = "macos")]
            unsafe {
                deck_macos_init_notifications(macos_notification_callback);
            }
        }
    }

    pub fn remember(reminder: &Value) {
        if let Ok(mut slot) = LAST_REMINDER.lock() {
            *slot = Some(reminder.clone());
        }
    }

    pub fn last_reminder() -> Option<Value> {
        LAST_REMINDER.lock().ok().and_then(|slot| slot.clone())
    }

    #[cfg(target_os = "windows")]
    fn ensure_winrt() {
        use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
    }

    pub fn show_official_quota(reminder: &Value, isolated: bool) -> bool {
        remember(reminder);
        if isolated {
            return false;
        }
        let title = reminder["title"].as_str().unwrap_or("");
        let body = reminder["body"].as_str().unwrap_or("");
        let disable_label = reminder["primaryAction"].as_str().unwrap_or("");
        let open_label = reminder["openAction"].as_str().unwrap_or("");
        if title.is_empty() || body.is_empty() {
            return false;
        }
        #[cfg(target_os = "windows")]
        {
            use windows::core::{Interface, HSTRING};
            use windows::Data::Xml::Dom::XmlDocument;
            use windows::Foundation::TypedEventHandler;
            use windows::UI::Notifications::{
                ToastActivatedEventArgs, ToastNotification, ToastNotificationManager,
            };

            ensure_winrt();
            let xml = build_toast_xml(title, body, disable_label, open_label);
            let result: windows_core::Result<()> = (|| {
                let doc = XmlDocument::new()?;
                doc.LoadXml(&HSTRING::from(xml))?;
                let toast = ToastNotification::CreateToastNotification(&doc)?;
                let _ = toast.SetTag(&HSTRING::from(TOAST_TAG));
                let _ = toast.SetGroup(&HSTRING::from(TOAST_GROUP));
                toast.Activated(&TypedEventHandler::<
                    ToastNotification,
                    windows_core::IInspectable,
                >::new(move |_, args| {
                    let arg_str = args
                        .as_ref()
                        .and_then(|value| value.cast::<ToastActivatedEventArgs>().ok())
                        .and_then(|activated| activated.Arguments().ok())
                        .map(|h| h.to_string())
                        .unwrap_or_else(|| "open".into());
                    dispatch_action(if arg_str.is_empty() { "open" } else { &arg_str });
                    Ok(())
                }))?;
                let notifier =
                    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?;
                notifier.Show(&toast)?;
                if let Ok(mut slot) = ACTIVE_WIN_TOAST.lock() {
                    *slot = Some(toast);
                }
                Ok(())
            })();
            if let Err(ref err) = result {
                eprintln!("[xwx-deck] windows toast notification failed: {err:?}");
            }
            result.is_ok()
        }
        #[cfg(target_os = "macos")]
        {
            use std::ffi::CString;
            let (Ok(c_title), Ok(c_body), Ok(c_disable), Ok(c_open)) = (
                CString::new(title),
                CString::new(body),
                CString::new(disable_label),
                CString::new(open_label),
            ) else {
                return false;
            };
            unsafe {
                deck_macos_notify_official_quota(
                    c_title.as_ptr(),
                    c_body.as_ptr(),
                    c_disable.as_ptr(),
                    c_open.as_ptr(),
                ) != 0
            }
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let _ = (disable_label, open_label);
            false
        }
    }

    pub fn show_official_quota_disabled(language: &str, isolated: bool) -> bool {
        if isolated {
            return false;
        }
        let (title, body) = crate::core::official_quota_disabled_copy(language);
        show_official_quota(
            &serde_json::json!({
                "title": title,
                "body": body,
                "primaryAction": "",
                "openAction": "",
            }),
            false,
        )
    }

    pub fn clear_official_quota(isolated: bool) {
        if let Ok(mut slot) = LAST_REMINDER.lock() {
            *slot = None;
        }
        if !isolated {
            #[cfg(target_os = "windows")]
            {
                use windows::core::HSTRING;
                use windows::UI::Notifications::ToastNotificationManager;
                ensure_winrt();
                if let Ok(history) = ToastNotificationManager::History() {
                    let _ = history.RemoveGroupedTagWithId(
                        &HSTRING::from(TOAST_TAG),
                        &HSTRING::from(TOAST_GROUP),
                        &HSTRING::from(AUMID),
                    );
                }
                if let Ok(mut slot) = ACTIVE_WIN_TOAST.lock() {
                    *slot = None;
                }
            }
            #[cfg(target_os = "macos")]
            unsafe {
                deck_macos_clear_official_quota_notification();
            }
        }
    }
}

static OFFICIAL_QUOTA_LAST_LIVE_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
static OFFICIAL_QUOTA_CHECK_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
const OFFICIAL_QUOTA_LIVE_THROTTLE_MS: u64 = 60_000;
const OFFICIAL_QUOTA_BG_INTERVAL_MS: u64 = 600_000;

fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn trigger_official_quota_check(
    app: tauri::AppHandle,
    shared: Shared,
    min_live_interval_ms: u64,
    isolated: bool,
) {
    if isolated {
        return;
    }
    if OFFICIAL_QUOTA_CHECK_IN_FLIGHT
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        )
        .is_err()
    {
        return;
    }
    tauri::async_runtime::spawn(async move {
        struct Guard;
        impl Drop for Guard {
            fn drop(&mut self) {
                OFFICIAL_QUOTA_CHECK_IN_FLIGHT.store(false, std::sync::atomic::Ordering::Release);
            }
        }
        let _guard = Guard;
        let target = { shared.lock().await.official_quota_reminder_target() };
        let Some((job, _)) = target else {
            return;
        };
        let now_ms = now_epoch_ms();
        let last_ms = OFFICIAL_QUOTA_LAST_LIVE_MS.load(std::sync::atomic::Ordering::Acquire);
        let do_live = last_ms == 0 || now_ms.saturating_sub(last_ms) >= min_live_interval_ms;
        let account = if do_live {
            OFFICIAL_QUOTA_LAST_LIVE_MS.store(now_ms, std::sync::atomic::Ordering::Release);
            match job.execute().await {
                Ok(account) => account,
                Err(_) => return,
            }
        } else {
            match job.cached() {
                Ok(account) => account,
                Err(_) => return,
            }
        };
        let evaluated = {
            shared
                .lock()
                .await
                .evaluate_official_quota_reminder(&account, false, false)
        };
        if evaluated["shouldRemind"] != true {
            return;
        }
        let reminder = evaluated["reminder"].clone();
        let account_key = reminder["accountKey"].as_str().unwrap_or("").to_owned();
        let reset_at = reminder["resetAt"].as_u64();
        let main_focused = app.get_webview_window("main").is_some_and(|w| {
            w.is_visible().unwrap_or(false)
                && !w.is_minimized().unwrap_or(false)
                && w.is_focused().unwrap_or(false)
        });
        if main_focused {
            desktop_notifications::remember(&reminder);
            shared
                .lock()
                .await
                .mark_official_quota_reminded(&account_key, reset_at, false);
            let _ = app.emit("pilot-official-quota-reminder", &reminder);
        } else if desktop_notifications::show_official_quota(&reminder, isolated) {
            shared
                .lock()
                .await
                .mark_official_quota_reminded(&account_key, reset_at, false);
        }
    });
}

fn official_quota_notifications_suppressed() -> bool {
    let has_pilot_root = std::env::args().any(|a| a == "--pilot-root");
    let allow_smoke = std::env::args().any(|a| a == "--smoke-official-quota-reminder");
    has_pilot_root && !allow_smoke
}

fn handle_official_quota_notification_action(app: tauri::AppHandle, shared: Shared, action: &str) {
    let isolated = official_quota_notifications_suppressed();
    if action == "disable-preserve-official-login" {
        tauri::async_runtime::spawn(async move {
            let reminder = desktop_notifications::last_reminder();
            desktop_notifications::clear_official_quota(isolated);
            let (result, language) = {
                let mut pilot = shared.lock().await;
                if let Some(ref rem) = reminder {
                    if let Some(key) = rem["accountKey"].as_str() {
                        pilot.mark_official_quota_reminded(key, rem["resetAt"].as_u64(), true);
                    }
                }
                let updated = pilot
                    .call(
                        "updateCodexEnhancements",
                        &[json!({"preserveOfficialLogin": false})],
                    )
                    .await;
                let state = pilot.state();
                let lang = state["language"].as_str().unwrap_or("zh-CN").to_owned();
                sync_trace_tray(&app, &state, false);
                let _ = app.emit("pilot-state", &state);
                (updated, lang)
            };
            match result {
                Ok(enhancements) => {
                    let _ = app.emit("pilot-metadata", ());
                    let _ = app.emit(
                        "pilot-official-quota-reminder-resolved",
                        json!({"ok": true, "enhancements": enhancements}),
                    );
                    let main_focused = app.get_webview_window("main").is_some_and(|w| {
                        w.is_visible().unwrap_or(false)
                            && !w.is_minimized().unwrap_or(false)
                            && w.is_focused().unwrap_or(false)
                    });
                    if !main_focused {
                        let _ = desktop_notifications::show_official_quota_disabled(
                            &language, isolated,
                        );
                    }
                }
                Err(error) => {
                    let wake = app.clone();
                    let _ = app.run_on_main_thread(move || show_main(&wake));
                    let _ = app.emit(
                        "pilot-official-quota-reminder-resolved",
                        json!({"ok": false, "error": error}),
                    );
                }
            }
        });
    } else {
        let reminder = desktop_notifications::last_reminder();
        let wake = app.clone();
        let _ = app.run_on_main_thread(move || show_main(&wake));
        if let Some(mut rem) = reminder {
            rem["openModels"] = json!(true);
            let _ = app.emit("pilot-official-quota-reminder", &rem);
        } else {
            let _ = app.emit("pilot-official-quota-reminder-open-models", ());
        }
    }
}

#[cfg(target_os = "macos")]
enum MacInstallOutcome {
    Launched,
    Deferred,
}

#[cfg(target_os = "macos")]
async fn install_macos_update(
    app: &tauri::AppHandle,
    pilot: Shared,
    result: Value,
    unattended: bool,
) -> Result<MacInstallOutcome, String> {
    let updates = pilot.lock().await.updates_context();
    let _lease = updates.claim_install()?;
    let root = pilot.lock().await.root.clone();
    let path = PathBuf::from(result["path"].as_str().ok_or("无效安装包")?);
    let version = result["targetVersion"]
        .as_str()
        .ok_or("无效更新版本")?
        .to_owned();
    let launch_hidden = unattended
        && app.get_webview_window("main").is_some_and(|window| {
            !window.is_visible().unwrap_or(true) || window.is_minimized().unwrap_or(false)
        });
    let job = tauri::async_runtime::spawn_blocking(move || {
        macos_update::prepare(&path, &version, &root, launch_hidden)
    })
    .await
    .map_err(|e| e.to_string())??;
    #[cfg(feature = "update-validation")]
    update_validation::after_stage(&pilot.lock().await.root)?;
    // Revalidate the selected release outside Pilot's mutex before stopping Trace.
    let verified_path = match updates.installer().await {
        Ok(verified) => verified,
        Err(error) => {
            macos_update::discard(job);
            return Err(error);
        }
    };
    let mut state = pilot.lock().await;
    // User input, opt-out or an active request/tool wait during staging defers unattended installation.
    if unattended
        && (state.request_busy()
            || !state.automatic_update_eligible()
            || !macos_update::idle_for_automatic_install())
    {
        macos_update::discard(job);
        return Ok(MacInstallOutcome::Deferred);
    }
    if let Err(error) = state.stop_for_install(&verified_path).await {
        macos_update::discard(job);
        return Err(error);
    }
    if let Err(error) = macos_update::launch(job) {
        if let Ok(resumed) = state.call("resumeTracing", &[]).await {
            let _ = app.emit("pilot-state", resumed);
        }
        return Err(error);
    }
    drop(state);
    app.exit(0);
    Ok(MacInstallOutcome::Launched)
}

#[cfg(target_os = "windows")]
fn spawn_windows_update(
    path: &std::path::Path,
    state: &Value,
    launch_hidden: bool,
) -> Result<(), String> {
    if path
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.ends_with("-setup.exe"))
    {
        windows_setup::spawn(
            path,
            state["sha256"].as_str().ok_or("缺少 Setup 校验值")?,
            state["targetVersion"].as_str().ok_or("缺少 Setup 版本")?,
            launch_hidden,
        )
    } else if windows_setup::is_registered() {
        Err("安装版必须通过 Setup 更新，不能替换为便携版文件".into())
    } else {
        portable_update::spawn(path, launch_hidden)
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
const UPDATE_INITIAL_CHECK_MS: u64 = 6_000;
#[cfg(any(target_os = "windows", target_os = "macos"))]
const UPDATE_CHECK_INTERVAL_MS: u64 = 1_800_000;
#[cfg(any(target_os = "windows", target_os = "macos"))]
const UPDATE_ACTIVITY_COOLDOWN_MS: u64 = 300_000;
#[cfg(any(target_os = "windows", target_os = "macos"))]
const UPDATE_RETRY_BACKOFF_MS: [u64; 2] = [300_000, 1_800_000];
#[cfg(any(target_os = "windows", target_os = "macos"))]
const UPDATE_MAX_AUTO_FAILURES: u32 = 3;

#[cfg(any(target_os = "windows", target_os = "macos"))]
struct UpdateClock {
    last_instant: std::time::Instant,
    last_wall: std::time::SystemTime,
    elapsed_ms: u64,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
impl UpdateClock {
    fn new() -> Self {
        Self {
            last_instant: std::time::Instant::now(),
            last_wall: std::time::SystemTime::now(),
            elapsed_ms: 0,
        }
    }
    fn step(elapsed_ms: u64, instant_delta_ms: u64, wall_delta_ms: u64) -> u64 {
        let delta = instant_delta_ms
            .max(wall_delta_ms)
            .min(UPDATE_CHECK_INTERVAL_MS);
        elapsed_ms.saturating_add(delta)
    }
    fn advance(&mut self) -> u64 {
        let now_instant = std::time::Instant::now();
        let now_wall = std::time::SystemTime::now();
        let instant_ms = now_instant
            .saturating_duration_since(self.last_instant)
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;
        let wall_ms = now_wall
            .duration_since(self.last_wall)
            .ok()
            .map_or(0, |d| d.as_millis().min(u128::from(u64::MAX)) as u64);
        self.last_instant = now_instant;
        self.last_wall = now_wall;
        self.elapsed_ms = Self::step(self.elapsed_ms, instant_ms, wall_ms);
        self.elapsed_ms
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
#[derive(Default)]
struct UpdateSchedule {
    last_check_ms: Option<u64>,
    last_activity_seq: u64,
    last_activity_ms: Option<u64>,
    retry_version: String,
    failure_count: u32,
    next_retry_ms: Option<u64>,
    watching_bg_download: Option<String>,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
impl UpdateSchedule {
    fn should_check(&self, elapsed_ms: u64, status: &str) -> bool {
        let due = self
            .last_check_ms
            .map_or(elapsed_ms >= UPDATE_INITIAL_CHECK_MS, |last| {
                elapsed_ms.saturating_sub(last) >= UPDATE_CHECK_INTERVAL_MS
            });
        due && !["downloading", "ready", "checking"].contains(&status)
    }
    async fn refresh(&mut self, shared: &Shared, elapsed_ms: u64) {
        let updates = shared.lock().await.updates_context();
        let state = updates.state();
        let status = state["status"].as_str().unwrap_or("");
        if self.should_check(elapsed_ms, status) {
            self.last_check_ms = Some(elapsed_ms);
            let _ = updates.check_background().await;
        } else if status == "ready"
            && self.failure_count >= UPDATE_MAX_AUTO_FAILURES
            && self
                .last_check_ms
                .is_none_or(|last| elapsed_ms.saturating_sub(last) >= UPDATE_CHECK_INTERVAL_MS)
        {
            self.last_check_ms = Some(elapsed_ms);
            let _ = updates.check_newer_if_ready().await;
        }
    }
    fn business_idle(&mut self, busy: bool, activity_seq: u64, elapsed_ms: u64) -> bool {
        if busy || activity_seq != self.last_activity_seq {
            self.last_activity_seq = activity_seq;
            self.last_activity_ms = Some(elapsed_ms);
            return false;
        }
        self.last_activity_ms
            .is_none_or(|last| elapsed_ms.saturating_sub(last) >= UPDATE_ACTIVITY_COOLDOWN_MS)
    }
    fn sync_retry_version(&mut self, version: &str) {
        if !version.is_empty() && self.retry_version != version {
            self.retry_version = version.to_owned();
            self.failure_count = 0;
            self.next_retry_ms = None;
        }
    }
    fn can_auto_attempt(&self, version: &str, elapsed_ms: u64) -> bool {
        if version.is_empty() || self.retry_version != version {
            return true;
        }
        if self.failure_count >= UPDATE_MAX_AUTO_FAILURES {
            return false;
        }
        self.next_retry_ms.is_none_or(|at| elapsed_ms >= at)
    }
    fn record_auto_failure(&mut self, version: &str, elapsed_ms: u64) {
        if version.is_empty() {
            return;
        }
        self.sync_retry_version(version);
        self.failure_count = self.failure_count.saturating_add(1);
        self.next_retry_ms = UPDATE_RETRY_BACKOFF_MS
            .get((self.failure_count - 1) as usize)
            .map(|delay| elapsed_ms.saturating_add(*delay));
    }
    fn record_transient_backoff(&mut self, version: &str, elapsed_ms: u64) {
        if version.is_empty() {
            return;
        }
        self.sync_retry_version(version);
        self.next_retry_ms = Some(elapsed_ms.saturating_add(UPDATE_RETRY_BACKOFF_MS[0]));
    }
    fn is_transient_network_error(error: &str) -> bool {
        let lower = error.to_ascii_lowercase();
        [
            "网络",
            "超时",
            "连接",
            "http",
            "请求失败",
            "无法访问",
            "dns",
            "下载失败",
            "下载中断",
            "发布清单 json 无效",
            "timeout",
            "timed out",
            "connection",
            "reset",
            "eof",
        ]
        .iter()
        .any(|needle| error.contains(needle) || lower.contains(needle))
    }
    async fn tick(
        &mut self,
        shared: &Shared,
        elapsed_ms: u64,
        is_user_idle: impl Fn() -> bool,
    ) -> Option<Value> {
        self.refresh(shared, elapsed_ms).await;
        let (updates, status, target_version, error_text, business_idle, eligible) = {
            let pilot = shared.lock().await;
            let business_idle =
                self.business_idle(pilot.request_busy(), pilot.activity_sequence(), elapsed_ms);
            let state = pilot.update_state();
            let status = state["status"].as_str().unwrap_or("").to_owned();
            let target_version = state["targetVersion"].as_str().unwrap_or("").to_owned();
            let error_text = state["error"].as_str().unwrap_or("").to_owned();
            let eligible = matches!(status.as_str(), "available" | "ready")
                && pilot.automatic_update_eligible();
            (
                pilot.updates_context(),
                status,
                target_version,
                error_text,
                business_idle,
                eligible,
            )
        };
        if let Some(version) = self.watching_bg_download.clone() {
            if status != "downloading" {
                self.watching_bg_download = None;
                if status == "error" {
                    if Self::is_transient_network_error(&error_text) {
                        self.record_transient_backoff(&version, elapsed_ms);
                    } else {
                        self.record_auto_failure(&version, elapsed_ms);
                    }
                }
            }
        }
        self.sync_retry_version(&target_version);
        if !eligible {
            return None;
        }
        // Decouple silent background prefetch from idle/Trace gates so ready
        // installers are prepared ahead of time without interrupting work.
        if status == "available" && self.can_auto_attempt(&target_version, elapsed_ms) {
            match shared
                .lock()
                .await
                .call("downloadAutomaticUpdate", &[])
                .await
            {
                Ok(next) if next["status"] == "downloading" => {
                    self.watching_bg_download = Some(target_version);
                }
                Ok(_) => {}
                Err(error) => {
                    eprintln!("自动更新后台下载失败：{error}");
                    self.record_auto_failure(&target_version, elapsed_ms);
                }
            }
            return None;
        }
        if status != "ready"
            || !is_user_idle()
            || !business_idle
            || !self.can_auto_attempt(&target_version, elapsed_ms)
        {
            return None;
        }
        #[cfg(target_os = "macos")]
        {
            let state = updates.state();
            if !crate::edition::config::AUTOMATIC_MACOS_UPDATES
                || state["installMode"] != "automatic"
            {
                return None;
            }
            match updates.installer().await {
                Ok(path) => {
                    let mut plan = updates.state();
                    plan["path"] = json!(path);
                    Some(plan)
                }
                Err(error) => {
                    eprintln!("Mac 自动更新延后：{error}");
                    if Self::is_transient_network_error(&error) {
                        self.record_transient_backoff(&target_version, elapsed_ms);
                    } else {
                        updates.reset_ready_to_available();
                        self.record_auto_failure(&target_version, elapsed_ms);
                    }
                    None
                }
            }
        }
        #[cfg(target_os = "windows")]
        {
            // Verify manifest and 24 MB SHA-256 without holding Pilot's mutex.
            let path = match updates.installer().await {
                Ok(path) => path,
                Err(error) => {
                    eprintln!("Windows 自动更新延后：{error}");
                    if Self::is_transient_network_error(&error) {
                        self.record_transient_backoff(&target_version, elapsed_ms);
                    } else {
                        updates.reset_ready_to_available();
                        self.record_auto_failure(&target_version, elapsed_ms);
                    }
                    return None;
                }
            };
            let mut pilot = shared.lock().await;
            let still_idle =
                self.business_idle(pilot.request_busy(), pilot.activity_sequence(), elapsed_ms);
            if !is_user_idle() || !still_idle || !pilot.automatic_update_eligible() {
                return None;
            }
            match pilot.stop_for_install(&path).await {
                Ok(plan) => Some(plan),
                Err(error) => {
                    eprintln!("Windows 自动更新停服失败：{error}");
                    self.record_auto_failure(&target_version, elapsed_ms);
                    None
                }
            }
        }
    }
}

#[cfg(all(test, any(target_os = "windows", target_os = "macos")))]
mod update_schedule_tests {
    use super::{
        UpdateClock, UpdateSchedule, UPDATE_ACTIVITY_COOLDOWN_MS, UPDATE_CHECK_INTERVAL_MS,
        UPDATE_RETRY_BACKOFF_MS,
    };
    #[test]
    fn periodic_checks_preserve_pending_work_and_recover_terminal_states() {
        let mut schedule = UpdateSchedule::default();
        assert!(!schedule.should_check(5999, "idle"));
        assert!(schedule.should_check(6000, "idle"));
        schedule.last_check_ms = Some(6000);
        for status in ["up-to-date", "error", "available"] {
            assert!(!schedule.should_check(1_805_999, status));
            assert!(schedule.should_check(1_806_000, status));
        }
        for status in ["downloading", "ready", "checking"] {
            assert!(!schedule.should_check(1_806_000, status));
        }
        assert!(!schedule.should_check(5999, "error"));
    }
    #[test]
    fn business_cooldown_waits_five_minutes_after_activity_finishes() {
        let mut schedule = UpdateSchedule::default();
        assert!(schedule.business_idle(false, 0, 6_000));
        assert!(!schedule.business_idle(true, 1, 10_000));
        assert!(!schedule.business_idle(false, 2, 12_000));
        assert!(!schedule.business_idle(false, 2, 12_000 + UPDATE_ACTIVITY_COOLDOWN_MS - 1));
        assert!(schedule.business_idle(false, 2, 12_000 + UPDATE_ACTIVITY_COOLDOWN_MS));
    }
    #[test]
    fn retry_backoff_caps_failures_per_version_and_resets_for_newer_release() {
        let mut schedule = UpdateSchedule::default();
        assert!(schedule.can_auto_attempt("1.3.7", 10_000));
        schedule.record_auto_failure("1.3.7", 10_000);
        assert!(!schedule.can_auto_attempt("1.3.7", 10_000 + UPDATE_RETRY_BACKOFF_MS[0] - 1));
        assert!(schedule.can_auto_attempt("1.3.7", 10_000 + UPDATE_RETRY_BACKOFF_MS[0]));
        schedule.record_auto_failure("1.3.7", 10_000 + UPDATE_RETRY_BACKOFF_MS[0]);
        let second_retry = 10_000 + UPDATE_RETRY_BACKOFF_MS[0] + UPDATE_RETRY_BACKOFF_MS[1];
        assert!(!schedule.can_auto_attempt("1.3.7", second_retry - 1));
        assert!(schedule.can_auto_attempt("1.3.7", second_retry));
        schedule.record_auto_failure("1.3.7", second_retry);
        assert!(!schedule.can_auto_attempt("1.3.7", second_retry + 86_400_000));
        assert!(schedule.can_auto_attempt("1.3.8", second_retry));
    }
    #[test]
    fn update_clock_catches_up_after_sleep_and_caps_wall_jumps() {
        assert_eq!(UpdateClock::step(6_000, 1_000, 1_000), 7_000);
        assert_eq!(UpdateClock::step(6_000, 1_000, 0), 7_000);
        assert_eq!(
            UpdateClock::step(6_000, 1_000, 28_800_000),
            6_000 + UPDATE_CHECK_INTERVAL_MS
        );
    }
}

#[cfg(target_os = "windows")]
fn isolated_update_clock(root: &std::path::Path) -> Option<PathBuf> {
    if !std::env::args().any(|a| a == "--rpc") {
        return None;
    }
    let requested = std::fs::canonicalize(argument("--test-nightly-clock")?).ok()?;
    let expected = std::fs::canonicalize(root.join("update-test-clock.json")).ok()?;
    if requested != expected
        || std::fs::read_to_string(root.join(".xwx-rust-pilot"))
            .ok()?
            .as_str()
            != "isolated-rust-pilot-v1\n"
    {
        return None;
    }
    Some(requested)
}

#[cfg(target_os = "windows")]
async fn run_isolated_update_clock(shared: Shared, clock: PathBuf, root: PathBuf) {
    use std::io::Write;
    let mut schedule = UpdateSchedule::default();
    let mut prior = Value::Null;
    let mut previous_ms = 0;
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let valid = (|| -> Option<Value> {
            let info = std::fs::symlink_metadata(&clock).ok()?;
            if !info.is_file() || info.file_type().is_symlink() || info.len() > 1024 {
                return None;
            }
            serde_json::from_slice(&std::fs::read(&clock).ok()?).ok()
        })();
        let Some(value) = valid else {
            continue;
        };
        let (Some(elapsed), Some(idle)) = (value["elapsedMs"].as_u64(), value["idleMs"].as_u64())
        else {
            continue;
        };
        if elapsed < previous_ms
            || value
                .get("hour")
                .and_then(Value::as_u64)
                .is_some_and(|hour| hour >= 24)
        {
            continue;
        }
        previous_ms = elapsed;
        let plan = schedule
            .tick(&shared, elapsed, || portable_update::idle_ready(idle))
            .await;
        let state = shared.lock().await.update_state();
        if state != prior || plan.is_some() {
            let event = json!({"clock":value,"state":state,"handoff":plan});
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(root.join("nightly-test-events.jsonl"))
            {
                let _ = writeln!(file, "{event}");
            }
            prior = state;
        }
        // The production host exits at handoff. The isolated RPC process stays
        // available for assertions and never runs an installer or replaces an EXE.
        if plan.is_some() {
            return;
        }
    }
}

// Menu IDs carry a direction: a stale Stop click must never start Trace.
fn request_trace_from_tray(app: &tauri::AppHandle, enabled: bool) {
    show_main(app);
    let _ = app.emit("pilot-trace-action", enabled);
}

fn sync_trace_tray(app: &tauri::AppHandle, state: &Value, pending: bool) {
    #[cfg(target_os = "windows")]
    windows_tray::sync(app, state, pending);
    #[cfg(not(target_os = "windows"))]
    {
        use tauri::menu::{Menu, MenuItem};
        static LAST_STATE: std::sync::Mutex<Option<(bool, bool)>> = std::sync::Mutex::new(None);
        let Some(tray) = app.tray_by_id("xwx-deck") else {
            return;
        };
        let enabled = state["tracingEnabled"].as_bool().unwrap_or(false);
        let busy = pending || state["traceTransition"].as_str().is_some();
        let Ok(mut last) = LAST_STATE.lock() else {
            return;
        };
        if *last == Some((enabled, busy)) {
            return;
        }
        let result = (|| -> tauri::Result<()> {
            let show = MenuItem::with_id(app, "show", "打开 XwX Deck", true, None::<&str>)?;
            let trace = MenuItem::with_id(
                app,
                if enabled { "trace-stop" } else { "trace-start" },
                if enabled {
                    "关闭 Trace"
                } else {
                    "开启 Trace"
                },
                true,
                None::<&str>,
            )?;
            let licenses = MenuItem::with_id(app, "licenses", "开源许可证", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "退出 XwX Deck", true, None::<&str>)?;
            tray.set_menu(Some(Menu::with_items(
                app,
                &[&show, &trace, &licenses, &quit],
            )?))?;
            Ok(())
        })();
        if result.is_ok() {
            *last = Some((enabled, busy));
        }
    }
}

#[tauri::command]
async fn pilot_tray(
    app: tauri::AppHandle,
    caller: tauri::WebviewWindow,
    pilot: tauri::State<'_, Shared>,
    action: String,
    enabled: Option<bool>,
    report: Option<Value>,
) -> Result<Value, String> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, caller, pilot, action, enabled, report);
        Err("此平台不使用 Windows 托盘菜单".into())
    }
    #[cfg(target_os = "windows")]
    {
        if caller.label() != windows_tray::LABEL {
            return Err("托盘操作只允许在托盘菜单发起".into());
        }
        let _rpc = core::admit_rpc("trayAction")?;
        if action == "smoke-report"
            && argument("--pilot-root").is_some()
            && std::env::args().any(|arg| arg == "--smoke")
        {
            let bytes = serde_json::to_vec(&report.ok_or("缺少托盘验证报告")?)
                .map_err(|e| e.to_string())?;
            if bytes.len() > 16 * 1024 {
                return Err("托盘验证报告过大".into());
            }
            std::fs::write(pilot.lock().await.root.join("tray-smoke.json"), bytes)
                .map_err(|e| e.to_string())?;
            return Ok(Value::Null);
        }
        if action == "exit" {
            windows_tray::hide(&app);
            app.exit(0);
            return Ok(Value::Null);
        }
        match action.as_str() {
            // The popup must not wait for a long operation holding Pilot.
            "state" => Ok(windows_tray::current(&app).await),
            "ready" => {
                windows_tray::ready(&app)?;
                Ok(Value::Null)
            }
            "hide" => {
                windows_tray::hide(&app);
                Ok(Value::Null)
            }
            "trace" => {
                let requested = enabled.ok_or("缺少 Trace 目标状态")?;
                windows_tray::hide(&app);
                let state = pilot.lock().await.state();
                if state["tracingEnabled"].as_bool().unwrap_or(false) != requested {
                    sync_trace_tray(&app, &state, true);
                    request_trace_from_tray(&app, requested);
                }
                Ok(Value::Null)
            }
            _ => Err("无效托盘操作".into()),
        }
    }
}

#[tauri::command]
async fn pilot_rpc(
    app: tauri::AppHandle,
    caller: tauri::WebviewWindow,
    pilot: tauri::State<'_, Shared>,
    method: String,
    args: Vec<Value>,
) -> Result<Value, String> {
    if caller.label() == "device-float" {
        if method != "deviceConsole" {
            return Err("悬浮窗仅允许真机调试操作".into());
        }
        let _rpc = core::admit_rpc(&method)?;
        let root = pilot.lock().await.data_root();
        return _rpc.run(edition::device_float_rpc(&app, root, &args)).await;
    }
    if caller.label() != "main" {
        return Err("操作只允许在主窗口发起".into());
    }
    let _rpc = core::admit_rpc(&method)?;
    let shared = pilot.inner().clone();
    let method_name = method.clone();
    let result = _rpc.run(pilot_rpc_inner(app, pilot, method, args)).await;
    if let Err(ref error) = result {
        if !matches!(
            method_name.as_str(),
            "recordFrontendDiagnostic" | "submitDiagnosticReport" | "beginSubscriptionSignIn"
        ) {
            shared.lock().await.record_rpc_error(&method_name, error);
        }
    }
    result
}

async fn pilot_rpc_inner(
    app: tauri::AppHandle,
    pilot: tauri::State<'_, Shared>,
    method: String,
    args: Vec<Value>,
) -> Result<Value, String> {
    let window = app.get_webview_window("main").ok_or("主窗口不存在")?;
    if let Some(result) = edition::rpc(&app, pilot.inner(), &method, &args).await {
        return result;
    }
    match method.as_str() {
        #[cfg(feature = "update-validation")]
        "updateValidationNightClock" => {
            update_validation::set_night_clock(
                &pilot.lock().await.root,
                args.first().ok_or("missing test clock")?,
            )?;
            Ok(Value::Null)
        }
        #[cfg(feature = "update-validation")]
        "updateValidationNightProbe" => {
            let p = pilot.lock().await;
            Ok(
                json!({"pollCount":update_validation::poll_count(&p.root),"active":p.active(),"requestBusy":p.request_busy(),"eligible":p.automatic_update_eligible(),"update":p.update_state(),"scenario":update_validation::scenario(&p.root)?}),
            )
        }
        #[cfg(feature = "update-validation")]
        "updateValidationHistory" => pilot
            .lock()
            .await
            .update_validation_history(args.first().and_then(Value::as_bool).unwrap_or(false)),
        #[cfg(feature = "update-validation")]
        "updateValidationCheckpoint" => {
            update_validation::checkpoint(
                &pilot.lock().await.root,
                args.first().unwrap_or(&Value::Null),
            )?;
            Ok(Value::Null)
        }
        #[cfg(feature = "update-validation")]
        "updateValidationControl" => {
            update_validation::control(
                &pilot.lock().await.root,
                args.first()
                    .and_then(Value::as_str)
                    .ok_or("missing validation mode")?,
            )?;
            Ok(Value::Null)
        }
        "confirmUpdateStartup" => {
            #[cfg(target_os = "windows")]
            portable_update::acknowledge_startup()?;
            #[cfg(feature = "update-validation")]
            if update_validation::withhold_health(&pilot.lock().await.root) {
                return Err("Injected isolated health timeout".into());
            }
            #[cfg(target_os = "macos")]
            tokio::task::spawn_blocking(macos_update::notify_ready)
                .await
                .map_err(|e| e.to_string())??;
            // The update helper may still be confirming this start. Wait past
            // its timeout, then remove old installers, helpers and backups.
            #[cfg(target_os = "windows")]
            if let Ok(executable) = std::env::current_exe() {
                let updates = pilot.lock().await.updates_context();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                    let _ =
                        tokio::task::spawn_blocking(move || updates.remove_leftovers(&executable))
                            .await;
                });
            }
            // Best-effort device check-in to record successful version startup for targeted updates.
            {
                let (root, device_id, portable) = {
                    let state = pilot.lock().await;
                    let portable = state.updates_context().state()["portable"] == true;
                    (state.root.clone(), state.device_id(), portable)
                };
                let platform = if cfg!(target_os = "macos") {
                    "darwin"
                } else if cfg!(target_os = "windows") {
                    "windows"
                } else {
                    "linux"
                };
                let arch = if cfg!(target_arch = "aarch64") {
                    "arm64"
                } else {
                    "x64"
                };
                tauri::async_runtime::spawn(async move {
                    edition::ops_checkin_startup(
                        &root,
                        &device_id,
                        env!("CARGO_PKG_VERSION"),
                        platform,
                        arch,
                        portable,
                    )
                    .await;
                });
            }
            Ok(Value::Null)
        }
        "inspectStorageMigration" => pilot.lock().await.inspect_storage_migration(),
        "migrateStorage" => {
            let repair = args.first().and_then(Value::as_bool).unwrap_or(false);
            let (resume, stop_warning) = {
                let mut state = pilot.lock().await;
                let active = state.active();
                let warning = if active {
                    state.stop().await.err()
                } else {
                    None
                };
                (active, warning)
            };
            let shared = pilot.inner().clone();
            let handle = app.clone();
            let result = tauri::async_runtime::spawn_blocking(move || {
                let mut last = std::time::Instant::now();
                shared.blocking_lock().migrate_storage(repair, |progress| {
                    if progress["phase"] == "complete" || last.elapsed().as_millis() >= 100 {
                        last = std::time::Instant::now();
                        let _ = handle.emit("xwxdeck-storage-migration-progress", progress);
                    }
                })
            })
            .await
            .map_err(|e| e.to_string())?;
            let resumed = if resume {
                pilot.lock().await.call("resumeTracing", &[]).await
            } else {
                Ok(pilot.lock().await.state())
            };
            let migrated = result?;
            let mut state = match resumed {
                Ok(mut state) => {
                    if let Some(error) = stop_warning {
                        state["warning"] =
                            json!(format!("数据已迁移，迁移前暂停 Trace 存在提示：{error}"));
                    }
                    state
                }
                Err(error) => {
                    let mut state = pilot.lock().await.state();
                    state["warning"] = json!(format!("数据已迁移，Trace 未能恢复运行：{error}"));
                    state
                }
            };
            state["storageMigrationResult"] = migrated["storageMigrationResult"].clone();
            Ok(state)
        }
        "previewConfigurationImport" => {
            let scan = pilot
                .lock()
                .await
                .preview_import(args.first().unwrap_or(&Value::Null));
            scan.await
        }
        "detectClientInstallations" => {
            let job = pilot.lock().await.client_installations_job();
            tauri::async_runtime::spawn_blocking(job)
                .await
                .map_err(|e| e.to_string())?
        }
        #[cfg(target_os = "macos")]
        "migrateWebCryptoKey" => {
            let root = pilot.lock().await.root.clone();
            let isolated = argument("--pilot-root").is_some();
            app.state::<webcrypto_store::Store>()
                .migrate(&app, &root, isolated)?;
            let mut state = pilot.lock().await.state();
            state["webCryptoStorage"] = app.state::<webcrypto_store::Store>().status();
            Ok(state)
        }
        "validateProvider" => {
            let job = pilot
                .lock()
                .await
                .validation_job(args.first().unwrap_or(&Value::Null))?;
            Pilot::execute_validation(job).await
        }

        "refreshMetadata" => {
            let metadata = pilot.lock().await.metadata_context();
            metadata
                .refresh(
                    pilot.inner().clone(),
                    args.first().cloned().unwrap_or(
                        json!({"topics":["models","capabilities","pricing"],"reason":"manual"}),
                    ),
                )
                .await
        }

        "fetchProviderModels" | "fetchModels" => {
            let job = pilot.lock().await.catalog_job(&method, &args)?;
            if let Some(job) = job {
                let entries = job.execute().await?;
                pilot.lock().await.finish_catalog(&job, entries)
            } else {
                pilot.lock().await.call(&method, &args).await
            }
        }

        "smokeResizeWindow" if std::env::args().any(|arg| arg == "--smoke") => {
            let input = args.first().ok_or("缺少测试窗口尺寸")?;
            let width = input["width"].as_f64().ok_or("缺少宽度")?;
            let height = input["height"].as_f64().ok_or("缺少高度")?;
            let main = app.get_webview_window("main").ok_or("窗口不存在")?;
            let scale = main.scale_factor().map_err(|e| e.to_string())?;
            let before = main
                .inner_size()
                .map_err(|e| e.to_string())?
                .to_logical::<f64>(scale);
            let webview: &tauri::Webview = main.as_ref();
            let content = webview
                .bounds()
                .map_err(|e| e.to_string())?
                .size
                .to_logical::<f64>(scale);
            // WebKit bounds can include native chrome which its DOM viewport
            // excludes. Calibrate against the smoke caller's actual CSS size.
            let content = if let Some(viewport) = input.get("viewport") {
                let width = viewport["width"].as_f64().ok_or("缺少网页宽度")?;
                let height = viewport["height"].as_f64().ok_or("缺少网页高度")?;
                if width <= 0.0 || height <= 0.0 || width > before.width || height > before.height {
                    return Err("测试网页尺寸超出原生窗口".into());
                }
                tauri::LogicalSize::new(width, height)
            } else {
                content
            };
            let inset = [
                (before.width - content.width).max(0.0),
                (before.height - content.height).max(0.0),
            ];
            main.set_size(tauri::LogicalSize::new(width, height))
                .map_err(|_| "无法调整测试窗口")?;
            Ok(json!({"width":width-inset[0],"height":height-inset[1],"nativeInset":inset}))
        }

        "smokeManagerWindow" if std::env::args().any(|arg| arg == "--smoke") => {
            let main = app.get_webview_window("main").ok_or("主窗口不存在")?;
            match args.first().and_then(Value::as_str) {
                Some("show") => show_main(&app),
                Some("close") => main.close().map_err(|e| e.to_string())?,
                _ => {}
            }
            Ok(json!({"visible":main.is_visible().unwrap_or(false)}))
        }
        "getOfficialChatgptResetCredits" => {
            let accounts = pilot.lock().await.subscription_context();
            accounts
                .official_credits(args.first().and_then(|v| v.as_str()).unwrap_or(""))
                .await
        }
        "consumeOfficialChatgptResetCredit" => {
            let accounts = pilot.lock().await.subscription_context();
            accounts
                .consume_official_credit(args.first().unwrap_or(&Value::Null))
                .await
        }
        "getOfficialChatgptAccount" => {
            let job = pilot.lock().await.official_chatgpt_job();
            if args.first().is_some_and(|input| input["refresh"] == false) {
                job.cached()
            } else {
                job.execute().await
            }
        }
        "checkOfficialQuotaReminder" => {
            let input = args.first().cloned().unwrap_or(Value::Null);
            let refresh = input["refresh"].as_bool().unwrap_or(true);
            let record_reminded = input["recordReminded"].as_bool().unwrap_or(false);
            let force_include = input["forceIncludeReminded"].as_bool().unwrap_or(false);
            let target = { pilot.lock().await.official_quota_reminder_target() };
            let Some((job, _)) = target else {
                return Ok(
                    json!({"eligible":false,"exhausted":false,"shouldRemind":false,"alreadyReminded":false,"reminder":Value::Null}),
                );
            };
            let account = if refresh {
                job.execute().await?
            } else {
                job.cached()?
            };
            let evaluated = pilot.lock().await.evaluate_official_quota_reminder(
                &account,
                record_reminded,
                force_include,
            );
            Ok(evaluated)
        }
        "getSubscriptionAccounts" => {
            let accounts = pilot.lock().await.subscription_context();
            Ok(accounts.snapshot().await)
        }
        "refreshSubscriptionUsage" => {
            let accounts = pilot.lock().await.subscription_context();
            accounts
                .refresh_usage(
                    args.first()
                        .and_then(|v| v["platform"].as_str())
                        .unwrap_or(""),
                )
                .await?;
            Ok(accounts.snapshot().await)
        }
        "signOutSubscriptionAccount" => {
            if core::is_imported_subscription(args.first().and_then(Value::as_str).unwrap_or("")) {
                return pilot.lock().await.call(&method, &args).await;
            }
            let accounts = pilot.lock().await.subscription_context();
            accounts
                .sign_out_input(args.first().unwrap_or(&Value::Null))
                .await
        }
        "cancelSubscriptionSignIn" => {
            let accounts = pilot.lock().await.subscription_context();
            Ok(accounts.cancel().await)
        }
        "beginSubscriptionSignIn" => {
            let accounts = pilot.lock().await.subscription_context();
            let input = args.first().cloned().unwrap_or(Value::Null);
            let result = accounts.begin_input(&input).await?;
            let url = accounts.authorization_url().await?;
            if let Err(open_error) = app.opener().open_url(url, None::<String>) {
                accounts
                    .mark_browser_open_failed(&open_error.to_string())
                    .await;
                return Ok(accounts.snapshot().await);
            }
            Ok(result)
        }
        "reopenSubscriptionSignInBrowser" => {
            let accounts = pilot.lock().await.subscription_context();
            let url = accounts.authorization_url().await?;
            if let Err(open_error) = app.opener().open_url(url, None::<String>) {
                accounts
                    .mark_browser_open_failed(&open_error.to_string())
                    .await;
                return Err("无法打开系统浏览器，可复制授权链接后在浏览器中粘贴打开".into());
            }
            accounts.clear_browser_open_failed().await;
            Ok(accounts.snapshot().await)
        }
        "copySubscriptionSignInUrl" => {
            let accounts = pilot.lock().await.subscription_context();
            let url = accounts.authorization_url().await?;
            copy_text_to_clipboard(&url)?;
            Ok(json!({ "copied": true }))
        }
        "chooseOfficialCodexLocation" => {
            let mode = args
                .first()
                .and_then(|v| v["mode"].as_str())
                .unwrap_or("file");
            let picked = if mode == "folder" {
                app.dialog()
                    .file()
                    .set_title("选择 ChatGPT / Codex 安装目录")
                    .blocking_pick_folder()
                    .map(|p| p.into_path().map_err(|e| e.to_string()))
                    .transpose()?
            } else {
                let title = if cfg!(windows) {
                    "选择 Codex 可执行程序（codex.exe）"
                } else if cfg!(target_os = "macos") {
                    "选择 Codex 程序（codex 或 Codex.app）"
                } else {
                    "选择 Codex 可执行程序（codex）"
                };
                let dialog = app.dialog().file().set_title(title);
                #[cfg(windows)]
                let dialog = dialog.add_filter("可执行程序", &["exe"]);
                dialog
                    .blocking_pick_file()
                    .map(|p| p.into_path().map_err(|e| e.to_string()))
                    .transpose()?
            };
            let Some(path) = picked else {
                return Ok(Value::Null);
            };
            let mut state = pilot.lock().await;
            let mut result = state.set_official_codex_location(Some(&path.to_string_lossy()))?;
            let accounts = state.subscription_context();
            drop(state);
            result["snapshot"] = accounts.snapshot().await;
            Ok(result)
        }
        "saveDiagnosticBundle" => {
            let input = args.first().cloned().unwrap_or(Value::Null);
            let note = input["note"].as_str().unwrap_or("").trim().to_owned();
            let reporter = input["reporter"].as_str().unwrap_or("").trim().to_owned();
            let context = input.get("context").cloned().unwrap_or(Value::Null);
            let mut bundle = pilot.lock().await.diagnostic_bundle(context);
            edition::enrich_diagnostic_bundle_for_app(&app, pilot.inner(), &mut bundle, true).await;
            let payload = json!({
                "schemaVersion": 1,
                "reporter": reporter,
                "note": note,
                "bundle": bundle,
            });
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
            let default_name = format!("xwxdeck-diagnostics-{stamp}.json");
            let target = app
                .dialog()
                .file()
                .set_title("导出诊断文件")
                .set_file_name(&default_name)
                .add_filter("JSON", &["json"])
                .blocking_save_file()
                .map(|p| p.into_path().map_err(|e| e.to_string()))
                .transpose()?;
            let Some(path) = target else {
                return Ok(json!({ "saved": false }));
            };
            let serialized = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;
            std::fs::write(&path, serialized).map_err(|e| format!("无法保存诊断文件：{e}"))?;
            Ok(json!({ "saved": true, "path": path.to_string_lossy() }))
        }
        "smokeTrayAction" => {
            if !std::env::args().any(|arg| arg == "--smoke") {
                return Err("仅允许隔离验证".into());
            }
            let enabled = args.first().and_then(Value::as_bool).ok_or("无效开关")?;
            request_trace_from_tray(&app, enabled);
            Ok(Value::Null)
        }
        #[cfg(target_os = "windows")]
        "smokeTrayWindow"
            if argument("--pilot-root").is_some()
                && std::env::args().any(|arg| arg == "--smoke") =>
        {
            let action = args.first().and_then(Value::as_str).unwrap_or("");
            if action == "open" {
                let monitor = window
                    .current_monitor()
                    .map_err(|e| e.to_string())?
                    .ok_or("显示器不可用")?;
                let area = monitor.work_area();
                let point = tauri::PhysicalPosition::new(
                    f64::from(area.position.x)
                        + f64::from(area.size.width) / 2.0
                        + 106.0 * monitor.scale_factor(),
                    f64::from(area.position.y)
                        + f64::from(area.size.height) / 2.0
                        + 50.0 * monitor.scale_factor(),
                );
                let state = windows_tray::snapshot(&pilot.lock().await.state(), false);
                windows_tray::show(&app, point, &state)?;
            }
            let Some(tray) = app.get_webview_window(windows_tray::LABEL) else {
                return Ok(Value::Null);
            };
            match action {
                "inspect" => {
                    let path = pilot.lock().await.root.join("tray-smoke.json");
                    let _ = std::fs::remove_file(path);
                    tray.eval(crate::embedded_assets::smoke_script("tray-popup-smoke.js")).map_err(|e|e.to_string())?;
                },
                "click-trace" => tray.eval("document.querySelectorAll('[role=menuitem]')[0].click()").map_err(|e|e.to_string())?,
                "click-exit" => tray.eval("document.querySelectorAll('[role=menuitem]')[1].click()").map_err(|e|e.to_string())?,
                "down" => tray.eval("document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowDown',bubbles:true}))").map_err(|e|e.to_string())?,
                "escape" => tray.eval("document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}))").map_err(|e|e.to_string())?,
                "stale-stop" => tray.eval("window.__TAURI__.core.invoke('pilot_tray',{action:'trace',enabled:false})").map_err(|e|e.to_string())?,
                "deny" => {
                    let path = pilot.lock().await.root.join("tray-smoke.json");let _=std::fs::remove_file(path);
                    tray.eval("window.__TAURI__.core.invoke('pilot_rpc',{method:'getProviders',args:[]}).then(()=>false,()=>true).then(denied=>window.__TAURI__.core.invoke('pilot_tray',{action:'smoke-report',report:{denied}}))").map_err(|e|e.to_string())?;
                },
                "blur" => show_main(&app),
                "hide" => windows_tray::hide(&app),
                _=>{}
            }
            let scale = tray.scale_factor().map_err(|e| e.to_string())?;
            let size = tray
                .inner_size()
                .map_err(|e| e.to_string())?
                .to_logical::<f64>(scale);
            Ok(
                json!({"visible":tray.is_visible().unwrap_or(false),"focused":tray.is_focused().unwrap_or(false),"nativeFocus":windows_menus::focus_debug(&tray),"width":size.width,"height":size.height,"scale":scale}),
            )
        }
        #[cfg(target_os = "windows")]
        "smokeTrayReport"
            if argument("--pilot-root").is_some()
                && std::env::args().any(|arg| arg == "--smoke") =>
        {
            let path = pilot.lock().await.root.join("tray-smoke.json");
            if !path.exists() {
                return Ok(Value::Null);
            }
            serde_json::from_slice(&std::fs::read(path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())
        }
        "setStartupEnabled" => {
            let mut p = pilot.lock().await;
            let mut state = p.call(&method, &args).await?;
            let desired = args.first().and_then(Value::as_bool).ok_or("无效开关")?;
            let result = if desired {
                app.autolaunch().enable()
            } else {
                app.autolaunch().disable()
            };
            state["startup"]["enabled"] = json!(app.autolaunch().is_enabled().unwrap_or(false));
            if let Err(e) = result {
                state["startup"]["warning"] = json!(format!("登录项设置失败，选择已保存：{e}"));
            }
            let _ = app.emit("pilot-state", &state);
            Ok(state)
        }
        "getState" | "refresh" => {
            let mut state = pilot.lock().await.call(&method, &args).await?;
            #[cfg(target_os = "macos")]
            {
                state["webCryptoStorage"] = app.state::<webcrypto_store::Store>().status();
            }
            sync_trace_tray(&app, &state, false);
            if !std::env::args().any(|a| a == "--pilot-root") {
                match app.autolaunch().is_enabled() {
                    Ok(enabled) => {
                        state["startup"]["enabled"] = json!(enabled);
                        state["startup"]["executableWillLaunchAtLogin"] = json!(enabled);
                    }
                    Err(e) => {
                        state["startup"]["enabled"] = json!(false);
                        state["startup"]["warning"] = json!(e.to_string());
                    }
                }
            }
            edition::manager_ready(&app);
            Ok(state)
        }
        "getWindowState" => Ok(
            json!({"nativeFrame":cfg!(target_os="macos"),"maximized":window.is_maximized().unwrap_or(false),"fullscreen":window.is_fullscreen().unwrap_or(false)}),
        ),
        "checkForUpdates" | "downloadUpdate" | "cancelUpdate" => {
            let updates = pilot.lock().await.updates_context();
            let result = match method.as_str() {
                "checkForUpdates" => updates.check().await?,
                "downloadUpdate" => updates.download()?,
                _ => updates.cancel()?,
            };
            let _ = app.emit("pilot-update", &result);
            if method == "downloadUpdate" && result["status"] == "downloading" {
                let app = app.clone();
                let mut rx = updates.subscribe();
                tauri::async_runtime::spawn(async move {
                    while rx.changed().await.is_ok() {
                        let state = rx.borrow().clone();
                        let _ = app.emit("pilot-update", &state);
                        if state["status"] != "downloading" {
                            break;
                        }
                    }
                });
            }
            Ok(result)
        }
        "restartAndInstall" => {
            let updates = pilot.lock().await.updates_context();
            let path = updates.installer().await?;
            #[cfg(target_os = "macos")]
            {
                let mut plan = updates.state();
                plan["path"] = json!(path);
                if plan["installMode"] == "automatic" {
                    let _ = install_macos_update(&app, pilot.inner().clone(), plan, false).await?;
                } else {
                    let result = pilot.lock().await.stop_for_install(&path).await?;
                    let path = result["path"].as_str().ok_or("无效安装包")?;
                    core::finish_manual_update(
                        || {
                            app.opener()
                                .open_path(path, None::<&str>)
                                .map_err(|e| e.to_string())
                        },
                        || app.exit(0),
                    )?;
                }
                Ok(Value::Null)
            }
            #[cfg(target_os = "windows")]
            {
                let result = pilot.lock().await.stop_for_install(&path).await?;
                let path = result["path"].as_str().ok_or("无效安装包")?;
                if let Err(error) = spawn_windows_update(std::path::Path::new(path), &result, false)
                {
                    if let Ok(resumed) = pilot.lock().await.call("resumeTracing", &[]).await {
                        let _ = app.emit("pilot-state", resumed);
                    }
                    return Err(error);
                }
                app.exit(0);
                Ok(Value::Null)
            }
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            {
                let _ = path;
                Err("当前平台不支持安装替换".into())
            }
        }
        "repairApplication" => {
            webview_cache::clear(&window).await?;
            let metadata = pilot.lock().await.metadata_context();
            let mut result = metadata.repair(pilot.inner().clone()).await?;
            result["chromiumCacheCleared"] = json!(true);
            let _ = app.emit("pilot-state", pilot.lock().await.state());
            Ok(result)
        }
        "resetApplication" => {
            let reset_clients = args
                .first()
                .and_then(|value| value["resetClientConfigs"].as_bool())
                .ok_or("无效重置选项")?;
            // Acquire metadata before Pilot: refresh uses the same order. This
            // drains a current writer without deadlocking its final state save.
            let metadata = pilot.lock().await.metadata_context();
            let _paused = metadata.pause().await;
            let root = pilot.lock().await.data_root();
            let mut job = pilot.lock().await.prepare_reset(reset_clients).await?;
            job.clear_browser_stores = true;
            if argument("--pilot-root").is_none() {
                app.autolaunch()
                    .disable()
                    .map_err(|_| "无法取消开机启动，重置尚未执行")?;
            }
            edition::clear_stores(&app, &root).await?;
            webview_cache::clear_all(&window).await?;
            let result = pilot.lock().await.launch_reset(job).await?;
            metadata.shutdown();
            app.exit(0);
            Ok(result)
        }
        "smokeWindowThemes" if std::env::args().any(|arg| arg == "--smoke") => {
            let mut themes = serde_json::Map::new();
            for (label, window) in app.webview_windows() {
                let theme = window.theme().map_err(|e| e.to_string())?;
                themes.insert(
                    label,
                    json!(if theme == tauri::Theme::Dark {
                        "night"
                    } else {
                        "day"
                    }),
                );
            }
            Ok(Value::Object(themes))
        }
        "smokeResources"
            if argument("--pilot-root").is_some()
                && std::env::args().any(|arg| arg == "--smoke") =>
        {
            let mut counts = pilot.lock().await.trace_resource_counts()?;
            counts["windows"] = json!(app.webview_windows().keys().collect::<Vec<_>>());
            Ok(counts)
        }
        "smokeViewerReport" if std::env::args().any(|arg| arg == "--smoke") => {
            let path = pilot
                .lock()
                .await
                .trace_root()
                .join("native-viewer-smoke.json");
            if !path.exists() {
                return Ok(Value::Null);
            }
            let data = std::fs::read(path).map_err(|e| e.to_string())?;
            serde_json::from_slice(&data).map_err(|e| e.to_string())
        }
        "smokeCloseViewer" if std::env::args().any(|arg| arg == "--smoke") => {
            if let Some(viewer) = app.get_webview_window("dashboard") {
                viewer.destroy().map_err(|e| e.to_string())?;
            }
            window.show().map_err(|e| e.to_string())?;
            window.set_focus().map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "smokeDashboardWindow" if std::env::args().any(|arg| arg == "--smoke") => {
            let Some(viewer) = app.get_webview_window("dashboard") else {
                return Ok(Value::Null);
            };
            match args.first().and_then(Value::as_str) {
                Some("fullscreen") => viewer.set_fullscreen(true).map_err(|e| e.to_string())?,
                Some("close") => {
                    viewer.close().map_err(|e| e.to_string())?;
                    return Ok(Value::Null);
                }
                Some("minimize") => viewer.minimize().map_err(|e| e.to_string())?,
                _ => {}
            }
            let scale = viewer.scale_factor().map_err(|e| e.to_string())?;
            let size = viewer
                .inner_size()
                .map_err(|e| e.to_string())?
                .to_logical::<f64>(scale);
            Ok(
                json!({"width":size.width,"height":size.height,"scale":scale,
                "visible":viewer.is_visible().unwrap_or(false),
                "minimized":viewer.is_minimized().unwrap_or(false),
                "fullscreen":viewer.is_fullscreen().unwrap_or(false)}),
            )
        }
        "smokeCloseWindow" if std::env::args().any(|arg| arg == "--smoke") => {
            window.close().map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "smokeNotice" if std::env::args().any(|arg| arg == "--smoke") => {
            let notice = args.first().ok_or("缺少测试通知")?;
            app.emit("pilot-notice", notice)
                .map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "smokeSetupContext"
            if argument("--pilot-root").is_some()
                && std::env::args().any(|arg| arg == "--smoke") =>
        {
            Ok(json!({"update":std::env::args().any(|arg|arg=="--smoke-setup-update")}))
        }
        "smokeClientRequest"
            if argument("--pilot-root").is_some()
                && std::env::args().any(|arg| arg == "--smoke-provider-switch")
                && std::env::args().any(|arg| arg == "--smoke") =>
        {
            let client = args
                .first()
                .and_then(Value::as_str)
                .ok_or("缺少测试客户端")?;
            let expected = args.get(1).and_then(Value::as_str).ok_or("缺少测试服务")?;
            if !matches!(client, "codex" | "claude") || !matches!(expected, "a" | "b") {
                return Err("无效的本地客户端测试".into());
            }
            let base = argument("--smoke-upstream").ok_or("缺少本地测试服务")?;
            let url = reqwest::Url::parse(&base).map_err(|error| error.to_string())?;
            if url.scheme() != "http" || url.host_str() != Some("127.0.0.1") {
                return Err("客户端验收只允许本地服务".into());
            }
            reqwest::Client::new()
                .post(format!("{base}/control/run/{client}/{expected}"))
                .timeout(std::time::Duration::from_secs(60))
                .send()
                .await
                .map_err(|error| error.to_string())?
                .error_for_status()
                .map_err(|error| error.to_string())?
                .json::<Value>()
                .await
                .map_err(|error| error.to_string())
        }
        "smokeContext" if std::env::args().any(|arg| arg == "--smoke") => {
            let base = argument("--smoke-upstream");
            if let Some(ref base) = base {
                let url = reqwest::Url::parse(base).map_err(|e| e.to_string())?;
                if url.scheme() != "http"
                    || ![Some("127.0.0.1"), Some("localhost")].contains(&url.host_str())
                {
                    return Err("smoke 只允许本地测试服务".into());
                }
            }
            Ok(
                json!({"upstream":base,"physical":std::env::args().any(|arg|arg=="--smoke-physical"),"nativeOfficial":std::env::args().any(|arg|arg=="--smoke-native-official"),"performanceDurationMs":argument("--smoke-duration-ms").and_then(|value|value.parse::<u64>().ok())}),
            )
        }
        "smokeExternalClientConflict" if std::env::args().any(|arg| arg == "--smoke") => {
            pilot.lock().await.smoke_external_client_conflict()
        }
        "smokeRequest" if std::env::args().any(|arg| arg == "--smoke") => {
            let base = pilot.lock().await.state()["localBaseUrl"]
                .as_str()
                .ok_or("Gateway 未运行")?
                .to_string();
            let hidden = args.first().and_then(Value::as_bool).unwrap_or(false);
            if hidden {
                window.hide().map_err(|e| e.to_string())?;
            }
            let generic = args
                .first()
                .and_then(|v| v.get("client"))
                .and_then(Value::as_str);
            let (path, mut payload) = if let Some(client) = generic {
                if client != "opencode" {
                    return Err("无效隔离测试客户端".into());
                }
                (
                    format!("/clients/{client}/v1/chat/completions"),
                    json!({"model":"gpt-4.1","messages":[{"role":"user","content":"isolated native WebKit smoke"}],"stream":true}),
                )
            } else {
                (
                    "/v1/responses".into(),
                    json!({"model":"pilot-model","input":"isolated native WebKit smoke","stream":true}),
                )
            };
            if args.first().is_some_and(|v| v["hold"] == true) {
                payload["input"] = json!("isolated native held smoke");
            }
            if args
                .first()
                .is_some_and(|v| v["tool"] == true || v["toolResult"] == true)
            {
                let mut input = vec![json!({"role":"user","content":"isolated WebKit tool turn"})];
                if args.first().is_some_and(|v| v["toolResult"] == true) {
                    input.push(json!({"type":"function_call","call_id":"webview-tool-call","name":"lookup","arguments":"{}"}));
                    input.push(json!({"type":"function_call_output","call_id":"webview-tool-call","output":"isolated read-only result"}));
                }
                payload["input"] = json!(input);
            }
            let request = reqwest::Client::new()
                .post(format!("{base}{path}"))
                .json(&payload);
            let request = if argument("--pilot-root").is_some()
                && std::env::args().any(|arg| arg == "--smoke-performance")
            {
                request.header("x-codex-thread-id", "isolated-performance-session")
            } else {
                request
            };
            let response = request.send().await.map_err(|e| e.to_string())?;
            let status = response.status().as_u16();
            let body = response.text().await.map_err(|e| e.to_string())?;
            let visible = window.is_visible().map_err(|e| e.to_string())?;
            if hidden {
                window.show().map_err(|e| e.to_string())?;
            }
            Ok(json!({"status":status,"body":body,"visibleDuringRequest":visible}))
        }
        "openDataFolder" | "openLogFolder" | "openBackupFolder" => {
            let backup_id = args.first().and_then(Value::as_str).unwrap_or("");
            let p = pilot.lock().await;
            let path = if method == "openDataFolder" {
                p.trace_root()
            } else if method == "openBackupFolder" {
                p.backup_folder(backup_id)?
            } else {
                p.log_root()
            };
            drop(p);
            if method == "openBackupFolder" && !backup_id.is_empty() {
                #[cfg(target_os = "windows")]
                let selected = windows_reveal::select_backup(&path)?;
                #[cfg(not(target_os = "windows"))]
                let selected = {
                    let selected = app.opener().reveal_item_in_dir(&path).is_ok();
                    if !selected {
                        app.opener()
                            .open_path(
                                path.parent().ok_or("备份目录无效")?.to_string_lossy(),
                                None::<&str>,
                            )
                            .map_err(|e| e.to_string())?;
                    }
                    selected
                };
                return Ok(json!({"selected":selected}));
            }
            #[cfg(target_os = "windows")]
            windows_reveal::open_folder(&path)?;
            #[cfg(not(target_os = "windows"))]
            app.opener()
                .open_path(path.to_string_lossy(), None::<&str>)
                .map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "chooseConfigurationImportFile" => {
            let path = app
                .dialog()
                .file()
                .set_title("选择已有配置")
                .add_filter("配置文件", &["json", "toml", "db", "sqlite", "sqlite3"])
                .blocking_pick_file()
                .map(|p| p.into_path().map_err(|e| e.to_string()))
                .transpose()?;
            Ok(json!(path))
        }
        "chooseDirectory" => {
            let title = if args.first().is_some_and(|input| input["kind"] == "client") {
                "选择已安装的客户端目录"
            } else {
                "选择目录"
            };
            let path = app
                .dialog()
                .file()
                .set_title(title)
                .blocking_pick_folder()
                .map(|p| p.into_path().map_err(|e| e.to_string()))
                .transpose()?;
            Ok(json!(path))
        }
        "chooseTraceBackground" => {
            let file = app
                .dialog()
                .file()
                .set_title("选择 Trace 背景")
                .add_filter("图像", &["png", "jpg", "jpeg", "webp"])
                .blocking_pick_file()
                .map(|p| p.into_path().map_err(|e| e.to_string()))
                .transpose()?;
            let Some(file) = file else {
                return Ok(Value::Null);
            };
            let mut p = pilot.lock().await;
            p.choose_background(&file)
        }
        "copyText" => {
            let value = args.first().and_then(Value::as_str).unwrap_or("");
            copy_text_to_clipboard(value)?;
            Ok(Value::Null)
        }
        "openSetupWebsite" | "openSubscriptionUsage" => {
            let manifest: Value = serde_json::from_str(embedded_assets::setup_websites()?)
                .map_err(|e| e.to_string())?;
            let platform = if cfg!(target_os = "macos") {
                "darwin"
            } else if cfg!(target_os = "windows") {
                "win32"
            } else {
                "linux"
            };
            let arch = if cfg!(target_arch = "aarch64") {
                "arm64"
            } else {
                "x64"
            };
            let site = if method == "openSubscriptionUsage" {
                let subscription = args.first().and_then(Value::as_str).unwrap_or("chatgpt");
                if !["chatgpt", "grok", "copilot", "claude", "cursor", "kiro"]
                    .contains(&subscription)
                {
                    return Err("无效的订阅用量入口".into());
                }
                format!("subscription-{subscription}-usage")
            } else {
                args.first()
                    .and_then(Value::as_str)
                    .ok_or("无效官方链接")?
                    .to_owned()
            };
            let url = manifest[platform][arch][site.as_str()]
                .as_str()
                .ok_or("无效官方链接")?;
            let parsed = reqwest::Url::parse(url).map_err(|e| e.to_string())?;
            if parsed.scheme() != "https"
                || !parsed.username().is_empty()
                || parsed.password().is_some()
            {
                return Err("无效官方链接".into());
            }
            app.opener()
                .open_url(url, None::<&str>)
                .map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "openClientImport" => {
            // Cherry Studio stores providers in its own database. Its provider
            // link opens an add-provider dialog for the user to confirm.
            if args.first().and_then(Value::as_str) != Some("cherry-studio") {
                return Err("此客户端不支持一键导入".into());
            }
            let base = pilot.lock().await.state()["localBaseUrl"]
                .as_str()
                .ok_or("开启 Trace 后可导入")?
                .to_string();
            let url = cherry_studio_link(&base);
            app.opener()
                .open_url(url, None::<&str>)
                .map_err(|_| "无法打开 Cherry Studio，请确认已安装后重试".to_string())?;
            Ok(Value::Null)
        }
        "openDashboard" => {
            let mut state = pilot.lock().await;
            let theme = window_theme(state.state()["theme"].as_str().unwrap_or("day"));
            let url = state.dashboard_url().await?;
            drop(state);
            if let Some(existing) = app.get_webview_window("dashboard") {
                existing.unminimize().map_err(|e| e.to_string())?;
                existing.show().map_err(|e| e.to_string())?;
                existing.set_focus().map_err(|e| e.to_string())?;
            } else {
                // Work-area coordinates are physical; window bounds are logical.
                // Keep a readable initial size on Retina and smaller displays.
                let monitor = window.current_monitor().map_err(|e| e.to_string())?;
                let (width, height, position) = if let Some(monitor) = monitor {
                    let scale = monitor.scale_factor();
                    let area = monitor.work_area();
                    let width =
                        1280.0_f64.min((f64::from(area.size.width) / scale - 48.0).max(1.0));
                    let height =
                        820.0_f64.min((f64::from(area.size.height) / scale - 72.0).max(1.0));
                    (
                        width,
                        height,
                        Some((
                            f64::from(area.position.x) / scale
                                + (f64::from(area.size.width) / scale - width) / 2.0,
                            f64::from(area.position.y) / scale
                                + (f64::from(area.size.height) / scale - height) / 2.0,
                        )),
                    )
                } else {
                    (1280.0, 820.0, None)
                };
                let builder = tauri::WebviewWindowBuilder::new(
                    &app,
                    "dashboard",
                    tauri::WebviewUrl::External(
                        reqwest::Url::parse(&url).map_err(|e| e.to_string())?,
                    ),
                )
                .theme(theme)
                .title("XwX Deck Trace")
                .inner_size(width, height)
                .min_inner_size(900.0_f64.min(width), 600.0_f64.min(height));
                let builder = if let Some((x, y)) = position {
                    builder.position(x, y)
                } else {
                    builder.center()
                };
                #[cfg(target_os = "windows")]
                let builder = if let Some(root) = argument("--pilot-root") {
                    builder
                        .incognito(true)
                        .data_directory(isolated_webview::directory(
                            &PathBuf::from(root),
                            "viewer-webview",
                        )?)
                } else {
                    builder
                };
                #[cfg(target_os = "windows")]
                let builder = match windows_tray::main_environment(&app) {
                    Some(environment) => builder.with_environment(environment),
                    None => builder,
                };
                builder.build().map_err(|e| e.to_string())?;
            }
            Ok(Value::Null)
        }
        "minimizeWindow" => {
            window.minimize().map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "toggleMaximize" => {
            if window.is_maximized().map_err(|e| e.to_string())? {
                window.unmaximize()
            } else {
                window.maximize()
            }
            .map_err(|e| e.to_string())?;
            Ok(
                json!({"maximized":window.is_maximized().map_err(|e|e.to_string())?,"fullscreen":window.is_fullscreen().map_err(|e|e.to_string())?}),
            )
        }
        "toggleFullscreen" => {
            let fullscreen = !window.is_fullscreen().map_err(|e| e.to_string())?;
            window
                .set_fullscreen(fullscreen)
                .map_err(|e| e.to_string())?;
            Ok(json!({"fullscreen":fullscreen}))
        }
        "moveWindowStart" => {
            window.start_dragging().map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "resizeWindowStart" => {
            let edge = args
                .first()
                .map(|v| v["edge"].as_str().unwrap_or(""))
                .unwrap_or("");
            let direction = match edge {
                "n" => tauri_runtime::ResizeDirection::North,
                "s" => tauri_runtime::ResizeDirection::South,
                "e" => tauri_runtime::ResizeDirection::East,
                "w" => tauri_runtime::ResizeDirection::West,
                "ne" => tauri_runtime::ResizeDirection::NorthEast,
                "nw" => tauri_runtime::ResizeDirection::NorthWest,
                "se" => tauri_runtime::ResizeDirection::SouthEast,
                "sw" => tauri_runtime::ResizeDirection::SouthWest,
                _ => return Err("无效窗口边缘".into()),
            };
            window
                .as_ref()
                .window()
                .start_resize_dragging(direction)
                .map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "closeWindow" => {
            if window.label() == "main" {
                window.hide().map_err(|e| e.to_string())?;
            } else {
                window.close().map_err(|e| e.to_string())?;
            }
            Ok(Value::Null)
        }
        "smokeRequestExit" if std::env::args().any(|arg| arg == "--smoke") => {
            app.exit(0);
            Ok(Value::Null)
        }
        "confirmApplicationExit" => {
            app.exit(0);
            Ok(Value::Null)
        }
        "acknowledgeApplicationResetResult" => {
            let result = pilot
                .lock()
                .await
                .call("getApplicationResetResult", &[])
                .await?;
            if result.is_null() || result["atMs"] != args.first().cloned().unwrap_or(Value::Null) {
                return Err("重置记录已变化，请重新检查".into());
            }
            if args.get(1) == Some(&json!(true)) {
                let backup = result["backupPath"]
                    .as_str()
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute() && p.is_dir())
                    .ok_or("备份目录不可用")?;
                #[cfg(target_os = "windows")]
                windows_reveal::open_folder(&backup)?;
                #[cfg(not(target_os = "windows"))]
                app.opener()
                    .open_path(backup.to_string_lossy().into_owned(), None::<&str>)
                    .map_err(|e| e.to_string())?;
            }
            pilot
                .lock()
                .await
                .call(
                    "ackApplicationResetResult",
                    &[json!({"atMs":result["atMs"]})],
                )
                .await?;
            Ok(Value::Null)
        }
        _ => {
            let mut pilot = pilot.lock().await;
            let state_before = pilot.state_revision();
            if method == "toggleTracing" {
                sync_trace_tray(&app, &pilot.state(), true);
            }
            let result = pilot.call(&method, &args).await;
            let mut state = pilot.state();
            sync_trace_tray(&app, &state, false);
            let reminder_eligible = pilot.official_quota_reminder_target().is_some();
            drop(pilot);
            let result = result?;
            if method == "setTheme" {
                sync_window_theme(&app, result["theme"].as_str().unwrap_or("day"))?;
            }
            if matches!(
                method.as_str(),
                "updateCodexEnhancements"
                    | "switchClientProvider"
                    | "toggleTracing"
                    | "dismissOfficialQuotaReminder"
            ) {
                let isolated = official_quota_notifications_suppressed();
                if !reminder_eligible || method == "dismissOfficialQuotaReminder" {
                    desktop_notifications::clear_official_quota(isolated);
                    let _ = app.emit("pilot-official-quota-reminder-clear", ());
                } else {
                    trigger_official_quota_check(
                        app.clone(),
                        app.state::<Shared>().inner().clone(),
                        OFFICIAL_QUOTA_LIVE_THROTTLE_MS,
                        isolated,
                    );
                }
            }
            if result.get("readiness").is_some() {
                let _ = app.emit("pilot-state", &result);
            } else if state_before > 0
                && state["revision"]
                    .as_u64()
                    .is_some_and(|revision| revision > state_before)
            {
                Pilot::omit_cached_background(&mut state);
                let _ = app.emit("pilot-state", &state);
            }
            Ok(result)
        }
    }
}

#[tauri::command]
async fn pilot_smoke_progress(
    caller: tauri::WebviewWindow,
    pilot: tauri::State<'_, Shared>,
    checks: Vec<String>,
    pending: Option<String>,
) -> Result<(), String> {
    if caller.label() != "main"
        || !std::env::args().any(|arg| arg == "--smoke")
        || checks.len() > 300
        || checks.iter().any(|s| s.len() > 1024)
    {
        return Err("无效隔离验证进度".into());
    }
    let root = pilot.lock().await.data_root();
    std::fs::write(root.join("native-smoke-progress.json"),serde_json::to_vec(&json!({"checks":checks,"pending":pending.map(|s|s.chars().take(256).collect::<String>()),"passed":false})).map_err(|_|"验证进度序列化失败")?).map_err(|_|"验证进度保存失败".into())
}
#[tauri::command]
async fn pilot_smoke_report(
    app: tauri::AppHandle,
    caller: tauri::WebviewWindow,
    pilot: tauri::State<'_, Shared>,
    report: Value,
) -> Result<(), String> {
    if caller.label() != "main" || !std::env::args().any(|arg| arg == "--smoke") {
        return Err("仅隔离 smoke 启动可保存验证证据".into());
    }
    let pilot = pilot.lock().await;
    std::fs::write(
        pilot.root.join("native-smoke.json"),
        serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if std::env::args().any(|arg| arg == "--smoke-exit") && !pilot.active() {
        #[cfg(target_os = "windows")]
        if let Some(directory) = std::env::var_os("XWX_DECK_UPDATE_READY_DIR") {
            // Keep the test application alive until its real worker observes readiness.
            for _ in 0..100 {
                if PathBuf::from(&directory).join("confirmed.json").is_file() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            app.exit(0);
        });
    }
    Ok(())
}

async fn isolated_rpc(pilot: Shared, request: &Value) -> Result<Value, String> {
    let method = request["method"].as_str().unwrap_or("");
    let _rpc = core::admit_rpc(method)?;
    _rpc.run(isolated_rpc_inner(pilot, request)).await
}
async fn isolated_rpc_inner(pilot: Shared, request: &Value) -> Result<Value, String> {
    let method = request["method"].as_str().unwrap_or("");
    let args = request["args"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let input = args.first().cloned().unwrap_or(Value::Null);
    if let Some(result) = edition::isolated_rpc(&pilot, method, args).await {
        return result;
    }
    match method {
        "fetchProviderModels" | "fetchModels" => {
            let job = pilot.lock().await.catalog_job(method, args)?;
            if let Some(job) = job {
                let entries = job.execute().await?;
                pilot.lock().await.finish_catalog(&job, entries)
            } else {
                pilot.lock().await.call(method, args).await
            }
        }
        "repairApplication" => {
            let metadata = pilot.lock().await.metadata_context();
            metadata.repair(pilot.clone()).await
        }
        "getLegacyRendererPreferences" => {
            let (root, keys) = pilot.lock().await.renderer_preferences_context();
            let mut report = renderer_preferences::load(&root, &keys).await?;
            report["initializationScript"] =
                json!(renderer_preferences::initialization_script(&report));
            Ok(report)
        }
        "previewConfigurationImport" => {
            let scan = pilot.lock().await.preview_import(&input);
            scan.await
        }
        "validateProvider" => {
            let job = pilot.lock().await.validation_job(&input)?;
            Pilot::execute_validation(job).await
        }
        "checkForUpdates" => {
            let updates = pilot.lock().await.updates_context();
            updates.check().await
        }
        "refreshSubscriptionUsage" => {
            let accounts = pilot.lock().await.subscription_context();
            accounts
                .refresh_usage(input["platform"].as_str().unwrap_or(""))
                .await?;
            Ok(accounts.snapshot().await)
        }
        "getOfficialChatgptResetCredits" => {
            let accounts = pilot.lock().await.subscription_context();
            accounts
                .official_credits(args.first().and_then(|v| v.as_str()).unwrap_or(""))
                .await
        }
        "consumeOfficialChatgptResetCredit" => {
            let accounts = pilot.lock().await.subscription_context();
            accounts
                .consume_official_credit(args.first().unwrap_or(&Value::Null))
                .await
        }
        "getOfficialChatgptAccount" => {
            let job = pilot.lock().await.official_chatgpt_job();
            if args.first().is_some_and(|input| input["refresh"] == false) {
                job.cached()
            } else {
                job.execute().await
            }
        }
        "checkOfficialQuotaReminder" => {
            let input = args.first().cloned().unwrap_or(Value::Null);
            let refresh = input["refresh"].as_bool().unwrap_or(true);
            let record_reminded = input["recordReminded"].as_bool().unwrap_or(false);
            let force_include = input["forceIncludeReminded"].as_bool().unwrap_or(false);
            let target = { pilot.lock().await.official_quota_reminder_target() };
            let Some((job, _)) = target else {
                return Ok(
                    json!({"eligible":false,"exhausted":false,"shouldRemind":false,"alreadyReminded":false,"reminder":Value::Null}),
                );
            };
            let account = if refresh {
                job.execute().await?
            } else {
                job.cached()?
            };
            let evaluated = pilot.lock().await.evaluate_official_quota_reminder(
                &account,
                record_reminded,
                force_include,
            );
            Ok(evaluated)
        }
        "getSubscriptionAccounts" => {
            let accounts = pilot.lock().await.subscription_context();
            Ok(accounts.snapshot().await)
        }
        "signOutSubscriptionAccount" => {
            let accounts = pilot.lock().await.subscription_context();
            if core::is_imported_subscription(input.as_str().unwrap_or("")) {
                pilot
                    .lock()
                    .await
                    .call("signOutSubscriptionAccount", &[input])
                    .await
            } else {
                accounts.sign_out_input(&input).await
            }
        }
        "cancelSubscriptionSignIn" => {
            let accounts = pilot.lock().await.subscription_context();
            Ok(accounts.cancel().await)
        }
        "beginSubscriptionSignIn" => {
            let accounts = pilot.lock().await.subscription_context();
            accounts.begin_input(&input).await
        }
        "reopenSubscriptionSignInBrowser" => {
            let accounts = pilot.lock().await.subscription_context();
            let _ = accounts.authorization_url().await?;
            accounts.clear_browser_open_failed().await;
            Ok(accounts.snapshot().await)
        }
        "copySubscriptionSignInUrl" => {
            let accounts = pilot.lock().await.subscription_context();
            let _ = accounts.authorization_url().await?;
            Ok(json!({ "copied": true }))
        }

        "refreshMetadata" => {
            let metadata = pilot.lock().await.metadata_context();
            metadata
                .refresh(
                    pilot.clone(),
                    args.first().cloned().unwrap_or(
                        json!({"topics":["models","capabilities","pricing"],"reason":"manual"}),
                    ),
                )
                .await
        }

        _ => pilot.lock().await.call(method, args).await,
    }
}

fn copy_text_to_clipboard(value: &str) -> Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut command = Command::new(if cfg!(target_os = "macos") {
            "/usr/bin/pbcopy"
        } else {
            "clip.exe"
        });
        command.stdin(Stdio::piped());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command.spawn().map_err(|e| e.to_string())?;
        #[cfg(target_os = "windows")]
        let encoded: Vec<u8> = [0xfeffu16]
            .into_iter()
            .chain(value.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        #[cfg(target_os = "windows")]
        let bytes = encoded.as_slice();
        #[cfg(target_os = "macos")]
        let bytes = value.as_bytes();
        child
            .stdin
            .take()
            .ok_or("无法写入剪贴板")?
            .write_all(bytes)
            .map_err(|e| e.to_string())?;
        if !child.wait().map_err(|e| e.to_string())?.success() {
            return Err("复制失败".into());
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = value;
        Err("当前平台没有原生剪贴板支持".into())
    }
}

fn argument(name: &str) -> Option<String> {
    let args: Vec<_> = std::env::args().collect();
    args.windows(2).find(|a| a[0] == name).map(|a| a[1].clone())
}

// Cherry Studio decodes standard base64 only; URL-safe base64 decodes wrong.
fn cherry_studio_link(base: &str) -> String {
    use base64::Engine;
    let data = json!({"id":"xwx-deck","baseUrl":format!("{base}/clients/cherry-studio/v1"),"apiKey":"xwx-deck","name":"XwX Deck","type":"openai"});
    let encoded = base64::engine::general_purpose::STANDARD.encode(data.to_string());
    let escaped = encoded
        .replace('+', "%2B")
        .replace('/', "%2F")
        .replace('=', "%3D");
    format!("cherrystudio://providers/api-keys?v=1&data={escaped}")
}

fn window_theme(preference: &str) -> Option<tauri::Theme> {
    match preference {
        "night" => Some(tauri::Theme::Dark),
        "day" => Some(tauri::Theme::Light),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn tint_main_titlebar(window: &tauri::Window, theme: tauri::Theme) -> tauri::Result<()> {
    // Match the rendered sidebar behind the transparent AppKit titlebar.
    let gray = if theme == tauri::Theme::Dark {
        0x18
    } else {
        0xf7
    };
    window.set_background_color(Some(tauri::window::Color(gray, gray, gray, 255)))
}

fn sync_window_theme(app: &tauri::AppHandle, preference: &str) -> Result<(), String> {
    for window in app.webview_windows().values() {
        window
            .set_theme(window_theme(preference))
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    if let Some(main) = app.get_webview_window("main") {
        let window = main.as_ref().window();
        let theme = match window_theme(preference) {
            Some(selected) => selected,
            None => window.theme().map_err(|e| e.to_string())?,
        };
        tint_main_titlebar(&window, theme).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn show_main(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        #[cfg(not(target_os = "windows"))]
        let _ = window.set_focus();
        #[cfg(target_os = "windows")]
        {
            let _ = windows_menus::focus(&window);
        }
    }
}

fn show_licenses(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("licenses") {
        let _ = window.show();
        let _ = window.set_focus();
    } else {
        let builder = tauri::WebviewWindowBuilder::new(
            app,
            "licenses",
            tauri::WebviewUrl::App("licenses.html".into()),
        )
        .title("XwX Deck 开源许可证")
        .inner_size(850.0, 650.0);
        #[cfg(target_os = "windows")]
        let builder = if let Some(root) = argument("--pilot-root") {
            match isolated_webview::directory(&PathBuf::from(root), "licenses-webview") {
                Ok(path) => builder.incognito(true).data_directory(path),
                Err(error) => {
                    eprintln!("{error}");
                    return;
                }
            }
        } else {
            builder
        };
        #[cfg(target_os = "windows")]
        let builder = match windows_tray::main_environment(app) {
            Some(environment) => builder.with_environment(environment),
            None => builder,
        };
        let _ = builder.build();
    }
}

fn show_startup_recovery(message: &str) {
    #[cfg(target_os = "windows")]
    windows_recovery::show(message);
    #[cfg(not(target_os = "windows"))]
    {
        // No Pilot is opened and no browser store is created while data recovery
        // is blocked. A Finder launch still gets an actionable native explanation.
        let mut context = crate::app_context();
        for window in &mut context.config_mut().app.windows {
            window.create = false;
        }
        if let Ok(app) = tauri::Builder::default()
            .plugin(tauri_plugin_dialog::init())
            .build(context)
        {
            let message = message.to_owned();
            app.run(move |app, event| {
                if matches!(event, tauri::RunEvent::Ready) {
                    let handle = app.clone();
                    app.dialog()
                        .message(&message)
                        .title("XwX Deck 无法启动")
                        .show(move |_| handle.exit(2));
                }
            });
        }
    }
}

static CONTEXT_FACTORY: std::sync::OnceLock<fn() -> tauri::Context> = std::sync::OnceLock::new();

pub(crate) fn app_context() -> tauri::Context {
    (CONTEXT_FACTORY
        .get()
        .expect("missing Tauri context factory"))()
}
pub fn run(make_context: fn() -> tauri::Context) {
    let _ = CONTEXT_FACTORY.set(make_context);
    // Edition command-line tools finish before the desktop runtime starts.
    if edition::run_command_line() {
        return;
    }
    #[cfg(windows)]
    match windows_lifetime::detach_normal_launch() {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => eprintln!("{error}"),
    }
    #[cfg(feature = "update-validation")]
    if let Err(error) = update_validation::guard_launch() {
        eprintln!("{error}");
        std::process::exit(2);
    }
    // A replacement launch must be admitted by the exact signed helper before
    // opening configuration, credentials, Trace or other user data.
    #[cfg(target_os = "macos")]
    if let Err(error) = macos_update::notify_starting() {
        eprintln!("更新启动未获确认，尚未打开用户数据：{error}");
        std::process::exit(2);
    }
    #[cfg(feature = "update-validation")]
    if let Some(root) = argument("--pilot-root") {
        update_validation::inject_startup_failure(std::path::Path::new(&root));
    }
    let startup_clock = std::time::Instant::now();
    if let Some(path) = argument("--application-reset-worker") {
        match core::reset_worker(std::path::Path::new(&path)) {
            Ok(()) => {}
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        }
        return;
    }
    if let Some(source) = argument("--legacy-renderer-worker") {
        match renderer_preferences::worker(
            std::path::Path::new(&source),
            &argument("--renderer-keys").unwrap_or_default(),
        ) {
            Ok(report) => println!("{report}"),
            Err(_) => {
                eprintln!("旧版界面偏好读取失败，原文件未改动");
                std::process::exit(2);
            }
        }
        return;
    }
    if let Some(mode) = argument("--credential-store-diagnostic") {
        let result = core::credential_store_diagnostic(
            &mode,
            &argument("--probe-id").unwrap_or_default(),
            &argument("--probe-challenge").unwrap_or_default(),
        );
        match result {
            Ok(report) => println!("{report}"),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        }
        return;
    }
    if std::env::args().any(|arg| arg == "--pilot-os-credentials")
        && argument("--pilot-root").is_none()
        && !(argument("--export-credential-backup").is_some()
            && std::env::args().any(|arg| arg == "--export-isolated-test"))
    {
        eprintln!("系统凭据验证需要显式 --pilot-root 隔离目录。");
        std::process::exit(2);
    }
    if let Some(root) = argument("--export-credential-backup") {
        let result = argument("--export-destination")
            .ok_or("缺少 --export-destination".to_string())
            .and_then(|destination| {
                core::export_credential_backup(
                    std::path::Path::new(&root),
                    std::path::Path::new(&destination),
                    std::env::args().any(|a| a == "--export-original"),
                    std::env::args().any(|a| a == "--export-isolated-test"),
                )
            });
        match result {
            Ok(report) => println!("{report}"),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        }
        return;
    }
    if let Some(url) = argument("--subscription-url") {
        let Some(path) = std::env::var_os("XWX_AUTH_URL_FILE").map(PathBuf::from) else {
            std::process::exit(1);
        };
        let valid = path.file_name().is_some_and(|name| name == "opened-url")
            && path
                .components()
                .any(|part| part.as_os_str() == "claude-subscription-homes")
            && reqwest::Url::parse(&url).is_ok_and(|url| {
                url.scheme() == "https"
                    || url.scheme() == "http" && url.host_str() == Some("127.0.0.1")
            });
        if !valid {
            std::process::exit(1);
        }
        let result = (|| -> std::io::Result<()> {
            use std::io::Write;
            let mut options = std::fs::OpenOptions::new();
            options.create(true).truncate(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(path)?;
            file.write_all(url.as_bytes())?;
            file.sync_all()
        })();
        std::process::exit(if result.is_ok() { 0 } else { 1 });
    }
    #[cfg(target_os = "windows")]
    if let Some(code) = windows_setup::worker() {
        std::process::exit(code);
    }
    #[cfg(target_os = "windows")]
    if let Some(code) = portable_update::worker() {
        std::process::exit(code);
    }
    #[cfg(target_os = "macos")]
    if let Some(code) = macos_update::worker() {
        std::process::exit(code);
    }
    #[cfg(target_os = "macos")]
    if let Some(dmg) = argument("--verify-macos-update") {
        let result = (|| -> Result<(), String> {
            let root = PathBuf::from(argument("--pilot-root").ok_or("验证需要隔离目录")?);
            if !root.join(".xwx-rust-pilot").is_file() {
                return Err("验证需要已初始化的隔离目录".into());
            }
            let job = macos_update::prepare(
                std::path::Path::new(&dmg),
                &argument("--target-version").ok_or("缺少目标版本")?,
                &root,
                false,
            )?;
            macos_update::discard(job);
            Ok(())
        })();
        println!(
            "{}",
            json!({"verified":result.is_ok(),"error":result.as_ref().err()})
        );
        std::process::exit(if result.is_ok() { 0 } else { 1 });
    }
    let acceptance_rpc =
        cfg!(feature = "manual-acceptance") && std::env::args().any(|a| a == "--acceptance-rpc");
    let rpc_mode = acceptance_rpc || std::env::args().any(|a| a == "--rpc");
    if (option_env!("XWX_NATIVE_PILOT") == Some("1")
        || std::env::args().any(|a| {
            a == "--smoke"
                || a == "--rpc"
                || a == "--pilot-webview-persistent"
                || a == "--pilot-remove-webview-store"
        }))
        && argument("--pilot-root").is_none()
    {
        eprintln!("Verification requires --pilot-root.");
        std::process::exit(2);
    }
    let readiness: Value = serde_json::from_str(include_str!("../migration-status.json"))
        .expect("embedded migration readiness");
    if readiness["productionReady"] != true
        && !cfg!(feature = "manual-acceptance")
        && argument("--pilot-root").is_none()
    {
        let message = "此隔离验证包不能直接启动。请使用源码仓库的 npm run start:native:isolated，或安装可直接打开的 XwX Deck 人工验收包。原数据未修改。";
        eprintln!("{message}");
        show_startup_recovery(message);
        std::process::exit(2);
    }
    let edition_startup = edition::Startup::prepare(rpc_mode);
    let selected_root = argument("--pilot-root")
        .or_else(|| argument("--data-root"))
        .map(|path| Ok((PathBuf::from(path), None)))
        .unwrap_or_else(edition::default_data_root);
    let (root, legacy_conflict) = match selected_root {
        Ok(selected) => selected,
        Err(error) => {
            eprintln!("{error}");
            if !rpc_mode {
                show_startup_recovery(&error);
            }
            std::process::exit(2);
        }
    };
    if let Some(binding) = argument("--native-auth-token") {
        let result = tauri::async_runtime::block_on(core::native_auth::print_token(
            root,
            &binding,
            argument("--pilot-root").is_some(),
        ));
        if let Err(error) = result {
            eprintln!("{error}");
            std::process::exit(2);
        }
        return;
    }
    // A shortcut or a second portable launch should reveal the live window.
    // RPC and ordinary smoke fixtures retain their independent process semantics.
    let activate_only = std::env::args().any(|arg| arg == "--activate-existing");
    if !rpc_mode && (argument("--pilot-root").is_none() || activate_only) {
        let reveal = !std::env::args()
            .any(|arg| arg == "--launch-hidden" || cfg!(windows) && arg == "--hidden");
        let activated = tauri::async_runtime::block_on(core::native_auth::activate(&root, reveal));
        if activate_only {
            std::process::exit(if activated { 0 } else { 2 });
        }
        if activated {
            return;
        }
    }
    #[cfg(target_os = "windows")]
    if argument("--pilot-root").is_some() && std::env::args().any(|arg| arg == "--smoke-recovery") {
        windows_recovery::show("隔离启动失败验收：<script>window.recoveryInjected=true</script>\n原配置保留，请检查恢复记录。");
        std::process::exit(2);
    }
    match core::pending_reset(&root) {
        Ok(Some(job)) => match core::resume_reset(&job) {
            Ok(()) => {
                eprintln!("正在恢复上次重置，原数据与备份保留；完成后会重新打开应用。");
                std::process::exit(0);
            }
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        },
        Ok(None) => {}
        Err(error) => {
            eprintln!("{error}");
            if !rpc_mode {
                show_startup_recovery(&error);
            }
            std::process::exit(2);
        }
    }
    edition::migrate_root(&root);
    let open_started = std::time::Instant::now();
    let pilot = match Pilot::open(root.clone()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            if !rpc_mode {
                // The first process owns the root before its activation pipe
                // is ready. A rapid second launch waits for that handoff.
                if e == core::native_auth::ROOT_BUSY {
                    let activated = tauri::async_runtime::block_on(async {
                        let deadline =
                            std::time::Instant::now() + std::time::Duration::from_secs(10);
                        loop {
                            if core::native_auth::activate(&root, true).await {
                                return true;
                            }
                            if std::time::Instant::now() >= deadline {
                                return false;
                            }
                            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                        }
                    });
                    if activated {
                        return;
                    }
                }
                show_startup_recovery(&e);
            }
            std::process::exit(2);
        }
    };
    let open_ms = open_started.elapsed().as_millis();
    let native_auth =
        match tauri::async_runtime::block_on(core::native_auth::start(pilot.clone(), !rpc_mode)) {
            Ok(service) => service,
            Err(error) => {
                eprintln!("原生认证入口启动失败：{error}");
                std::process::exit(2);
            }
        };
    if std::env::args().any(|a| a == "--pilot-remove-webview-store") {
        let result = isolated_webview::cleanup(&root);
        match &result {
            Ok(()) => println!("isolated WebView store removed"),
            Err(error) => eprintln!("{error}"),
        }
        std::process::exit(if result.is_ok() { 0 } else { 2 });
    }
    let renderer_preferences = tauri::async_runtime::block_on(async {
        let (root, keys) = pilot.lock().await.renderer_preferences_context();
        match renderer_preferences::load(&root, &keys).await {
            Ok(report) => report,
            Err(error) => {
                pilot.lock().await.renderer_preferences_problem(&error);
                eprintln!("{error}");
                json!({"version":1,"status":"failed","values":{}})
            }
        }
    });
    let backend_ready_ms = startup_clock.elapsed().as_millis();
    if rpc_mode {
        #[cfg(target_os = "windows")]
        if let Some(clock) = isolated_update_clock(&root) {
            tauri::async_runtime::spawn(run_isolated_update_clock(
                pilot.clone(),
                clock,
                root.clone(),
            ));
        }
        let metadata =
            tauri::async_runtime::block_on(async { pilot.lock().await.metadata_context() });
        metadata.start(pilot.clone(), std::sync::Arc::new(|_| {}));
        let mut pending = Vec::new();
        for line in std::io::stdin().lock().lines() {
            let request = line.map_err(|e| e.to_string()).and_then(|line| {
                serde_json::from_str::<Value>(&line).map_err(|_| "无效 RPC JSON".into())
            });
            if let Ok(request) = &request {
                if let Some(id) = request.get("requestId").cloned() {
                    let shared = pilot.clone();
                    let request = request.clone();
                    pending.push(tauri::async_runtime::spawn(async move {
                        let result = isolated_rpc(shared, &request).await;
                        let resetting = request["method"] == "resetApplication" && result.is_ok();
                        let response = match result {
                            Ok(result) => json!({"requestId":id,"ok":true,"result":result}),
                            Err(error) => json!({"requestId":id,"ok":false,"error":error}),
                        };
                        println!("{response}");
                        let _ = std::io::stdout().flush();
                        if resetting {
                            std::process::exit(0);
                        }
                    }));
                    continue;
                }
            }
            let resetting = request
                .as_ref()
                .is_ok_and(|request| request["method"] == "resetApplication");
            let shared = pilot.clone();
            let result = request.and_then(|request| {
                tauri::async_runtime::block_on(async move {
                    tauri::async_runtime::spawn(async move { isolated_rpc(shared, &request).await })
                        .await
                        .map_err(|e| e.to_string())?
                })
            });
            let resetting = resetting && result.is_ok();
            let response = match result {
                Ok(result) => json!({"ok":true,"result":result}),
                Err(error) => json!({"ok":false,"error":error}),
            };
            println!("{response}");
            let _ = std::io::stdout().flush();
            if resetting {
                std::process::exit(0);
            }
        }
        tauri::async_runtime::block_on(async {
            for task in pending {
                let _ = task.await;
            }
        });
        let result = tauri::async_runtime::block_on(async {
            let mut p = pilot.lock().await;
            let result = p.stop().await;
            if result.is_ok() {
                p.release_lock();
            }
            result
        });
        if let Err(e) = result {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    let smoke = std::env::args().any(|arg| arg == "--smoke");
    let restart_stage = if smoke {
        argument("--smoke-renderer-restart")
            .and_then(|s| s.parse::<u8>().ok())
            .filter(|n| (1..=9).contains(n))
    } else {
        None
    };
    let reset_smoke = smoke && std::env::args().any(|arg| arg == "--smoke-application-reset");
    let preferences_smoke = smoke
        && (reset_smoke
            || restart_stage.is_some()
            || std::env::args().any(|arg| arg == "--smoke-renderer-preferences"));
    let mut preferences_script = renderer_preferences::initialization_script(&renderer_preferences);
    if preferences_smoke {
        let keys = renderer_preferences["values"]
            .as_object()
            .map(|values| values.keys().collect::<Vec<_>>())
            .unwrap_or_default();
        let keys = serde_json::to_string(&keys)
            .unwrap()
            .replace('<', "\\u003c");
        let expected = renderer_preferences["values"]
            .to_string()
            .replace('<', "\\u003c");
        preferences_script.push_str(&format!(";if(['tauri:','http:'].includes(location.protocol)){{window.__nativeRendererPreferencesExpected={expected};window.__nativeRendererPreferencesBoot=Object.fromEntries({keys}.map(k=>[k,localStorage.getItem(k)]));}}"));
    }
    if let Some(stage) = restart_stage {
        preferences_script.push_str(&format!(";window.__nativeRendererRestartStage={stage};"));
    }
    if preferences_smoke && std::env::args().any(|arg| arg == "--smoke-storage-sentinel") {
        preferences_script.push_str(";window.__nativeRendererPreferencesSentinel=true;");
    }
    let persistent_root = if std::env::args().any(|a| a == "--pilot-webview-persistent") {
        Some(root.clone())
    } else {
        None
    };
    #[cfg(target_os = "windows")]
    let isolated_root = argument("--pilot-root").map(|_| root.clone());
    let builder = embedded_fonts::builder();
    let startup_report_root = root.clone();
    let startup_reported = std::sync::atomic::AtomicBool::new(false);
    let builder = edition_startup.builder(builder);
    #[cfg(target_os = "macos")]
    let builder = builder
        .manage(webcrypto_store::Store::new(
            &root,
            argument("--pilot-root").is_some(),
        ))
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("private-webcrypto")
                .on_webview_ready(|webview| {
                    if let Err(error) = webview.state::<webcrypto_store::Store>().attach(&webview) {
                        eprintln!("{error}");
                    }
                })
                .build(),
        );
    let has_renderer_preferences = preferences_smoke
        || restart_stage.is_some()
        || renderer_preferences["status"] == "read"
        || renderer_preferences["values"]
            .as_object()
            .is_some_and(|values| !values.is_empty());
    let builder = if has_renderer_preferences {
        builder.plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("renderer-preferences")
                .js_init_script(preferences_script)
                .build(),
        )
    } else {
        builder
    };
    let builder = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::Builder::new().app_name("XwX Deck").args(["--launch-hidden"]).build())
        .setup(move |app| {
            #[cfg(target_os="windows")]
            windows_reveal::initialize(app.handle());
            let preference=tauri::async_runtime::block_on(async { app.state::<Shared>().inner().lock().await.state()["theme"].as_str().unwrap_or("day").to_owned() });
            sync_window_theme(app.handle(), &preference).map_err(std::io::Error::other)?;
            if let Some(root) = &persistent_root {
                isolated_webview::create(app, root).map_err(std::io::Error::other)?;
            } else {
                #[cfg(target_os="windows")]
                if let Some(root) = &isolated_root {
                    isolated_webview::create_ephemeral(app, root).map_err(std::io::Error::other)?;
                }
            }
            #[cfg(not(target_os="windows"))]
            use tauri::menu::{Menu,MenuItem};
            use tauri::tray::{TrayIconBuilder,TrayIconEvent,MouseButton,MouseButtonState};
            // Captures must refresh native counters even when WebKit throttles polling.
            let metadata_shared=app.state::<Shared>().inner().clone();
            let metadata_handle=app.handle().clone();
            let metadata=tauri::async_runtime::block_on(async{metadata_shared.lock().await.metadata_context()});
            metadata.start(metadata_shared,std::sync::Arc::new(move|state|{let _=metadata_handle.emit("pilot-state",state);let _=metadata_handle.emit("pilot-metadata",());}));
            let capture_shared=app.state::<Shared>().inner().clone();
            let capture_handle=app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let Ok(mut events)=capture_shared.lock().await.trace_events() else {return;};
                loop {
                    let mut disabled=vec![];
                    match events.recv().await {
                        Ok(event) => if let Some(data)=event.strip_prefix("event: client-route-disabled\ndata: ") {disabled.push(data.trim().to_string());},
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {},
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                    while let Ok(event)=events.try_recv() {
                        if let Some(data)=event.strip_prefix("event: client-route-disabled\ndata: ") {disabled.push(data.trim().to_string());}
                    }
                    for data in disabled {
                        if let Ok(payload)=serde_json::from_str::<serde_json::Value>(&data) {let _=capture_handle.emit("pilot-client-route-disabled",payload);}
                    }
                    let state=capture_shared.lock().await.state_for_capture();
                    let _=capture_handle.emit("pilot-state",state);
                }
            });
            let notice_shared = app.state::<Shared>().inner().clone();
            let notice_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut notices = notice_shared.lock().await.subscription_notices();
                loop {
                    match notices.recv().await {
                        Ok(notice) => {
                            let _ = notice_handle.emit("pilot-notice", notice);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });
            #[cfg(target_os="macos")]{
                use tauri::menu::{Submenu,PredefinedMenuItem};
                let quit=MenuItem::with_id(app,"native-quit","退出 XwX Deck",true,Some("Cmd+Q"))?;
                let licenses=MenuItem::with_id(app,"licenses","开源许可证",true,None::<&str>)?;
                let application=Submenu::with_items(app,"XwX Deck",true,&[&PredefinedMenuItem::about(app,Some("关于 XwX Deck"),None)?,&licenses,&quit])?;
                let edit=Submenu::with_items(app,"编辑",true,&[&PredefinedMenuItem::undo(app,None)?,&PredefinedMenuItem::redo(app,None)?,&PredefinedMenuItem::cut(app,None)?,&PredefinedMenuItem::copy(app,None)?,&PredefinedMenuItem::paste(app,None)?,&PredefinedMenuItem::select_all(app,None)?])?;
                let window=Submenu::with_items(app,"窗口",true,&[&PredefinedMenuItem::minimize(app,None)?,&PredefinedMenuItem::maximize(app,None)?,&PredefinedMenuItem::fullscreen(app,None)?])?;
                app.set_menu(Menu::with_items(app,&[&application,&edit,&window])?)?;
            }
            #[cfg(not(target_os="windows"))]
            let tray = {
            let show=MenuItem::with_id(app,"show","打开 XwX Deck",true,None::<&str>)?;
            let quit=MenuItem::with_id(app,"quit","退出 XwX Deck",true,None::<&str>)?;
            let licenses=MenuItem::with_id(app,"licenses","开源许可证",true,None::<&str>)?;
            let menu=Menu::with_items(app,&[&show,&licenses,&quit])?;
            #[cfg(target_os="macos")]
            let tray_icon=tauri::include_image!("../assets/trayTemplate@2x.png");
            #[cfg(not(target_os="macos"))]
            let tray_icon=tauri::include_image!("../assets/tray.png");
            TrayIconBuilder::with_id("xwx-deck").icon(tray_icon).icon_as_template(cfg!(target_os="macos")).tooltip("XwX Deck").menu(&menu).show_menu_on_left_click(false)
              .on_menu_event(|app,event|{match event.id.as_ref(){"show"=>show_main(app),"trace-start"=>request_trace_from_tray(app,true),"trace-stop"=>request_trace_from_tray(app,false),"licenses"=>show_licenses(app),"quit"=>app.exit(0),_=>{}}})
            };
            #[cfg(target_os="windows")]
            let tray = TrayIconBuilder::with_id("xwx-deck").icon(tauri::include_image!("../assets/tray.png")).tooltip("XwX Deck").show_menu_on_left_click(false);
            tray.on_tray_icon_event(|tray,event|{match event {
                TrayIconEvent::Click{button:MouseButton::Left,button_state:MouseButtonState::Up,..} => {
                    #[cfg(target_os="windows")]windows_tray::hide(tray.app_handle());
                    show_main(tray.app_handle());
                },
                #[cfg(target_os="windows")]
                TrayIconEvent::Click{button:MouseButton::Right,button_state:MouseButtonState::Up,position,..} => windows_tray::open(tray.app_handle(),position),
                _=>{}
            }}).build(app)?;
            sync_trace_tray(app.handle(), &tauri::async_runtime::block_on(async { app.state::<Shared>().lock().await.state() }), false);
            {
                let notif_root = tauri::async_runtime::block_on(async {
                    app.state::<Shared>().lock().await.data_root()
                });
                let notif_isolated = official_quota_notifications_suppressed();
                let notif_app = app.handle().clone();
                let notif_shared = app.state::<Shared>().inner().clone();
                desktop_notifications::init(
                    &notif_root,
                    notif_isolated,
                    std::sync::Arc::new(move |action| {
                        handle_official_quota_notification_action(
                            notif_app.clone(),
                            notif_shared.clone(),
                            action,
                        );
                    }),
                );
                if std::env::args().any(|a| a == "--pilot-root")
                    && std::env::args().any(|a| a == "--smoke-official-quota-reminder")
                {
                    let quota_handle = app.handle().clone();
                    let quota_shared = app.state::<Shared>().inner().clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                        trigger_official_quota_check(
                            quota_handle,
                            quota_shared,
                            0,
                            false,
                        );
                    });
                }
            }
            if !std::env::args().any(|a|a=="--pilot-root") || {
                #[cfg(feature="update-validation")] { update_validation::nightly_mode() }
                #[cfg(not(feature="update-validation"))] { false }
            }{
                let shared=app.state::<Shared>().inner().clone();let handle=app.handle().clone();
                tauri::async_runtime::spawn(async move{
                    let resumed={shared.lock().await.call("resumeTracing",&[]).await};
                    match resumed {
                        Ok(state)=>{
                            sync_trace_tray(&handle,&state,false);
                            let _=handle.emit("pilot-state",state);
                        },
                        Err(error)=>{let mut state=shared.lock().await.state();state["lastError"]=json!(error);let _=handle.emit("pilot-state",state);}
                    }
                    // Low-frequency read-only official quota check while Trace is active
                    // and third-party API + preserveOfficialLogin are both enabled.
                    if !std::env::args().any(|a| a == "--pilot-root") {
                        let quota_shared = shared.clone();
                        let quota_handle = handle.clone();
                        tauri::async_runtime::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_secs(8)).await;
                            trigger_official_quota_check(
                                quota_handle.clone(),
                                quota_shared.clone(),
                                OFFICIAL_QUOTA_LIVE_THROTTLE_MS,
                                false,
                            );
                            let mut interval = tokio::time::interval(
                                std::time::Duration::from_millis(OFFICIAL_QUOTA_BG_INTERVAL_MS),
                            );
                            interval.set_missed_tick_behavior(
                                tokio::time::MissedTickBehavior::Delay,
                            );
                            interval.tick().await;
                            loop {
                                interval.tick().await;
                                let trace_active = { quota_shared.lock().await.active() };
                                if trace_active {
                                    trigger_official_quota_check(
                                        quota_handle.clone(),
                                        quota_shared.clone(),
                                        OFFICIAL_QUOTA_BG_INTERVAL_MS,
                                        false,
                                    );
                                }
                            }
                        });
                    }
                    let updates_ctx = shared.lock().await.updates_context();
                    let mut updates_rx = updates_ctx.subscribe();
                    #[cfg(not(any(target_os="windows",target_os="macos")))] {
                        tokio::time::sleep(std::time::Duration::from_millis(6000)).await;
                        if updates_ctx.state()["status"]=="idle"{if let Ok(state)=updates_ctx.check().await{let _=handle.emit("pilot-update",state);}}
                    }
                    #[cfg(any(target_os="windows",target_os="macos"))] let mut update_clock = UpdateClock::new();
                    #[cfg(any(target_os="windows",target_os="macos"))] let mut update_schedule = UpdateSchedule::default();
                    let mut previous_update=Value::Null;
                    loop{
                        #[cfg(any(target_os="windows",target_os="macos"))]
                        let sleep_duration = {
                            let validation_fast = {
                                #[cfg(feature="update-validation")] { update_validation::nightly_mode() }
                                #[cfg(not(feature="update-validation"))] { false }
                            };
                            if validation_fast {
                                std::time::Duration::from_secs(1)
                            } else {
                                let status = updates_ctx.state()["status"].as_str().unwrap_or("").to_owned();
                                if update_schedule.last_check_ms.is_none() {
                                    std::time::Duration::from_secs(6)
                                } else if status == "ready" || status == "available" {
                                    std::time::Duration::from_secs(15)
                                } else {
                                    std::time::Duration::from_secs(60)
                                }
                            }
                        };
                        #[cfg(not(any(target_os="windows",target_os="macos")))]
                        let sleep_duration = std::time::Duration::from_secs(60);
                        tokio::select! {
                            _ = tokio::time::sleep(sleep_duration) => {}
                            changed = updates_rx.changed() => {
                                if changed.is_ok() {
                                    let pushed = updates_rx.borrow().clone();
                                    if pushed != previous_update {
                                        let _ = handle.emit("pilot-update", &pushed);
                                        previous_update = pushed;
                                    }
                                }
                            }
                        }
                        #[cfg(any(target_os="windows",target_os="macos"))]
                        let elapsed = {
                            let elapsed = update_clock.advance();
                            #[cfg(feature="update-validation")]
                            let elapsed = update_validation::elapsed_ms(elapsed);
                            elapsed
                        };
                        #[cfg(target_os="macos")]
                        let installer = update_schedule.tick(&shared, elapsed, macos_update::idle_for_automatic_install).await;
                        #[cfg(target_os="windows")]
                        let installer = update_schedule.tick(&shared, elapsed, portable_update::idle_for_automatic_install).await;
                        let state = updates_ctx.state();
                        #[cfg(feature="update-validation")]
                        if update_validation::nightly_mode(){let p=shared.lock().await;let _=update_validation::record_poll(&p.root,&state);}
                        if state!=previous_update{let _=handle.emit("pilot-update",&state);previous_update=state.clone();}
                        #[cfg(target_os="macos")]
                        if let Some(installer) = installer {
                            let target_version = installer["targetVersion"].as_str().unwrap_or("").to_owned();
                            match install_macos_update(&handle,shared.clone(),installer,true).await {
                                Ok(MacInstallOutcome::Launched) => break,
                                Ok(MacInstallOutcome::Deferred) => {
                                    eprintln!("Mac 自动更新已延后，当前应用继续可用");
                                }
                                Err(error) => {
                                    eprintln!("Mac 自动更新失败：{error}");
                                    update_schedule.record_auto_failure(&target_version, elapsed);
                                }
                            }
                        }
                        #[cfg(target_os="windows")]
                        if let Some(installer) = installer {
                            let target_version = installer["targetVersion"].as_str().unwrap_or("").to_owned();
                            let launch_hidden = handle
                                .get_webview_window("main")
                                .is_some_and(|window| {
                                    !window.is_visible().unwrap_or(true)
                                        || window.is_minimized().unwrap_or(false)
                                });
                            let launched = installer["path"]
                                .as_str()
                                .ok_or_else(|| "无效安装包".to_owned())
                                .and_then(|path| spawn_windows_update(std::path::Path::new(path), &installer, launch_hidden));
                            match launched {
                                Ok(()) => {
                                    handle.exit(0);
                                    break;
                                }
                                Err(error) => {
                                    eprintln!("Windows 自动更新启动失败：{error}");
                                    update_schedule.record_auto_failure(&target_version, elapsed);
                                    if let Ok(resumed) = shared.lock().await.call("resumeTracing", &[]).await {
                                        sync_trace_tray(&handle, &resumed, false);
                                        let _ = handle.emit("pilot-state", resumed);
                                    }
                                }
                            }
                        }
                    }
                });
            }
            Ok(())
        })
        .on_menu_event(|app,event|{if std::env::args().any(|a|a=="--smoke"){eprintln!("native-menu {}",event.id.as_ref());}
 if event.id.as_ref()=="native-quit"{app.exit(0);}else if event.id.as_ref()=="licenses"{show_licenses(app);}})
        .manage(pilot.clone())
        .invoke_handler(tauri::generate_handler![pilot_rpc,pilot_tray,pilot_smoke_report,pilot_smoke_progress])
        .on_page_load(move |window,payload| {
            #[cfg(feature = "update-validation")]
            if window.label()=="main" && payload.event()==tauri::webview::PageLoadEvent::Finished && std::env::args().any(|a|a=="--smoke-update-restarted") {
                let script=crate::embedded_assets::smoke_script("macos-update-validation-smoke.js").replace("location.search.includes('updateRestarted=1')", "true");
                let _=window.eval(script);
            }
            #[cfg(target_os="windows")]
            if window.label()=="main" && payload.event()==tauri::webview::PageLoadEvent::Finished { windows_menus::sync_activity(window.app_handle()); windows_tray::preload(window.app_handle()); }
            if window.label() == "main" && payload.event() == tauri::webview::PageLoadEvent::Finished
                && !startup_reported.swap(true, std::sync::atomic::Ordering::Relaxed) {
                // Local durations only: no client paths, account data or request bodies.
                let report = json!({"version":env!("CARGO_PKG_VERSION"),"pid":std::process::id(),"openedAt":chrono::Utc::now().to_rfc3339(),"backendOpenMs":open_ms,"backendReadyMs":backend_ready_ms,"pageLoadMs":startup_clock.elapsed().as_millis()});
                let _ = std::fs::write(startup_report_root.join("startup-timings.json"), report.to_string());
            }
            if smoke && payload.event()==tauri::webview::PageLoadEvent::Finished
                && window.label() == "main" { let _=window.show(); let _=window.set_focus(); let script=if cfg!(feature="update-validation") && std::env::args().any(|arg|arg=="--smoke-nightly-update"){crate::embedded_assets::smoke_script("macos-nightly-validation-smoke.js")}else if cfg!(feature="update-validation") && std::env::args().any(|arg|arg=="--smoke-macos-update"){crate::embedded_assets::smoke_script("macos-update-validation-smoke.js")}else if std::env::args().any(|arg|arg=="--smoke-setup-update" || arg=="--smoke-setup-restart"){crate::embedded_assets::smoke_script("setup-smoke.js")}else if cfg!(windows) && std::env::args().any(|arg|arg=="--smoke-windows-ios"){crate::embedded_assets::smoke_script("windows-ios-workbench-smoke.js")}else if std::env::args().any(|arg|arg=="--smoke-reminders"){crate::embedded_assets::smoke_script("reminders-smoke.js")}else if std::env::args().any(|arg|arg=="--smoke-tray"){crate::embedded_assets::smoke_script("tray-smoke.js")}else if std::env::args().any(|arg|arg=="--smoke-performance"){crate::embedded_assets::smoke_script("performance-smoke.js")}else if std::env::args().any(|arg|arg=="--smoke-window-lifecycle"){crate::embedded_assets::smoke_script("window-lifecycle-smoke.js")}else if std::env::args().any(|arg|arg=="--smoke-theme"){crate::embedded_assets::smoke_script("theme-smoke.js")}else if let Some(script)=edition::smoke_script(){script}else if std::env::args().any(|arg|arg=="--smoke-application-reset"){crate::embedded_assets::smoke_script("application-reset-smoke.js")}else if argument("--smoke-renderer-restart").is_some(){crate::embedded_assets::smoke_script("renderer-restart-smoke.js")}else if std::env::args().any(|arg|arg=="--smoke-provider-switch"){crate::embedded_assets::smoke_script("provider-switch-native-smoke.js")}else if std::env::args().any(|arg|arg=="--smoke-routing"){crate::embedded_assets::smoke_script("subscription-routing-smoke.js")}else if std::env::args().any(|arg|arg=="--smoke-universal"){crate::embedded_assets::smoke_script("universal-native-smoke.js")}else{crate::embedded_assets::smoke_script("native-smoke.js")};let _=window.eval(script); }
        })
        .on_window_event(move |window,event| {
            #[cfg(target_os = "macos")]
            if window.label() == "main" {
                if let tauri::WindowEvent::ThemeChanged(theme) = event {
                    let _ = tint_main_titlebar(window, *theme);
                }
            }
            #[cfg(target_os="windows")]
            if window.label()==windows_tray::LABEL {
                // WebView2 can emit blur while focus moves between its child
                // controls. Top-level WM_ACTIVATE owns dismissal on Windows.
                if let tauri::WindowEvent::CloseRequested{api,..}=event {api.prevent_close();windows_tray::hide(window.app_handle());}
            }
            if let tauri::WindowEvent::CloseRequested{api,..}=event {
                if window.label()=="dashboard" {
                    // WKWebView may retain a closed page. Release its SSE slot
                    // before closing the window, independently of WebKit GC.
                    if let Some(viewer)=window.app_handle().get_webview_window("dashboard") {
                        let _=viewer.eval("window.__xwxTraceDispose?.()");
                    }
                }
                // Main-window Close is separate from explicit tray Exit.
                // Hiding a fullscreen dashboard leaves a blank macOS Space.
                if window.label()=="main" {
                    {api.prevent_close();let _=window.hide();}
                }
            }
            if let tauri::WindowEvent::Resized(_)=event {
                let _=window.emit("pilot-window",json!({"maximized":window.is_maximized().unwrap_or(false),"fullscreen":window.is_fullscreen().unwrap_or(false),"nativeFrame":cfg!(target_os="macos")}));
            }
            if window.label() == "main" {
                if let tauri::WindowEvent::Focused(true) = event {
                    let isolated = official_quota_notifications_suppressed();
                    if !isolated {
                        let app = window.app_handle().clone();
                        let shared = app.state::<Shared>().inner().clone();
                        trigger_official_quota_check(
                            app,
                            shared,
                            OFFICIAL_QUOTA_LIVE_THROTTLE_MS,
                            false,
                        );
                    }
                }
            }
        });
    let mut context = crate::app_context();
    if smoke {
        // Acceptance keeps running when the user focuses another app. This is
        // fixture-only; ordinary windows keep the system's power policy.
        context.config_mut().app.windows[0].background_throttling =
            Some(tauri::utils::config::BackgroundThrottlingPolicy::Disabled);
    }
    if argument("--pilot-root").is_some() {
        // Fixture roots must not inherit onboarding or other browser state from
        // an existing desktop session that shares the same test app identity.
        context.config_mut().app.windows[0].incognito = true;
        #[cfg(target_os = "windows")]
        {
            context.config_mut().app.windows[0].create = false;
        }
        if std::env::args().any(|a| a == "--pilot-webview-persistent") {
            if let Err(error) = isolated_webview::supported() {
                eprintln!("{error}");
                std::process::exit(2);
            }
            context.config_mut().app.windows[0].create = false;
        }
        if smoke && !preferences_smoke {
            context.config_mut().app.windows[0].url =
                tauri::WebviewUrl::App("index.html?tour=1".into());
        }
    }
    if std::env::args().any(|a| a == "--launch-hidden" || cfg!(windows) && a == "--hidden") {
        context.config_mut().app.windows[0].visible = false;
    }
    let app = builder
        .build(context)
        .expect("failed to build XwX Deck native host");
    let handle = app.handle().clone();
    let mut activation_requests = native_auth.activation_requests.clone();
    let native_auth_guard = std::sync::Mutex::new(Some(native_auth));
    tauri::async_runtime::spawn(async move {
        while activation_requests.changed().await.is_ok() {
            let _ = activation_requests.borrow_and_update();
            let app = handle.clone();
            let _ = handle.run_on_main_thread(move || show_main(&app));
        }
    });
    let exit_retry_pending = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    app.run(move |handle, event| match event {
        tauri::RunEvent::Ready if !smoke => {
            let _ = &legacy_conflict;
            #[cfg(target_os="macos")]
            if std::env::args().any(|a|a=="--smoke-update-restarted") && argument("--pilot-root").is_some() {
                let root=PathBuf::from(argument("--pilot-root").unwrap());
                let _=std::fs::write(root.join("macos-update-restarted.json"),serde_json::to_vec(&json!({"pid":std::process::id(),"version":macos_update::current_version(),"binary":std::env::current_exe().ok()})).unwrap());
            }
        }
        tauri::RunEvent::ExitRequested { api, .. } => {
            if std::env::args().any(|a| a == "--smoke") {
                eprintln!("native-exit-requested");
            }
            // Defer once for cleanup, then exit regardless of configuration errors.
            if !exit_retry_pending.swap(true, std::sync::atomic::Ordering::AcqRel) {
                api.prevent_exit();
                let shared = pilot.clone();
                let handle = handle.clone();
                tauri::async_runtime::spawn(async move {
                    let mut cleanup = tauri::async_runtime::spawn(async move { shared.lock().await.stop().await });
                    match tokio::time::timeout(std::time::Duration::from_secs(2), &mut cleanup).await {
                        Ok(Ok(Ok(()))) => {},
                        Ok(Ok(Err(error))) => eprintln!("退出时部分配置恢复未完成，恢复记录已保留：{error}"),
                        Ok(Err(error)) => eprintln!("退出清理任务未完成，恢复记录已保留：{error}"),
                        Err(_) => {
                            cleanup.abort();
                            eprintln!("退出清理尚未完成，按用户要求退出；恢复记录保留至下次启动处理");
                        }
                    }
                    handle.exit(0);
                });
            }
        }
        tauri::RunEvent::Exit => {
            if std::env::args().any(|a| a == "--smoke") { eprintln!("native-exit-release-start"); }
            edition::on_exit(handle);
            if let Ok(mut guard) = native_auth_guard.lock() {
                if let Some(service) = guard.take() {
                    if core::reset_committed() {
                        service.detach_for_reset();
                    } else {
                        drop(service);
                    }
                }
            }
            if let Ok(mut state) = pilot.try_lock() { state.release_lock(); }
            if std::env::args().any(|a| a == "--smoke") { eprintln!("native-exit-release-complete"); }
        }
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen { .. } => {
            if let Some(window) = handle.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
        }
        _ => {}
    });
}

#[cfg(test)]
mod cherry_studio_tests {
    use base64::Engine;
    #[test]
    fn provider_link_uses_escaped_standard_base64() {
        let link = super::cherry_studio_link("http://127.0.0.1:4100");
        let raw = link
            .strip_prefix("cherrystudio://providers/api-keys?v=1&data=")
            .unwrap();
        assert!(!raw.contains(['+', '/', '=']));
        let data = raw
            .replace("%2B", "+")
            .replace("%2F", "/")
            .replace("%3D", "=");
        let value: serde_json::Value = serde_json::from_slice(
            &base64::engine::general_purpose::STANDARD
                .decode(data)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            value["baseUrl"],
            "http://127.0.0.1:4100/clients/cherry-studio/v1"
        );
        assert_eq!(value["type"], "openai");
    }
}
