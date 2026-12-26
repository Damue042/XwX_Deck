#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

fn make_context() -> tauri::Context {
    tauri::generate_context!()
}

fn main() {
    xwxdeck_native::run(make_context);
}
