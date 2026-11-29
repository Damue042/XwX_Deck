//! Windows uses an application-rendered tray popup rather than a system menu.
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{Emitter, Manager, PhysicalPosition, PhysicalSize};

pub const LABEL: &str = "tray-menu";
const WIDTH: f64 = 212.0;
const HEIGHT: f64 = 100.0;
static READY: AtomicBool = AtomicBool::new(false);
static REQUESTED: AtomicBool = AtomicBool::new(false);
static ARMED: AtomicBool = AtomicBool::new(false);
/// Last state sent to the popup. Opening reads it without waiting for Pilot.
static LAST: std::sync::Mutex<Option<Value>> = std::sync::Mutex::new(None);

pub fn snapshot(state: &Value, pending: bool) -> Value {
    json!({
        "enabled": state["tracingEnabled"].as_bool().unwrap_or(false),
        "busy": pending || state["traceTransition"].as_str().is_some(),
        "theme": state["theme"].as_str().unwrap_or("day"),
        "language": state["language"].as_str().unwrap_or("zh-CN")
    })
}

pub fn sync(app: &tauri::AppHandle, state: &Value, pending: bool) {
    let next = snapshot(state, pending);
    if let Ok(mut last) = LAST.lock() {
        if last.as_ref() != Some(&next) {
            let _ = app.emit_to(LABEL, "pilot-tray-state", &next);
            *last = Some(next);
        }
    }
}

/// Fresh state when Pilot is free; the last synced state while an operation
/// holds it, so the menu never waits for that operation.
pub(crate) async fn current(app: &tauri::AppHandle) -> Value {
    let shared = app.state::<crate::Shared>().inner().clone();
    let fresh = shared.try_lock().ok().map(|pilot| pilot.state());
    if let Some(state) = fresh {
        return snapshot(&state, false);
    }
    if let Some(last) = LAST.lock().ok().and_then(|last| last.clone()) {
        return last;
    }
    let state = shared.lock().await.state();
    snapshot(&state, false)
}

pub fn hide(app: &tauri::AppHandle) {
    cancel_requested();
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.hide();
    }
}

pub(crate) fn cancel_requested() {
    ARMED.store(false, Ordering::Release);
    REQUESTED.store(false, Ordering::Release);
}

pub(crate) fn arm() {
    ARMED.store(REQUESTED.load(Ordering::Acquire), Ordering::Release);
}

pub(crate) fn deactivated() -> bool {
    if !ARMED.swap(false, Ordering::AcqRel) {
        return false;
    }
    cancel_requested();
    true
}

pub(crate) fn armed() -> bool {
    ARMED.load(Ordering::Acquire)
}

fn focus(window: &tauri::WebviewWindow) -> Result<(), String> {
    crate::windows_menus::focus(window)
}

pub fn ready(app: &tauri::AppHandle) -> Result<(), String> {
    READY.store(true, Ordering::Release);
    if REQUESTED.load(Ordering::Acquire) {
        if let Some(window) = app.get_webview_window(LABEL) {
            window.show().map_err(|e| e.to_string())?;
            focus(&window)?;
        }
    }
    Ok(())
}

/// WebView2 can update while the app is running. A window created later with
/// a new environment may then fail with RPC_E_DISCONNECTED, so later windows
/// reuse the environment of the running main window.
pub(crate) fn main_environment(
    app: &tauri::AppHandle,
) -> Option<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment> {
    struct Environment(webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment);
    // The environment is only handed back to Tauri, which creates the
    // window on the UI thread that owns it.
    unsafe impl Send for Environment {}
    // A persistent isolated main window uses another data folder.
    if std::env::args().any(|arg| arg == "--pilot-webview-persistent") {
        return None;
    }
    let main = app.get_webview_window("main")?;
    let (sender, receiver) = std::sync::mpsc::channel();
    main.with_webview(move |webview| {
        let _ = sender.send(Environment(webview.environment()));
    })
    .ok()?;
    receiver
        .recv_timeout(std::time::Duration::from_secs(2))
        .ok()
        .map(|environment| environment.0)
}

fn bounds(
    point: [f64; 2],
    area: [f64; 4],
    scale: f64,
) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let margin = 4.0 * scale;
    let width = (WIDTH * scale).min((area[2] - margin * 2.0).max(1.0));
    let height = (HEIGHT * scale).min((area[3] - margin * 2.0).max(1.0));
    let x = point[0].clamp(
        area[0] + margin,
        (area[0] + area[2] - width - margin).max(area[0] + margin),
    );
    let y = (point[1] - height - margin).clamp(
        area[1] + margin,
        (area[1] + area[3] - height - margin).max(area[1] + margin),
    );
    (
        PhysicalPosition::new(x.round() as i32, y.round() as i32),
        PhysicalSize::new(width.round() as u32, height.round() as u32),
    )
}

pub fn show(
    app: &tauri::AppHandle,
    point: PhysicalPosition<f64>,
    tray_state: &Value,
) -> Result<(), String> {
    ARMED.store(false, Ordering::Release);
    let monitor = app
        .monitor_from_point(point.x, point.y)
        .map_err(|e| e.to_string())?
        .or(app.primary_monitor().map_err(|e| e.to_string())?)
        .ok_or("无法确定托盘所在显示器")?;
    let area = monitor.work_area();
    let (position, size) = bounds(
        [point.x, point.y],
        [
            f64::from(area.position.x),
            f64::from(area.position.y),
            f64::from(area.size.width),
            f64::from(area.size.height),
        ],
        monitor.scale_factor(),
    );
    let window = window(app, tray_state)?;
    window.set_position(position).map_err(|e| e.to_string())?;
    window.set_size(size).map_err(|e| e.to_string())?;
    window
        .emit("pilot-tray-state", tray_state)
        .map_err(|e| e.to_string())?;
    REQUESTED.store(true, Ordering::Release);
    if READY.load(Ordering::Acquire) {
        window.show().map_err(|e| e.to_string())?;
        focus(&window)?;
    }
    Ok(())
}

/// Returns the hidden popup window, creating it on first use.
fn window(app: &tauri::AppHandle, tray_state: &Value) -> Result<tauri::WebviewWindow, String> {
    if let Some(window) = app.get_webview_window(LABEL) {
        return Ok(window);
    }
    let builder =
        tauri::WebviewWindowBuilder::new(app, LABEL, tauri::WebviewUrl::App("tray.html".into()))
            .title("XwX Deck 托盘菜单")
            .inner_size(WIDTH, HEIGHT)
            .decorations(false)
            .resizable(false)
            .maximizable(false)
            .minimizable(false)
            .closable(false)
            .transparent(true)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .visible(false)
            .focused(false)
            .theme(crate::window_theme(
                tray_state["theme"].as_str().unwrap_or("day"),
            ));
    let builder = if let Some(root) = crate::argument("--pilot-root") {
        builder
            .incognito(true)
            .data_directory(crate::isolated_webview::directory(
                std::path::Path::new(&root),
                "tray-webview",
            )?)
    } else {
        builder
    };
    let builder = match main_environment(app) {
        Some(environment) => builder.with_environment(environment),
        None => builder,
    };
    builder.build().map_err(|e| e.to_string())
}

/// Creating the WebView takes most of the first right-click. Do it in the
/// background after the manager has loaded, keeping the window hidden.
pub fn preload(app: &tauri::AppHandle) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        let state = current(&handle).await;
        let target = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            // A failure here is retried by the next right-click, which reports it.
            let _ = window(&target, &state);
        });
    });
}

pub fn open(app: &tauri::AppHandle, point: PhysicalPosition<f64>) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = current(&handle).await;
        let target = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            if let Err(error) = show(&target, point, &state) {
                crate::show_main(&target);
                let _ = target.emit(
                    "pilot-notice",
                    json!({"message":"托盘菜单无法打开", "type":"error", "description":error}),
                );
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dismissal_waits_for_focus_transfer_and_cancelled_open_cannot_rearm() {
        REQUESTED.store(true, Ordering::Release);
        ARMED.store(false, Ordering::Release);
        assert!(!deactivated());
        assert!(REQUESTED.load(Ordering::Acquire));
        arm();
        assert!(deactivated());
        assert!(!REQUESTED.load(Ordering::Acquire));
        arm();
        assert!(!armed());
        assert!(!deactivated());
    }
    #[test]
    fn popup_opens_to_the_right_when_space_is_available() {
        for scale in [1.0, 1.25, 1.5, 2.0, 3.5] {
            for (point, area) in [
                ([700.0, 1000.0], [0.0, 0.0, 1920.0, 1040.0]),
                ([-1200.0, 1000.0], [-1920.0, 0.0, 1920.0, 1040.0]),
            ] {
                let (position, _) = bounds(point, area, scale);
                assert_eq!(f64::from(position.x), point[0]);
            }
        }
    }
    #[test]
    fn popup_stays_inside_scaled_work_area() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 3.0, 3.5] {
            let (position, size) = bounds([3830.0, 2150.0], [0.0, 0.0, 3840.0, 2000.0], scale);
            assert_eq!(size.width, (WIDTH * scale) as u32);
            assert!(position.x >= 0 && position.y >= 0);
            assert!(position.x + size.width as i32 <= 3840);
            assert!(position.y + size.height as i32 <= 2000);
        }
    }
    #[test]
    fn popup_handles_negative_monitor_origin_and_top_taskbar() {
        let (position, size) = bounds([-1920.0, -40.0], [-1920.0, 0.0, 1920.0, 1080.0], 1.5);
        assert!(position.x >= -1920 && position.y >= 0);
        assert!(position.x + size.width as i32 <= 0);
    }
    #[test]
    fn tray_snapshot_contains_no_configuration_or_credentials() {
        let state = json!({"tracingEnabled":true,"traceTransition":"stopping","theme":"night","language":"en","connections":[{"bearerToken":"synthetic-private"}]});
        let public = snapshot(&state, false);
        assert_eq!(
            public,
            json!({"enabled":true,"busy":true,"theme":"night","language":"en"})
        );
        assert!(!public.to_string().contains("synthetic-private"));
    }
}
