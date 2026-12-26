extern crate self as xwx_device;
pub mod cli;
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{Client, Method, Url};
use serde_json::{json, Value};
use std::{error::Error, fs, path::Path, time::Duration};
pub type Result<T> = std::result::Result<T, Box<dyn Error>>;
pub mod activity;
#[cfg(any(target_os = "macos", windows))]
pub(crate) mod android;
#[cfg(any(target_os = "macos", windows))]
pub(crate) mod android_mcp;
#[cfg(any(target_os = "macos", windows))]
pub mod console_daemon;
#[cfg(any(target_os = "macos", windows))]
pub(crate) mod device_activity;
#[cfg(any(target_os = "macos", windows))]
pub(crate) mod harmony;
#[cfg(any(target_os = "macos", windows))]
pub(crate) mod harmony_hdc;
#[cfg(any(target_os = "macos", windows))]
pub(crate) mod harmony_mcp;
#[cfg(windows)]
pub mod ios_core;
#[cfg(windows)]
mod ios_core_mcp;
#[cfg(any(windows, target_os = "macos"))]
pub mod ios_legacy;
#[cfg(any(target_os = "macos", windows))]
pub(crate) mod ios_signing;
pub mod mcp;
#[cfg(target_os = "macos")]
pub mod usb_pair;
pub struct Server {
    client: Client,
    url: Url,
}
impl Server {
    pub async fn request(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        let mut request = self.client.request(method, self.url.join(path)?);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await?;
        let status = response.status();
        let result: Value = response.json().await?;
        let value = &result["value"];
        if !status.is_success() || value.get("error").is_some() {
            return Err(format!("Driver {status}: {}", value["message"]).into());
        }
        Ok(value.clone())
    }
    pub async fn session(
        &self,
        id: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let id = id.strip_prefix("android-").unwrap_or(id);
        identifier(id)?;
        self.request(method, &format!("session/{id}{path}"), body)
            .await
    }
    pub async fn screenshot(&self, id: &str) -> Result<Vec<u8>> {
        let value = self.session(id, Method::GET, "/screenshot", None).await?;
        let bytes = STANDARD.decode(value.as_str().ok_or("Missing screenshot")?)?;
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err("Invalid PNG".into());
        }
        Ok(bytes)
    }
    pub async fn recorded_action(&self, id: &str, step: &[String]) -> Result<Value> {
        use std::io::Write;
        let mut journal = if let Some(path) = std::env::var_os("XWX_DEVICE_RECORD") {
            let mut options = fs::OpenOptions::new();
            options.create(true).append(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            Some(options.open(Path::new(&path))?)
        } else {
            None
        };
        let result = self.action(id, step).await?;
        if let Some(file) = journal.as_mut() {
            writeln!(file, "{}", serde_json::to_string(step)?)
                .map_err(|e| format!("Operation completed, recording failed: {e}"))?;
        }
        Ok(result)
    }
    pub async fn action(&self, id: &str, args: &[String]) -> Result<Value> {
        if let [op, x, y, count] = args {
            if op == "multiTap" {
                let count: u32 = count.parse()?;
                if !(2..=12).contains(&count) {
                    return Err("连点须为 2 到 12 次".into());
                }
                let mut events = vec![
                    json!({"type":"pointerMove","duration":0,"x":coordinate(x)?,"y":coordinate(y)?}),
                ];
                for _ in 0..count {
                    events.extend([
                        json!({"type":"pointerDown","button":0}),
                        json!({"type":"pause","duration":45}),
                        json!({"type":"pointerUp","button":0}),
                        json!({"type":"pause","duration":80}),
                    ]);
                }
                return self.session(id,Method::POST,"/actions",Some(json!({"actions":[{"type":"pointer","id":"finger","parameters":{"pointerType":"touch"},"actions":events}]}))).await;
            }
        }
        if id.starts_with("android-")
            && matches!(args.first().map(String::as_str), Some("tap" | "swipe"))
        {
            let (x, y, end) = match args {
                [op, x, y] if op == "tap" => (x, y, None),
                [op, x, y, ex, ey] if op == "swipe" => (x, y, Some((ex, ey))),
                _ => return Err("Invalid gesture coordinates".into()),
            };
            let mut events = vec![
                json!({"type":"pointerMove","duration":0,"x":coordinate(x)?,"y":coordinate(y)?}),
                json!({"type":"pointerDown","button":0}),
            ];
            if let Some((ex, ey)) = end {
                events.push(json!({"type":"pointerMove","duration":400,"x":coordinate(ex)?,"y":coordinate(ey)?}));
            }
            events.push(json!({"type":"pointerUp","button":0}));
            let body = json!({"actions":[{"type":"pointer","id":"finger","parameters":{"pointerType":"touch"},"actions":events}]});
            return self.session(id, Method::POST, "/actions", Some(body)).await;
        }
        let (script, params) = match args {
            [op, x, y] if op == "tap" => (
                "mobile: tap",
                json!({"x":coordinate(x)?,"y":coordinate(y)?}),
            ),
            [op, x, y, end_x, end_y] if op == "swipe" => (
                "mobile: dragFromToForDuration",
                json!({"fromX":coordinate(x)?,"fromY":coordinate(y)?,"toX":coordinate(end_x)?,"toY":coordinate(end_y)?,"duration":0.4}),
            ),
            [op, text] if op == "input" => {
                let focused = self
                    .session(id, Method::GET, "/element/active", None)
                    .await?;
                let element = focused["element-6066-11e4-a52e-4f735466cecf"]
                    .as_str()
                    .ok_or("No focused element")?;
                identifier(element)?;
                return self
                    .session(
                        id,
                        Method::POST,
                        &format!("/element/{element}/value"),
                        Some(json!({"text":text})),
                    )
                    .await;
            }
            _ => return Err("Expected tap, swipe or input".into()),
        };
        self.session(
            id,
            Method::POST,
            "/execute/sync",
            Some(json!({"script":script,"args":[params]})),
        )
        .await
    }
}
pub fn coordinate(s: &str) -> Result<u32> {
    Ok(s.parse()?)
}
pub fn identifier(s: &str) -> Result<()> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err("Invalid driver identifier".into());
    }
    Ok(())
}
impl Server {
    pub fn local() -> Result<Self> {
        let mut url = Url::parse(
            &std::env::var("XWX_DEVICE_SERVER").unwrap_or_else(|_| "http://127.0.0.1:4723".into()),
        )?;
        if !matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
            || url.scheme() != "http"
        {
            return Err("Expected local HTTP driver".into());
        }
        if !url.path().ends_with('/') {
            url.set_path(&format!("{}/", url.path()))
        }
        Ok(Server {
            client: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(150))
                .build()?,
            url,
        })
    }
    pub async fn open(&self, caps: Value) -> Result<String> {
        let value = self
            .request(
                Method::POST,
                "session",
                Some(json!({"capabilities":{"alwaysMatch":caps}})),
            )
            .await?;
        Ok(value["sessionId"]
            .as_str()
            .ok_or("Driver omitted session ID")?
            .into())
    }
}

#[cfg(target_os = "macos")]
pub mod helper_usage;
#[cfg(target_os = "macos")]
pub mod ios_control;
#[cfg(target_os = "macos")]
pub mod ios_tools;
#[cfg(target_os = "macos")]
pub mod ios_wifi;
