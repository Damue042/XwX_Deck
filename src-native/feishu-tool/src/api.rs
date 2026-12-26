//! Resilient Feishu OpenAPI HTTP client with cancel-aware backoff, single-flight token refresh,
//! and universal pagination loop protection (`seen_tokens`).
use super::auth::{self, CachedTokenEntry, ResolvedCredentials};
use reqwest::Method;
use serde_json::Value;
use std::collections::HashSet;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex as AsyncMutex, Notify};

pub const OPEN_API_BASE: &str = "https://open.feishu.cn/open-apis";
const MAX_RETRIES: usize = 3;
const BACKOFF_BASE_SECS: f64 = 2.0;
const BACKOFF_MAX_SECS: f64 = 60.0;

pub const PERMISSION_ERROR_CODES: &[i64] = &[403, 131006, 1069902, 1254302, 1770032, 3380004];
const TOKEN_EXPIRED_CODES: &[i64] = &[99991663, 99991664, 99991668, 99991677];

#[derive(Default)]
pub struct CancelToken {
    flag: AtomicBool,
    notify: Notify,
}

impl CancelToken {
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    pub fn check(&self) -> Result<(), ApiError> {
        if self.is_cancelled() {
            Err(ApiError::cancelled())
        } else {
            Ok(())
        }
    }

    pub async fn cancelled(&self) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }

    pub async fn sleep(&self, dur: Duration) -> Result<(), ApiError> {
        self.check()?;
        tokio::select! {
            _ = self.cancelled() => Err(ApiError::cancelled()),
            _ = tokio::time::sleep(dur) => Ok(()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ApiError {
    pub http_status: Option<u16>,
    pub code: Option<i64>,
    pub msg: String,
    pub cancelled: bool,
}

impl ApiError {
    pub fn cancelled() -> Self {
        Self {
            http_status: None,
            code: None,
            msg: "已取消导出".into(),
            cancelled: true,
        }
    }

    pub fn message(msg: impl Into<String>) -> Self {
        Self {
            http_status: None,
            code: None,
            msg: msg.into(),
            cancelled: false,
        }
    }

    pub fn api(http_status: Option<u16>, code: Option<i64>, msg: impl Into<String>) -> Self {
        Self {
            http_status,
            code,
            msg: msg.into(),
            cancelled: false,
        }
    }

    pub fn is_permission_error(&self) -> bool {
        if self.http_status == Some(403) {
            return true;
        }
        if let Some(code) = self.code {
            if PERMISSION_ERROR_CODES.contains(&code) {
                return true;
            }
        }
        let lower = self.msg.to_ascii_lowercase();
        [
            "403",
            "forbidden",
            "permission denied",
            "no permission",
            "rolepermnotallow",
            "access denied",
            "needs read permission",
            "无权限",
            "权限",
        ]
        .iter()
        .any(|m| lower.contains(m))
    }

    pub fn should_fallback_export_task(&self) -> bool {
        if self.is_permission_error() {
            return true;
        }
        let lower = self.msg.to_ascii_lowercase();
        [
            "drive:export:readonly",
            "docs:document:export",
            "export_tasks",
            "导出云文档",
        ]
        .iter()
        .any(|m| lower.contains(m))
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(code) = self.code {
            write!(f, "飞书接口错误 (code={code}): {}", self.msg)
        } else if let Some(status) = self.http_status {
            write!(f, "HTTP {status}: {}", self.msg)
        } else {
            f.write_str(&self.msg)
        }
    }
}

impl From<ApiError> for String {
    fn from(err: ApiError) -> Self {
        err.to_string()
    }
}

#[derive(Clone)]
pub struct FeishuClient {
    http: reqwest::Client,
    base_url: String,
    creds: ResolvedCredentials,
    token: Arc<AsyncMutex<CachedTokenEntry>>,
    cancel: Arc<CancelToken>,
}

impl FeishuClient {
    pub fn new(
        http: reqwest::Client,
        creds: ResolvedCredentials,
        token: CachedTokenEntry,
        cancel: Arc<CancelToken>,
    ) -> Self {
        Self::with_base_url(http, OPEN_API_BASE.to_owned(), creds, token, cancel)
    }

    pub fn with_base_url(
        http: reqwest::Client,
        base_url: String,
        creds: ResolvedCredentials,
        token: CachedTokenEntry,
        cancel: Arc<CancelToken>,
    ) -> Self {
        Self {
            http,
            base_url: base_url.trim_end_matches('/').to_owned(),
            creds,
            token: Arc::new(AsyncMutex::new(token)),
            cancel,
        }
    }

    pub fn app_id(&self) -> &str {
        &self.creds.app_id
    }

    pub fn cancel_token(&self) -> &Arc<CancelToken> {
        &self.cancel
    }

    async fn current_access_token(&self) -> Result<String, ApiError> {
        let mut guard = self.token.lock().await;
        if guard.is_access_valid() {
            return Ok(guard.access_token.clone());
        }
        if guard.can_refresh() {
            let refreshed = auth::refresh_user_token(&self.http, &self.creds, &guard.refresh_token)
                .await
                .map_err(ApiError::message)?;
            *guard = refreshed;
            return Ok(guard.access_token.clone());
        }
        Err(ApiError::api(
            Some(401),
            None,
            "飞书授权已过期，请在工具顶部点击重新授权。",
        ))
    }

    async fn force_refresh(&self, failed_token: &str) -> Result<bool, ApiError> {
        let mut guard = self.token.lock().await;
        // Another concurrent task already refreshed the token.
        if guard.access_token != failed_token && guard.is_access_valid() {
            return Ok(true);
        }
        if !guard.can_refresh() {
            return Ok(false);
        }
        let refreshed = auth::refresh_user_token(&self.http, &self.creds, &guard.refresh_token)
            .await
            .map_err(ApiError::message)?;
        *guard = refreshed;
        Ok(true)
    }

    pub async fn get_json(&self, path: &str, query: &[(&str, String)]) -> Result<Value, ApiError> {
        self.request_json(Method::GET, path, query, None).await
    }

    pub async fn post_json(&self, path: &str, body: &Value) -> Result<Value, ApiError> {
        self.request_json(Method::POST, path, &[], Some(body)).await
    }

    async fn request_json(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<Value, ApiError> {
        let url = format!("{}/{}", self.base_url, path.trim_start_matches('/'));
        let mut refreshed_once = false;

        for attempt in 0..=MAX_RETRIES {
            self.cancel.check()?;
            let access_token = self.current_access_token().await?;
            let mut req = self
                .http
                .request(method.clone(), &url)
                .bearer_auth(&access_token)
                .timeout(Duration::from_secs(45));
            if !query.is_empty() {
                req = req.query(query);
            }
            if let Some(json_body) = body {
                req = req.json(json_body);
            }

            let resp = tokio::select! {
                _ = self.cancel.cancelled() => return Err(ApiError::cancelled()),
                r = req.send() => r,
            };
            let resp = match resp {
                Ok(r) => r,
                Err(e) if attempt < MAX_RETRIES => {
                    self.cancel.sleep(retry_delay(None, attempt)).await?;
                    let _ = e;
                    continue;
                }
                Err(e) => return Err(ApiError::message(format!("飞书接口网络请求失败：{e}"))),
            };

            let status = resp.status();
            let retry_after = parse_retry_after(resp.headers());

            if status.as_u16() == 401 && !refreshed_once {
                refreshed_once = true;
                if self.force_refresh(&access_token).await? {
                    continue;
                }
            }

            if is_retryable_status(status.as_u16()) && attempt < MAX_RETRIES {
                self.cancel.sleep(retry_delay(retry_after, attempt)).await?;
                continue;
            }

            let text = tokio::select! {
                _ = self.cancel.cancelled() => return Err(ApiError::cancelled()),
                t = resp.text() => t.map_err(|e| ApiError::message(format!("读取飞书响应失败：{e}")))?,
            };

            let payload: Value = match serde_json::from_str(&text) {
                Ok(v) => v,
                Err(_) => {
                    if !status.is_success() {
                        return Err(ApiError::api(
                            Some(status.as_u16()),
                            None,
                            truncate_str(&text, 300),
                        ));
                    }
                    return Err(ApiError::message("飞书接口返回非 JSON 内容"));
                }
            };

            let code = payload["code"].as_i64().unwrap_or(0);
            if TOKEN_EXPIRED_CODES.contains(&code) && !refreshed_once {
                refreshed_once = true;
                if self.force_refresh(&access_token).await? {
                    continue;
                }
            }

            if !status.is_success() || code != 0 {
                let msg = payload["msg"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| truncate_str(&text, 300));
                if code == 99991400 && attempt < MAX_RETRIES {
                    self.cancel.sleep(retry_delay(retry_after, attempt)).await?;
                    continue;
                }
                return Err(ApiError::api(
                    Some(status.as_u16()),
                    if code != 0 { Some(code) } else { None },
                    msg,
                ));
            }

            return Ok(payload["data"].clone());
        }

        Err(ApiError::message("飞书接口请求在多次重试后仍失败"))
    }

    /// Download binary response (image, whiteboard PNG, exported xlsx) with retry + token refresh.
    pub async fn get_bytes(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<(Vec<u8>, String), ApiError> {
        let url = format!("{}/{}", self.base_url, path.trim_start_matches('/'));
        let mut refreshed_once = false;

        for attempt in 0..=MAX_RETRIES {
            self.cancel.check()?;
            let access_token = self.current_access_token().await?;
            let mut req = self
                .http
                .get(&url)
                .bearer_auth(&access_token)
                .timeout(Duration::from_secs(90));
            if !query.is_empty() {
                req = req.query(query);
            }

            let resp = tokio::select! {
                _ = self.cancel.cancelled() => return Err(ApiError::cancelled()),
                r = req.send() => r,
            };
            let resp = match resp {
                Ok(r) => r,
                Err(e) if attempt < MAX_RETRIES => {
                    self.cancel.sleep(retry_delay(None, attempt)).await?;
                    let _ = e;
                    continue;
                }
                Err(e) => return Err(ApiError::message(format!("下载资源失败：{e}"))),
            };

            let status = resp.status();
            let retry_after = parse_retry_after(resp.headers());
            let content_type = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_owned();

            if status.as_u16() == 401 && !refreshed_once {
                refreshed_once = true;
                if self.force_refresh(&access_token).await? {
                    continue;
                }
            }
            if is_retryable_status(status.as_u16()) && attempt < MAX_RETRIES {
                self.cancel.sleep(retry_delay(retry_after, attempt)).await?;
                continue;
            }

            let bytes = tokio::select! {
                _ = self.cancel.cancelled() => return Err(ApiError::cancelled()),
                b = resp.bytes() => b.map_err(|e| ApiError::message(format!("读取二进制响应失败：{e}")))?,
            };

            if !status.is_success() {
                let snippet = String::from_utf8_lossy(&bytes);
                let parsed_code = serde_json::from_str::<Value>(&snippet)
                    .ok()
                    .and_then(|v| v["code"].as_i64());
                let parsed_msg = serde_json::from_str::<Value>(&snippet)
                    .ok()
                    .and_then(|v| v["msg"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| truncate_str(&snippet, 260));
                if let Some(code) = parsed_code {
                    if TOKEN_EXPIRED_CODES.contains(&code) && !refreshed_once {
                        refreshed_once = true;
                        if self.force_refresh(&access_token).await? {
                            continue;
                        }
                    }
                }
                return Err(ApiError::api(
                    Some(status.as_u16()),
                    parsed_code,
                    parsed_msg,
                ));
            }

            // Some Feishu download endpoints return HTTP 200 with a JSON error payload.
            if content_type
                .to_ascii_lowercase()
                .starts_with("application/json")
            {
                if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                    let code = v["code"].as_i64().unwrap_or(0);
                    if code != 0 {
                        if TOKEN_EXPIRED_CODES.contains(&code) && !refreshed_once {
                            refreshed_once = true;
                            if self.force_refresh(&access_token).await? {
                                continue;
                            }
                        }
                        let msg = v["msg"].as_str().unwrap_or("下载接口返回业务错误");
                        return Err(ApiError::api(Some(status.as_u16()), Some(code), msg));
                    }
                }
            }

            return Ok((bytes.to_vec(), content_type));
        }

        Err(ApiError::message("资源下载在多次重试后仍失败"))
    }

    /// Download a Feishu drive media token (`image`, attachment, or sheet/bitable cell image).
    /// When `/download` returns `403` / permission denied (e.g. original-export restricted or
    /// app lacks `docs:document.media:download`), automatically falls back to Feishu's read-only
    /// preview endpoint `drive/v1/medias/{token}/preview_download?preview_type=16` and records
    /// `prefer_preview = true` for the current document/sheet to avoid repeated `403` round-trips.
    /// Returns `(bytes, content_type, used_preview)`.
    pub async fn download_media_with_preview_fallback(
        &self,
        token: &str,
        prefer_preview: &AtomicBool,
    ) -> Result<(Vec<u8>, String, bool), ApiError> {
        let download_path = format!("drive/v1/medias/{token}/download");
        let preview_path = format!("drive/v1/medias/{token}/preview_download");
        let preview_query = [("preview_type", "16".to_owned())];

        if prefer_preview.load(Ordering::Relaxed) {
            match self.get_bytes(&preview_path, &preview_query).await {
                Ok((bytes, ct)) => return Ok((bytes, ct, true)),
                Err(e) if e.cancelled => return Err(e),
                Err(preview_err) => {
                    // Some non-image attachments (e.g. .zip/.mp4) may still succeed via /download.
                    return match self.get_bytes(&download_path, &[]).await {
                        Ok((bytes, ct)) => Ok((bytes, ct, false)),
                        Err(e) if e.cancelled => Err(e),
                        Err(_) => Err(preview_err),
                    };
                }
            }
        }

        match self.get_bytes(&download_path, &[]).await {
            Ok((bytes, ct)) => Ok((bytes, ct, false)),
            Err(e) if e.cancelled => Err(e),
            Err(download_err) if download_err.is_permission_error() => {
                match self.get_bytes(&preview_path, &preview_query).await {
                    Ok((bytes, ct)) => {
                        prefer_preview.store(true, Ordering::Relaxed);
                        Ok((bytes, ct, true))
                    }
                    Err(e) if e.cancelled => Err(e),
                    Err(_) => Err(download_err),
                }
            }
            Err(download_err) => Err(download_err),
        }
    }

    /// Universal loop-guarded paginator using `seen_tokens`.
    /// Calls `on_page(page_num, page_items, total)` after each page.
    pub async fn fetch_all_pages<F>(
        &self,
        path: &str,
        base_query: &[(&str, String)],
        page_size: usize,
        mut on_page: F,
    ) -> Result<Vec<Value>, ApiError>
    where
        F: FnMut(usize, usize, Option<u64>),
    {
        let mut all_items = Vec::new();
        let mut page_token: Option<String> = None;
        let mut seen_tokens: HashSet<String> = HashSet::new();
        let mut page_num = 0usize;

        loop {
            self.cancel.check()?;
            page_num += 1;
            let mut query: Vec<(&str, String)> = base_query.to_vec();
            if page_size > 0 {
                query.push(("page_size", page_size.to_string()));
            }
            if let Some(tok) = &page_token {
                query.push(("page_token", tok.clone()));
            }

            let data = self.get_json(path, &query).await?;
            if let Some(items) = data["items"].as_array() {
                all_items.extend(items.iter().cloned());
            }
            let total = data["total"].as_u64();
            on_page(page_num, all_items.len(), total);

            let has_more = data["has_more"].as_bool().unwrap_or(false);
            if !has_more {
                break;
            }
            let next = data["page_token"].as_str().unwrap_or("").trim().to_owned();
            if next.is_empty() || !seen_tokens.insert(next.clone()) {
                // Hard safety stop against stalled or cyclic Feishu pagination tokens.
                break;
            }
            page_token = Some(next);
        }

        Ok(all_items)
    }
}

fn is_retryable_status(code: u16) -> bool {
    matches!(code, 429 | 500 | 502 | 503 | 504)
}

fn parse_retry_after(headers: &reqwest::header::HeaderMap) -> Option<f64> {
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|secs| secs.is_finite() && *secs >= 0.0)
}

fn retry_delay(retry_after: Option<f64>, attempt: usize) -> Duration {
    let secs = retry_after
        .unwrap_or_else(|| BACKOFF_BASE_SECS * (2f64.powi(attempt as i32)))
        .clamp(0.2, BACKOFF_MAX_SECS);
    Duration::from_secs_f64(secs)
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for ch in s.chars().take(max_chars) {
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsing::parse_query_params;
    use axum::{http::Uri, routing::get, Router};
    use std::sync::atomic::AtomicUsize;
    use tokio::net::TcpListener;

    #[test]
    fn permission_error_recognizes_feishu_codes() {
        for code in [1254302, 131006, 1069902, 1770032, 3380004] {
            assert!(ApiError::api(Some(200), Some(code), "err").is_permission_error());
        }
        assert!(ApiError::api(Some(403), None, "forbidden").is_permission_error());
        assert!(!ApiError::api(Some(500), Some(500), "internal error").is_permission_error());
    }

    #[tokio::test]
    async fn fetch_all_pages_stops_on_cyclic_page_token() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_clone = calls.clone();
        let app = Router::new().route(
            "/test/items",
            get(move |uri: Uri| {
                let c = calls_clone.clone();
                async move {
                    let q = parse_query_params(&uri.to_string());
                    let n = c.fetch_add(1, Ordering::SeqCst) + 1;
                    let next = if q.get("page_token").map(String::as_str) == Some("p1") {
                        "p2"
                    } else {
                        "p1"
                    };
                    let body = serde_json::json!({
                        "code": 0,
                        "data": {
                            "has_more": true,
                            "page_token": next,
                            "items": [{"id": n}],
                            "total": 999
                        }
                    })
                    .to_string();
                    ([("content-type", "application/json")], body)
                }
            }),
        );
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = FeishuClient::with_base_url(
            reqwest::Client::new(),
            format!("http://{addr}"),
            ResolvedCredentials {
                app_id: "cli_test".into(),
                app_secret: "sec".into(),
                scopes: vec![],
                use_standalone_cache: false,
                source_label: "test",
            },
            CachedTokenEntry {
                access_token: "tok".into(),
                expire: auth::now_secs() + 3600.0,
                refresh_token: String::new(),
                refresh_expire: 0.0,
                user_name: String::new(),
                open_id: String::new(),
            },
            Arc::new(CancelToken::default()),
        );

        let items = client
            .fetch_all_pages("test/items", &[], 500, |_, _, _| {})
            .await
            .unwrap();
        // Page 1 (None -> p1), Page 2 (p1 -> p2), Page 3 (p2 -> p1 already seen -> stop)
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert_eq!(items.len(), 3);
        server.abort();
    }

    #[tokio::test]
    async fn media_download_falls_back_to_preview_on_403_and_sticks_per_document() {
        let download_calls = Arc::new(AtomicUsize::new(0));
        let preview_calls = Arc::new(AtomicUsize::new(0));
        let dc = download_calls.clone();
        let pc = preview_calls.clone();

        let app = Router::new()
            .route(
                "/drive/v1/medias/{token}/download",
                get(move || {
                    let c = dc.clone();
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        (
                            axum::http::StatusCode::FORBIDDEN,
                            [("content-type", "application/json")],
                            r#"{"code":1069902,"msg":"no download permission"}"#,
                        )
                    }
                }),
            )
            .route(
                "/drive/v1/medias/{token}/preview_download",
                get(move |uri: Uri| {
                    let c = pc.clone();
                    async move {
                        let q = parse_query_params(&uri.to_string());
                        assert_eq!(q.get("preview_type").map(String::as_str), Some("16"));
                        c.fetch_add(1, Ordering::SeqCst);
                        (
                            axum::http::StatusCode::OK,
                            [("content-type", "image/webp")],
                            b"RIFFWEBP".to_vec(),
                        )
                    }
                }),
            );

        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = FeishuClient::with_base_url(
            reqwest::Client::new(),
            format!("http://{addr}"),
            ResolvedCredentials {
                app_id: "cli_test".into(),
                app_secret: "sec".into(),
                scopes: vec![],
                use_standalone_cache: false,
                source_label: "test",
            },
            CachedTokenEntry {
                access_token: "tok".into(),
                expire: auth::now_secs() + 3600.0,
                refresh_token: String::new(),
                refresh_expire: 0.0,
                user_name: String::new(),
                open_id: String::new(),
            },
            Arc::new(CancelToken::default()),
        );

        let prefer_preview = AtomicBool::new(false);
        let (b1, ct1, used_preview1) = client
            .download_media_with_preview_fallback("img_1", &prefer_preview)
            .await
            .unwrap();
        assert_eq!(b1, b"RIFFWEBP");
        assert_eq!(ct1, "image/webp");
        assert!(used_preview1);
        assert!(prefer_preview.load(Ordering::Relaxed));

        // Second media in the same doc must go straight to preview_download without another 403!
        let (b2, ct2, used_preview2) = client
            .download_media_with_preview_fallback("img_2", &prefer_preview)
            .await
            .unwrap();
        assert_eq!(b2, b"RIFFWEBP");
        assert_eq!(ct2, "image/webp");
        assert!(used_preview2);
        assert_eq!(download_calls.load(Ordering::SeqCst), 1);
        assert_eq!(preview_calls.load(Ordering::SeqCst), 2);
        server.abort();
    }
}
