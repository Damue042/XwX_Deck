//! Direct in-process HeroSMS dispatcher (user-provided API key).
use serde_json::Value;
use std::sync::LazyLock;
use std::time::Duration;
use tauri_plugin_opener::OpenerExt;

static HTTP_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(10))
        .user_agent(concat!("XwX-Deck/", env!("CARGO_PKG_VERSION")))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
});

pub(crate) async fn call(
    app: &tauri::AppHandle,
    pilot: &crate::Shared,
    args: &[Value],
) -> Result<Value, String> {
    let action = args
        .first()
        .and_then(Value::as_str)
        .ok_or("缺少 HeroSMS 操作名称")?;
    let data = args.get(1).unwrap_or(&Value::Null);
    if action == "openDocs" {
        app.opener()
            .open_url("https://hero-sms.com/api-documentation", None::<&str>)
            .map_err(|_| "无法打开 HeroSMS 文档页面".to_string())?;
        return Ok(Value::Null);
    }
    let root = pilot.lock().await.data_root();
    xwx_herosms::engine::call_with_client(&HTTP_CLIENT, &root, action, data).await
}
