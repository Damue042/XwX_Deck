//! Feishu OAuth PKCE authentication and encrypted local token cache.
use super::parsing::parse_query_params;
use axum::{http::Uri, response::Html, routing::get, Router};
#[cfg(target_os = "windows")]
use base64::engine::general_purpose::STANDARD;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Notify};

pub const AUTHORIZE_URL: &str = "https://accounts.feishu.cn/open-apis/authen/v1/authorize";
pub const TOKEN_URL: &str = "https://open.feishu.cn/open-apis/authen/v2/oauth/token";
pub const USER_INFO_URL: &str = "https://open.feishu.cn/open-apis/authen/v1/user_info";
pub const REDIRECT_HOST: &str = "127.0.0.1";
pub const REDIRECT_PORT_CANDIDATES: [u16; 2] = [8765, 39131];

const STANDALONE_ENC_PREFIX: &str = "DPAPI_v1:";

pub const DEFAULT_SCOPES: &[&str] = &[
    "offline_access",
    "wiki:wiki",
    "docx:document:readonly",
    "drive:drive",
    "drive:file:download",
    "drive:export:readonly",
    "docs:document.media:download",
    "docs:document:export",
    "sheets:spreadsheet",
    "bitable:app:readonly",
    "board:whiteboard:node:read",
    "contact:user.base:readonly",
];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FeishuConfig {
    pub version: u32,
    pub app_id: String,
    pub app_secret: String,
    pub output_dir: String,
    /// External body-link recursion depth (`0` = do not crawl external links outside the root wiki tree, `-1` = unlimited).
    pub max_depth: i32,
    /// Export the root wiki node's left-sidebar subtree (`wiki/v2/spaces/{space_id}/nodes`), decoupled from `max_depth`.
    pub include_wiki_children: bool,
    pub compact_sheet: bool,
    pub compact_whiteboard: bool,
    /// "none" | "whiteboards" | "all"
    pub vlm_mode: String,
}

impl FeishuConfig {
    pub fn default_config() -> Self {
        Self {
            version: 3,
            app_id: String::new(),
            app_secret: String::new(),
            output_dir: String::new(),
            max_depth: 3,
            include_wiki_children: true,
            compact_sheet: true,
            compact_whiteboard: true,
            vlm_mode: "none".to_owned(),
        }
    }

    pub fn normalized(mut self) -> Self {
        if self.version < 3 {
            self.version = 3;
            self.max_depth = 3;
            self.include_wiki_children = true;
            self.compact_sheet = true;
            self.compact_whiteboard = true;
            if !matches!(self.vlm_mode.as_str(), "none" | "whiteboards" | "all") {
                self.vlm_mode = "none".to_owned();
            }
        }
        self.app_id = self.app_id.trim().to_owned();
        self.app_secret = self.app_secret.trim().to_owned();
        self.output_dir = self.output_dir.trim().to_owned();
        if self.max_depth < -1 {
            self.max_depth = -1;
        }
        if !matches!(self.vlm_mode.as_str(), "none" | "whiteboards" | "all") {
            self.vlm_mode = "none".to_owned();
        }
        self
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CachedTokenEntry {
    pub access_token: String,
    pub expire: f64,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default)]
    pub refresh_expire: f64,
    #[serde(default)]
    pub user_name: String,
    #[serde(default)]
    pub open_id: String,
}

impl CachedTokenEntry {
    pub fn is_access_valid(&self) -> bool {
        !self.access_token.is_empty() && now_secs() < self.expire
    }

    pub fn can_refresh(&self) -> bool {
        !self.refresh_token.is_empty() && now_secs() < self.refresh_expire
    }
}

#[derive(Clone, Debug)]
pub struct ResolvedCredentials {
    pub app_id: String,
    pub app_secret: String,
    pub scopes: Vec<String>,
    pub use_standalone_cache: bool,
    pub source_label: &'static str,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub authorized: bool,
    pub can_refresh: bool,
    pub user_name: String,
    pub open_id: String,
    pub app_id: String,
    pub credential_source: String,
    pub expires_at: Option<i64>,
    pub error: Option<String>,
}

pub fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn config_path(data_root: &Path) -> PathBuf {
    data_root.join("feishu-export-config.json")
}

pub fn load_config(data_root: &Path) -> FeishuConfig {
    let path = config_path(data_root);
    let Ok(raw) = fs::read_to_string(&path) else {
        return FeishuConfig::default_config();
    };
    serde_json::from_str::<FeishuConfig>(&raw)
        .map(FeishuConfig::normalized)
        .unwrap_or_else(|_| FeishuConfig::default_config())
}

pub fn save_config(data_root: &Path, cfg: &FeishuConfig) -> Result<(), String> {
    let path = config_path(data_root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建配置目录：{e}"))?;
    }
    let normalized = cfg.clone().normalized();
    let json_text =
        serde_json::to_string_pretty(&normalized).map_err(|e| format!("无法序列化配置：{e}"))?;
    atomic_write_private(&path, json_text.as_bytes())
}

pub fn standalone_token_file() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata)
                .join("lark_oauth_standalone")
                .join("auth.json");
        }
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".config")
        .join("lark_oauth_standalone")
        .join("auth.json")
}

pub fn legacy_token_file() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".lark_sdk").join("auth.json")
}

pub async fn resolve_credentials(
    _http: &reqwest::Client,
    explicit_id: Option<&str>,
    explicit_secret: Option<&str>,
    saved_cfg: Option<&FeishuConfig>,
) -> Result<ResolvedCredentials, String> {
    let pick = |explicit: Option<&str>, cfg_val: Option<&str>, env_name: &str| -> String {
        if let Some(v) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
            return v.to_owned();
        }
        if let Some(v) = cfg_val.map(str::trim).filter(|s| !s.is_empty()) {
            return v.to_owned();
        }
        std::env::var(env_name)
            .ok()
            .map(|s| s.trim().to_owned())
            .unwrap_or_default()
    };

    let app_id = pick(
        explicit_id,
        saved_cfg.map(|c| c.app_id.as_str()),
        "LARK_APP_ID",
    );
    let app_secret = pick(
        explicit_secret,
        saved_cfg.map(|c| c.app_secret.as_str()),
        "LARK_APP_SECRET",
    );

    if !app_id.is_empty() && !app_secret.is_empty() {
        return Ok(ResolvedCredentials {
            app_id,
            app_secret,
            scopes: DEFAULT_SCOPES.iter().map(|s| (*s).to_owned()).collect(),
            use_standalone_cache: true,
            source_label: "custom",
        });
    }
    if !app_id.is_empty() || !app_secret.is_empty() {
        return Err("飞书应用凭证不完整：请同时填写 App ID 与 App Secret。".into());
    }

    Err(
        "请先在飞书导出设置中填写您的飞书自建应用 App ID 与 App Secret（或配置环境变量 LARK_APP_ID / LARK_APP_SECRET）。"
            .into(),
    )
}

pub fn load_cached_token(app_id: &str, prefer_standalone: bool) -> Option<CachedTokenEntry> {
    if prefer_standalone {
        if let Some(entry) = load_standalone_tokens().remove(app_id) {
            if !entry.access_token.is_empty() {
                return Some(entry);
            }
        }
    }
    load_legacy_tokens()
        .remove(app_id)
        .filter(|e| !e.access_token.is_empty())
}

pub fn save_cached_token(
    app_id: &str,
    entry: &CachedTokenEntry,
    use_standalone: bool,
) -> Result<(), String> {
    if use_standalone {
        save_standalone_token_entry(app_id, entry)
    } else {
        let mut all = load_legacy_tokens();
        all.insert(app_id.to_owned(), entry.clone());
        let path = legacy_token_file();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("无法创建缓存目录：{e}"))?;
        }
        let body = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
        atomic_write_private(&path, body.as_bytes())
    }
}

pub fn clear_cached_token(app_id: &str, use_standalone: bool) -> Result<(), String> {
    if use_standalone {
        let mut all = load_standalone_tokens();
        if all.remove(app_id).is_some() {
            write_standalone_tokens(&all)?;
        }
    } else {
        let mut all = load_legacy_tokens();
        if all.remove(app_id).is_some() {
            let path = legacy_token_file();
            let body = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
            atomic_write_private(&path, body.as_bytes())?;
        }
    }
    Ok(())
}

fn load_standalone_tokens() -> HashMap<String, CachedTokenEntry> {
    let path = standalone_token_file();
    let Ok(raw) = fs::read_to_string(&path) else {
        return HashMap::new();
    };
    let decoded = if raw.starts_with(STANDALONE_ENC_PREFIX) {
        match dpapi_decrypt(&raw) {
            Ok(plain) => plain,
            Err(_) => return HashMap::new(),
        }
    } else {
        raw
    };
    serde_json::from_str::<HashMap<String, CachedTokenEntry>>(&decoded).unwrap_or_default()
}

fn save_standalone_token_entry(app_id: &str, entry: &CachedTokenEntry) -> Result<(), String> {
    let mut all = load_standalone_tokens();
    let prev = all.get(app_id).cloned();
    let mut merged = entry.clone();
    if merged.user_name.is_empty() {
        if let Some(p) = &prev {
            merged.user_name = p.user_name.clone();
        }
    }
    if merged.open_id.is_empty() {
        if let Some(p) = &prev {
            merged.open_id = p.open_id.clone();
        }
    }
    all.insert(app_id.to_owned(), merged);
    write_standalone_tokens(&all)
}

fn write_standalone_tokens(all: &HashMap<String, CachedTokenEntry>) -> Result<(), String> {
    let path = standalone_token_file();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建飞书缓存目录：{e}"))?;
    }
    let plain = serde_json::to_string_pretty(all).map_err(|e| e.to_string())?;
    let body = dpapi_encrypt(&plain);
    #[cfg(target_os = "windows")]
    if path.exists() {
        win_dpapi::set_hidden(&path, false);
    }
    atomic_write_private(&path, body.as_bytes())?;
    #[cfg(target_os = "windows")]
    win_dpapi::set_hidden(&path, true);
    Ok(())
}

fn load_legacy_tokens() -> HashMap<String, CachedTokenEntry> {
    let path = legacy_token_file();
    let Ok(raw) = fs::read_to_string(&path) else {
        return HashMap::new();
    };
    serde_json::from_str::<HashMap<String, CachedTokenEntry>>(&raw).unwrap_or_default()
}

fn atomic_write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("无效文件路径")?;
    fs::create_dir_all(parent).map_err(|e| format!("无法创建目录：{e}"))?;
    let mut tmp =
        tempfile::NamedTempFile::new_in(parent).map_err(|e| format!("创建临时文件失败：{e}"))?;
    use std::io::Write;
    tmp.write_all(bytes)
        .map_err(|e| format!("写入文件失败：{e}"))?;
    tmp.as_file()
        .sync_all()
        .map_err(|e| format!("刷新文件失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o600));
    }
    tmp.persist(path)
        .map_err(|e| format!("替换目标文件失败：{}", e.error))?;
    Ok(())
}

pub async fn refresh_user_token(
    http: &reqwest::Client,
    creds: &ResolvedCredentials,
    refresh_token: &str,
) -> Result<CachedTokenEntry, String> {
    let resp = http
        .post(TOKEN_URL)
        .timeout(Duration::from_secs(30))
        .json(&json!({
            "grant_type": "refresh_token",
            "client_id": creds.app_id,
            "client_secret": creds.app_secret,
            "refresh_token": refresh_token,
        }))
        .send()
        .await
        .map_err(|e| format!("刷新飞书 Token 网络失败：{e}"))?;
    let data: Value = resp
        .json()
        .await
        .map_err(|e| format!("刷新飞书 Token 响应解析失败：{e}"))?;
    let token = parse_token_payload(&data)?;
    let (user_name, open_id) = fetch_user_info(http, &token.access_token).await;
    let mut entry = token;
    entry.user_name = user_name;
    entry.open_id = open_id;
    let _ = save_cached_token(&creds.app_id, &entry, creds.use_standalone_cache);
    Ok(entry)
}

pub async fn fetch_user_info(http: &reqwest::Client, access_token: &str) -> (String, String) {
    let Ok(resp) = http
        .get(USER_INFO_URL)
        .timeout(Duration::from_secs(15))
        .bearer_auth(access_token)
        .send()
        .await
    else {
        return (String::new(), String::new());
    };
    let Ok(payload) = resp.json::<Value>().await else {
        return (String::new(), String::new());
    };
    if payload["code"].as_i64() != Some(0) {
        return (String::new(), String::new());
    }
    let name = payload["data"]["name"].as_str().unwrap_or("").to_owned();
    let open_id = payload["data"]["open_id"].as_str().unwrap_or("").to_owned();
    (name, open_id)
}

fn parse_token_payload(data: &Value) -> Result<CachedTokenEntry, String> {
    if let Some(code) = data["code"].as_i64() {
        if code != 0 {
            let msg = data["error_description"]
                .as_str()
                .or_else(|| data["msg"].as_str())
                .or_else(|| data["error"].as_str())
                .unwrap_or("OAuth 返回错误");
            return Err(format!("飞书 OAuth 错误（code={code}）：{msg}"));
        }
    }
    let access_token = data["access_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            let desc = data["error_description"]
                .as_str()
                .or_else(|| data["error"].as_str())
                .unwrap_or("未返回 access_token");
            format!("飞书授权失败：{desc}")
        })?
        .to_owned();
    let now = now_secs();
    let expires_in = data["expires_in"].as_f64().unwrap_or(7200.0);
    let refresh_token = data["refresh_token"].as_str().unwrap_or("").to_owned();
    let refresh_expires_in = data["refresh_token_expires_in"]
        .as_f64()
        .unwrap_or(86400.0 * 30.0);
    Ok(CachedTokenEntry {
        access_token,
        expire: now + expires_in - 300.0,
        refresh_token,
        refresh_expire: now + refresh_expires_in - 300.0,
        user_name: String::new(),
        open_id: String::new(),
    })
}

fn random_urlsafe(byte_len: usize) -> Result<String, String> {
    let mut buf = vec![0u8; byte_len];
    getrandom::fill(&mut buf).map_err(|e| format!("无法生成随机数：{e}"))?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

fn encode_query(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", url_encode(k), url_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Interactive browser OAuth with PKCE + CSRF state, cancel-aware.
pub async fn authorize_interactive<F>(
    http: &reqwest::Client,
    creds: &ResolvedCredentials,
    open_browser: F,
    cancel: Arc<Notify>,
    timeout_secs: u64,
) -> Result<CachedTokenEntry, String>
where
    F: FnOnce(&str) -> Result<(), String>,
{
    let verifier = random_urlsafe(48)?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let expected_state = random_urlsafe(24)?;

    let mut listener_and_port = None;
    for port in REDIRECT_PORT_CANDIDATES {
        if let Ok(listener) = TcpListener::bind((REDIRECT_HOST, port)).await {
            listener_and_port = Some((listener, port));
            break;
        }
    }
    let (listener, port) = listener_and_port.ok_or_else(|| {
        format!(
            "无法监听本地飞书授权回调端口 {:?}，请关闭占用端口的程序后重试。",
            REDIRECT_PORT_CANDIDATES
        )
    })?;
    let redirect_uri = format!("http://{REDIRECT_HOST}:{port}/callback");
    let scope_str = creds.scopes.join(" ");
    let auth_url = format!(
        "{AUTHORIZE_URL}?{}",
        encode_query(&[
            ("client_id", &creds.app_id),
            ("redirect_uri", &redirect_uri),
            ("response_type", "code"),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("scope", &scope_str),
            ("state", &expected_state),
        ])
    );

    let (tx, rx) = oneshot::channel::<Result<(String, Option<String>), String>>();
    let tx_slot = Arc::new(Mutex::new(Some(tx)));
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

    let handler_slot = tx_slot.clone();
    let app = Router::new().route(
        "/callback",
        get(move |uri: Uri| {
            let slot = handler_slot.clone();
            async move {
                let raw_uri = uri.to_string();
                let params = parse_query_params(&raw_uri);
                let code = params.get("code").cloned().filter(|s| !s.is_empty());
                let state = params.get("state").cloned().filter(|s| !s.is_empty());
                let error = params.get("error").cloned().filter(|s| !s.is_empty());
                let error_description = params.get("error_description").cloned().unwrap_or_default();
                let ok = code.is_some() && error.is_none();
                if let Ok(mut guard) = slot.lock() {
                    if let Some(sender) = guard.take() {
                        if let Some(err) = error {
                            let _ = sender.send(Err(format!("飞书授权被拒绝：{err} {error_description}")));
                        } else if let Some(c) = code {
                            let _ = sender.send(Ok((c, state)));
                        } else {
                            let _ = sender.send(Err("飞书回调未返回授权码".into()));
                        }
                    }
                }
                if ok {
                    Html(
                        "<html><body style='font-family:sans-serif;text-align:center;padding:48px;'>\
                         <h2 style='color:#16a34a;'>飞书授权成功，可以关闭此页面并返回 XwX Deck。</h2>\
                         </body></html>",
                    )
                } else {
                    Html(
                        "<html><body style='font-family:sans-serif;text-align:center;padding:48px;'>\
                         <h2 style='color:#dc2626;'>飞书授权未完成，请返回 XwX Deck 查看提示。</h2>\
                         </body></html>",
                    )
                }
            }
        }),
    );

    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await;
    });

    if let Err(err) = open_browser(&auth_url) {
        let _ = shutdown_tx.send(());
        let _ = server.await;
        return Err(format!("无法打开浏览器进行飞书授权：{err}"));
    }

    let callback_result = tokio::select! {
        res = rx => match res {
            Ok(inner) => inner,
            Err(_) => Err("本地授权回调服务异常退出".into()),
        },
        _ = cancel.notified() => Err("已取消飞书授权".into()),
        _ = tokio::time::sleep(Duration::from_secs(timeout_secs)) => {
            Err("飞书授权等待超时，请重试并在浏览器中点击确认授权".into())
        }
    };

    let _ = shutdown_tx.send(());
    let _ = tokio::time::timeout(Duration::from_secs(2), server).await;

    let (code, received_state) = callback_result?;
    if received_state.as_deref() != Some(expected_state.as_str()) {
        return Err("飞书授权回调 state 校验失败，请重新授权".into());
    }

    let resp = http
        .post(TOKEN_URL)
        .timeout(Duration::from_secs(30))
        .json(&json!({
            "grant_type": "authorization_code",
            "client_id": creds.app_id,
            "client_secret": creds.app_secret,
            "code": code,
            "redirect_uri": redirect_uri,
            "code_verifier": verifier,
        }))
        .send()
        .await
        .map_err(|e| format!("换取飞书访问令牌失败：{e}"))?;
    let data: Value = resp
        .json()
        .await
        .map_err(|e| format!("解析飞书令牌响应失败：{e}"))?;
    let mut entry = parse_token_payload(&data)?;
    let (user_name, open_id) = fetch_user_info(http, &entry.access_token).await;
    entry.user_name = user_name;
    entry.open_id = open_id;
    save_cached_token(&creds.app_id, &entry, creds.use_standalone_cache)?;
    Ok(entry)
}

/// Inspect auth status without launching a browser.
pub async fn inspect_status(
    http: &reqwest::Client,
    saved_cfg: Option<&FeishuConfig>,
) -> AuthStatus {
    let creds = match resolve_credentials(http, None, None, saved_cfg).await {
        Ok(c) => c,
        Err(err) => {
            return AuthStatus {
                authorized: false,
                can_refresh: false,
                user_name: String::new(),
                open_id: String::new(),
                app_id: saved_cfg.map(|c| c.app_id.clone()).unwrap_or_default(),
                credential_source: "unavailable".into(),
                expires_at: None,
                error: Some(err),
            };
        }
    };
    if let Some(entry) = load_cached_token(&creds.app_id, creds.use_standalone_cache) {
        let authorized = entry.is_access_valid() || entry.can_refresh();
        return AuthStatus {
            authorized,
            can_refresh: entry.can_refresh(),
            user_name: entry.user_name,
            open_id: entry.open_id,
            app_id: creds.app_id,
            credential_source: creds.source_label.into(),
            expires_at: Some(entry.expire as i64),
            error: None,
        };
    }
    AuthStatus {
        authorized: false,
        can_refresh: false,
        user_name: String::new(),
        open_id: String::new(),
        app_id: creds.app_id,
        credential_source: creds.source_label.into(),
        expires_at: None,
        error: None,
    }
}

/// Ensure a valid token exists (from cache, refresh, or interactive browser OAuth).
pub async fn load_valid_token_silent(
    http: &reqwest::Client,
    creds: &ResolvedCredentials,
) -> Option<CachedTokenEntry> {
    let entry = load_cached_token(&creds.app_id, creds.use_standalone_cache)?;
    if entry.is_access_valid() {
        return Some(entry);
    }
    if entry.can_refresh() {
        if let Ok(refreshed) = refresh_user_token(http, creds, &entry.refresh_token).await {
            return Some(refreshed);
        }
    }
    None
}

pub async fn ensure_valid_token<F>(
    http: &reqwest::Client,
    creds: &ResolvedCredentials,
    force_auth: bool,
    open_browser: F,
    cancel: Arc<Notify>,
) -> Result<CachedTokenEntry, String>
where
    F: FnOnce(&str) -> Result<(), String>,
{
    if !force_auth {
        if let Some(entry) = load_cached_token(&creds.app_id, creds.use_standalone_cache) {
            if entry.is_access_valid() {
                return Ok(entry);
            }
            if entry.can_refresh() {
                if let Ok(refreshed) = refresh_user_token(http, creds, &entry.refresh_token).await {
                    return Ok(refreshed);
                }
            }
        }
    }
    authorize_interactive(http, creds, open_browser, cancel, 180).await
}

fn dpapi_encrypt(plaintext: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        if plaintext.is_empty() {
            return String::new();
        }
        match win_dpapi::protect(plaintext.as_bytes()) {
            Ok(cipher) => format!("{STANDALONE_ENC_PREFIX}{}", STANDARD.encode(cipher)),
            Err(_) => plaintext.to_owned(),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        plaintext.to_owned()
    }
}

fn dpapi_decrypt(value: &str) -> Result<String, String> {
    let Some(encoded) = value.strip_prefix(STANDALONE_ENC_PREFIX) else {
        return Ok(value.to_owned());
    };
    #[cfg(target_os = "windows")]
    {
        let cipher = STANDARD
            .decode(encoded.trim().as_bytes())
            .map_err(|e| format!("DPAPI Base64 解码失败：{e}"))?;
        let plain = win_dpapi::unprotect(&cipher)?;
        String::from_utf8(plain).map_err(|e| format!("DPAPI 明文 UTF-8 解码失败：{e}"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = encoded;
        Err("当前平台不支持 DPAPI 解密".into())
    }
}

#[cfg(target_os = "windows")]
mod win_dpapi {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
        fn SetFileAttributesW(lp_file_name: *const u16, dw_file_attributes: u32) -> i32;
    }

    pub fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
        let in_blob = DataBlob {
            cb_data: u32::try_from(data.len()).map_err(|_| "数据过大")?,
            pb_data: data.as_ptr() as *mut u8,
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                0x01, // CRYPTPROTECT_UI_FORBIDDEN
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            return Err("CryptProtectData 失败".into());
        }
        let slice =
            unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
        let result = slice.to_vec();
        unsafe {
            LocalFree(out_blob.pb_data as *mut c_void);
        }
        Ok(result)
    }

    pub fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
        let in_blob = DataBlob {
            cb_data: u32::try_from(data.len()).map_err(|_| "密文过大")?,
            pb_data: data.as_ptr() as *mut u8,
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                ptr::null_mut(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                0x01,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            return Err("CryptUnprotectData 失败".into());
        }
        let slice =
            unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
        let result = slice.to_vec();
        unsafe {
            LocalFree(out_blob.pb_data as *mut c_void);
        }
        Ok(result)
    }

    pub fn set_hidden(path: &Path, hidden: bool) {
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        wide.push(0);
        let attr = if hidden { 0x02 } else { 0x80 };
        unsafe {
            SetFileAttributesW(wide.as_ptr(), attr);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip_preserves_utf8() {
        let original = r#"{"cli_test":{"access_token":"tok_123","user_name":"测试用户"}}"#;
        let enc = dpapi_encrypt(original);
        #[cfg(target_os = "windows")]
        assert!(enc.starts_with(STANDALONE_ENC_PREFIX));
        let dec = dpapi_decrypt(&enc).unwrap();
        assert_eq!(dec, original);
    }

    #[test]
    fn default_config_exports_wiki_tree_and_three_external_levels() {
        let cfg = FeishuConfig::default_config();
        assert_eq!(cfg.max_depth, 3);
        assert!(cfg.include_wiki_children);
        assert!(cfg.compact_sheet);
        assert!(cfg.compact_whiteboard);
        assert_eq!(cfg.vlm_mode, "none");
    }

    #[test]
    fn default_scopes_include_export_and_sheets() {
        for required in [
            "drive:export:readonly",
            "docs:document:export",
            "drive:file:download",
            "sheets:spreadsheet",
        ] {
            assert!(
                DEFAULT_SCOPES.contains(&required),
                "missing default scope {required}"
            );
        }
    }
}
