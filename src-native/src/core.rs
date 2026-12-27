#[path = "edition/core.rs"]
mod extension;
#[path = "settings.rs"]
mod settings;
pub use settings::Provider;
use settings::Settings;
#[path = "application_repair.rs"]
mod application_repair;
#[path = "application_reset.rs"]
mod application_reset;
#[path = "backups.rs"]
mod backups;
#[path = "catalog.rs"]
mod catalog;
#[path = "chatgpt_usage.rs"]
mod chatgpt_usage;
#[path = "claude_accounts.rs"]
mod claude_accounts;
#[path = "claude_directory.rs"]
mod claude_directory;
#[path = "client_installations.rs"]
pub(crate) mod client_installations;
#[path = "client_repair.rs"]
mod client_repair;
#[path = "operation_intent.rs"]
mod operation_intent;
use operation_intent::complete_independent;
#[path = "client_access.rs"]
mod client_access;
#[path = "client_messages.rs"]
mod client_messages;
#[path = "client_wiring.rs"]
mod client_wiring;
#[path = "clients.rs"]
mod clients;
#[path = "config_import.rs"]
mod config_import;
#[path = "configuration_removal.rs"]
mod configuration_removal;
#[path = "imported_subscriptions.rs"]
mod imported_subscriptions;
#[path = "official_responses.rs"]
mod official_responses;
#[path = "official_usage_cache.rs"]
mod official_usage_cache;
pub(crate) fn is_imported_subscription(id: &str) -> bool {
    imported_subscriptions::is_imported(id)
}
#[path = "app_diagnostics.rs"]
pub(crate) mod app_diagnostics;
#[allow(dead_code)]
pub(crate) fn write_atomic(path: &Path, content: &str) -> Result<()> {
    write(path, content)
}
#[allow(dead_code)]
pub(crate) fn device_id(root: &Path) -> String {
    app_diagnostics::device_id(root)
}
#[path = "continuation.rs"]
mod continuation;
#[path = "conversation_identity.rs"]
mod conversation_identity;
#[path = "copilot_accounts.rs"]
mod copilot_accounts;
#[path = "credentials.rs"]
mod credentials;
#[path = "cursor_accounts.rs"]
mod cursor_accounts;
#[path = "cursor_protocol.rs"]
mod cursor_protocol;
#[path = "data_storage.rs"]
pub(crate) mod data_storage;
#[path = "desktop.rs"]
mod desktop;
#[path = "directory_settings.rs"]
mod directory_settings;
#[path = "gateway_forwarding.rs"]
mod gateway_forwarding;
#[path = "gateway_transport.rs"]
mod gateway_transport;
#[path = "gemini_continuation.rs"]
mod gemini_continuation;
#[path = "gemini_outbound.rs"]
mod gemini_outbound;
#[path = "grok_accounts.rs"]
mod grok_accounts;
#[path = "history.rs"]
mod history;
#[path = "image_limits.rs"]
mod image_limits;
#[path = "ingress.rs"]
mod ingress;
#[path = "kiro_accounts.rs"]
mod kiro_accounts;
#[path = "kiro_protocol.rs"]
mod kiro_protocol;
#[path = "legacy_codex.rs"]
mod legacy_codex;
#[path = "legacy_helper.rs"]
mod legacy_helper;
#[path = "legacy_recovery.rs"]
mod legacy_recovery;
#[path = "live.rs"]
mod live;
#[path = "metadata.rs"]
mod metadata;
#[path = "model_metadata.rs"]
mod model_metadata;
#[path = "native_auth.rs"]
pub(crate) mod native_auth;
#[path = "official_accounts.rs"]
mod official_accounts;
#[path = "official_chatgpt.rs"]
mod official_chatgpt;
pub(crate) fn official_quota_disabled_copy(language: &str) -> (&'static str, &'static str) {
    official_chatgpt::disabled_copy(language)
}
#[path = "portable_summary.rs"]
mod portable_summary;
#[path = "prompt_cache.rs"]
mod prompt_cache;
#[path = "protocol.rs"]
mod protocol;
#[path = "provider_pricing.rs"]
mod provider_pricing;
#[path = "reasoning.rs"]
mod reasoning;
#[path = "request_activity.rs"]
mod request_activity;
#[path = "request_encoding.rs"]
mod request_encoding;
#[path = "retired_models.rs"]
mod retired_models;
#[path = "routing_errors.rs"]
mod routing_errors;
#[path = "service_switching.rs"]
mod service_switching;
#[path = "storage.rs"]
mod storage;
#[path = "subscription_routing.rs"]
mod subscription_routing;
#[path = "subscriptions.rs"]
mod subscriptions;
#[path = "tool_wait.rs"]
mod tool_wait;
#[path = "trace_compaction.rs"]
mod trace_compaction;
#[path = "trace_usage.rs"]
mod trace_usage;
#[path = "trace_writer.rs"]
mod trace_writer;
#[path = "updates.rs"]
mod updates;
#[path = "upstream_diagnostics.rs"]
mod upstream_diagnostics;
#[path = "upstream_wait.rs"]
mod upstream_wait;
#[path = "websocket.rs"]
mod websocket;
use axum::{
    body::{to_bytes, Body},
    extract::{Request, State},
    http::StatusCode,
    response::Response,
    routing::any,
    Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{oneshot, Mutex};
use toml_edit::{value, DocumentMut, Item};

pub type Result<T> = std::result::Result<T, String>;
#[cfg(target_os = "macos")]
pub fn webcrypto_private_key(
    root: &Path,
    isolated: bool,
    interactive: bool,
) -> Result<zeroize::Zeroizing<Vec<u8>>> {
    credentials::webcrypto_private_key(root, isolated, interactive)
}
pub fn credential_store_diagnostic(mode: &str, id: &str, challenge: &str) -> Result<Value> {
    credentials::platform_diagnostic(mode, id, challenge)
}
pub fn export_credential_backup(
    root: &Path,
    destination: &Path,
    original: bool,
    isolated: bool,
) -> Result<Value> {
    credentials::export_backup(root, destination, original, isolated)
}
#[cfg(target_os = "macos")]
pub fn finish_manual_update(open: impl FnOnce() -> Result<()>, exit: impl FnOnce()) -> Result<()> {
    open()?;
    exit();
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
mod manual_update_tests {
    use super::*;
    #[test]
    fn opening_failure_keeps_the_manager_running() {
        let exited = std::cell::Cell::new(false);
        assert!(finish_manual_update(|| Err("opener failed".into()), || exited.set(true)).is_err());
        assert!(!exited.get());
    }
    #[test]
    fn successful_open_precedes_exit() {
        let opened = std::cell::Cell::new(false);
        let exited = std::cell::Cell::new(false);
        finish_manual_update(
            || {
                opened.set(true);
                Ok(())
            },
            || {
                assert!(opened.get());
                exited.set(true);
            },
        )
        .unwrap();
        assert!(exited.get());
    }
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
// Keep the native readout aligned with the dashboard and retained renderer backend.
fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let digits = usize::from(unit > 0 && value < 10.0);
    // JavaScript toFixed rounds positive halfway cases up; Rust formatting uses ties-to-even.
    let factor = if digits == 1 { 10.0 } else { 1.0 };
    let rounded = (value * factor).round() / factor;
    format!("{rounded:.digits$} {}", UNITS[unit])
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}
fn same_physical_path(path: &Path) -> Result<bool> {
    let canonical = fs::canonicalize(path).map_err(err)?;
    #[cfg(target_os = "windows")]
    {
        let canonical = canonical.to_string_lossy().replace('/', "\\");
        let expected = path.to_string_lossy().replace('/', "\\");
        Ok(canonical
            .trim_start_matches(r"\\?\")
            .eq_ignore_ascii_case(expected.trim_start_matches(r"\\?\")))
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(canonical == path)
    }
}
fn millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

struct ManagedClientRoutes {
    before: String,
    managed: String,
    claude: Option<(String, String)>,
    codex_managed: bool,
    codex_official: bool,
    claude_path: PathBuf,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum RouteScope {
    All,
    CodexOnly,
    ClaudeOnly,
}
impl RouteScope {
    fn touches_codex(self) -> bool {
        !matches!(self, Self::ClaudeOnly)
    }
    fn touches_claude(self) -> bool {
        !matches!(self, Self::CodexOnly)
    }
}
struct Gateway {
    activity: Arc<request_activity::Activity>,
    routes: Arc<std::sync::RwLock<Route>>,
    port: u16,
    shutdown: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
    before: String,
    managed: String,
    claude: Option<(String, String)>,
    claude_path: PathBuf,
    codex_managed: bool,
    codex_official: bool,
    cancel: tokio::sync::watch::Sender<bool>,
    route_version: tokio::sync::watch::Sender<u64>,
}
impl Gateway {
    fn bump_routes(&self) {
        let next = self.route_version.borrow().wrapping_add(1);
        let _ = self.route_version.send(next);
    }
}
#[derive(Clone)]
struct Route {
    desktop_partition: Option<desktop::Partition>,
    forwarding: gateway_forwarding::Bindings,
    transport: reqwest::Client,
    local_port: u16,
    switching: service_switching::Routing,
    model_override: Option<String>,
    activity: Arc<request_activity::Activity>,
    subscriptions: subscriptions::Accounts,
    provider: Option<Provider>,
    third_party_tokens: Vec<String>,
    clients: std::collections::BTreeMap<String, Provider>,
    disabled_clients: std::collections::BTreeSet<String>,
    claude: Option<Provider>,
    client: reqwest::Client,
    diagnostics: upstream_diagnostics::Log,
    count: Arc<AtomicU64>,
    store: storage::Store,
    root: PathBuf,
    cancel: tokio::sync::watch::Receiver<bool>,
    route_version: tokio::sync::watch::Receiver<u64>,
    codex_home: PathBuf,
}
async fn forward_with_desktop_partition(
    routes: State<Arc<std::sync::RwLock<Route>>>,
    request: Request,
) -> Response {
    let blocked = match routes.0.read() {
        Ok(route) => route
            .desktop_partition
            .as_ref()
            .is_some_and(|proof| proof.blocks(request.uri().path())),
        Err(_) => return protocol_error(503, "messages", "路由暂不可用"),
    };
    if blocked {
        return protocol_error(
            409,
            "messages",
            "Claude Desktop 的外部认证已保留，该客户端入口已暂停，请先确认连接并重新授权",
        );
    }
    ingress::forward(routes, request).await
}
struct Dashboard {
    port: u16,
    task: tokio::task::JoinHandle<()>,
    stopped: tokio::sync::watch::Sender<bool>,
}
impl Drop for Dashboard {
    fn drop(&mut self) {
        let _ = self.stopped.send(true);
        self.task.abort();
    }
}
struct CachedBackground {
    name: String,
    len: u64,
    modified: Option<SystemTime>,
    url: String,
}
struct CachedConfigError {
    path: PathBuf,
    exists: bool,
    len: u64,
    modified: Option<SystemTime>,
    error: Option<String>,
}
pub struct Pilot {
    reset_pending: bool,
    catalog_generation: u64,
    catalog_repair_generation: u64,
    state_revision: std::sync::Mutex<(u64, Value)>,
    pub root: PathBuf,
    subscriptions: subscriptions::Accounts,
    isolated: bool,
    settings: Settings,
    gateway: Option<Gateway>,
    count: Arc<AtomicU64>,
    activity_sequence: Arc<AtomicU64>,
    lock: fs::File,
    store: storage::Store,
    dashboard: Option<Dashboard>,
    settings_source: std::sync::Mutex<Option<String>>,
    import_previews: config_import::PreviewCache,
    settings_intent_snapshot: std::sync::Mutex<Value>,
    settings_problem: Option<String>,
    recovery_problem: Option<String>,
    renderer_preferences_problem: Option<String>,
    updates: updates::Updates,
    app_diagnostics: app_diagnostics::Log,
    extension: extension::State,
    metadata: metadata::Metadata,
    background_cache: std::sync::Mutex<Option<CachedBackground>>,
    config_error_cache: std::sync::Mutex<Option<CachedConfigError>>,
}
pub type Shared = Arc<Mutex<Pilot>>;
pub(crate) fn admit_rpc(method: &str) -> Result<application_reset::RpcGuard> {
    application_reset::admit_rpc(method)
}
pub(crate) fn reset_worker(path: &Path) -> Result<()> {
    application_reset::worker(path)
}
pub(crate) fn pending_reset(root: &Path) -> Result<Option<PathBuf>> {
    application_reset::pending_job(root)
}
pub(crate) fn resume_reset(path: &Path) -> Result<()> {
    application_reset::resume(path)
}
pub(crate) fn reset_committed() -> bool {
    application_reset::reset_committed()
}

fn read(path: &Path) -> Result<Option<String>> {
    file_write::live_read(path).map_or_else(|| read_disk(path), |value| Ok(Some(value)))
}

fn read_disk(path: &Path) -> Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err("隔离目录内不允许符号链接".into()),
        Ok(_) => fs::read_to_string(path)
            .map_err(err)
            .and_then(|source| credentials::decode(path, source))
            .map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(err(e)),
    }
}
#[path = "file_write.rs"]
mod file_write;
use file_write::{write, write_checked};
// Compare semantic values rather than TOML decoration so another editor may
// safely change comments and fields outside the ownership set.
fn semantic(item: Option<&Item>) -> Option<Value> {
    fn val(value: &toml_edit::Value) -> Value {
        match value {
            toml_edit::Value::String(v) => json!(v.value()),
            toml_edit::Value::Integer(v) => json!(v.value()),
            toml_edit::Value::Float(v) => json!(v.value()),
            toml_edit::Value::Boolean(v) => json!(v.value()),
            toml_edit::Value::Datetime(v) => json!({"datetime":v.value().to_string()}),
            toml_edit::Value::Array(values) => json!(values.iter().map(val).collect::<Vec<_>>()),
            toml_edit::Value::InlineTable(table) => {
                Value::Object(table.iter().map(|(key, v)| (key.into(), val(v))).collect())
            }
        }
    }
    let item = item?;
    if item.is_none() {
        return None;
    }
    if let Some(value) = item.as_value() {
        Some(val(value))
    } else {
        item.as_table_like().map(|table| {
            Value::Object(
                table
                    .iter()
                    .filter_map(|(key, value)| semantic(Some(value)).map(|v| (key.into(), v)))
                    .collect(),
            )
        })
    }
}
fn restored_value(previous: &Item, current: Option<&Item>) -> Item {
    let mut value = previous.clone();
    if let (Some(value), Some(current)) = (value.as_value_mut(), current.and_then(Item::as_value)) {
        *value.decor_mut() = current.decor().clone();
    }
    value
}
fn provider_field<'a>(doc: &'a DocumentMut, id: &str, key: &str) -> Option<&'a Item> {
    doc.get("model_providers")
        .and_then(|providers| providers.get(id))
        .and_then(|table| table.get(key))
}
fn set_codex_field(doc: &mut DocumentMut, key: &str, next: Item) {
    let restored = restored_value(&next, doc.get(key));
    doc[key] = restored;
}
fn set_codex_provider_field(doc: &mut DocumentMut, id: &str, key: &str, next: Item) {
    let restored = restored_value(&next, provider_field(doc, id, key));
    // TOML indexing can create inline tables when an external edit removed the
    // parent. Inserting a full child Table into one makes toml_edit panic later.
    // Normalize only these owned containers and preserve all sibling values.
    let providers = &mut doc["model_providers"];
    if !providers.is_table() {
        *providers = Item::Table(std::mem::take(providers).into_table().unwrap_or_default());
    }
    let definition = &mut providers[id];
    if !definition.is_table() {
        *definition = Item::Table(std::mem::take(definition).into_table().unwrap_or_default());
    }
    definition[key] = restored;
}
#[cfg(test)]
mod provider_table_tests {
    use super::*;
    #[test]
    fn inline_provider_containers_remain_valid_when_adding_a_route() {
        let mut config = doc("personal = true\nmodel_providers = { other = { base_url = 'https://other.invalid', custom = 42 } }\n").unwrap();
        set_codex_provider_field(
            &mut config,
            "selected",
            "base_url",
            value("https://selected.invalid"),
        );
        set_codex_provider_field(&mut config, "other", "wire_api", value("responses"));
        let reparsed = doc(&config.to_string()).unwrap();
        assert_eq!(
            semantic(Some(config.as_item())),
            semantic(Some(reparsed.as_item()))
        );
        assert_eq!(
            provider_field(&reparsed, "other", "custom").and_then(Item::as_integer),
            Some(42)
        );
        assert_eq!(reparsed["personal"].as_bool(), Some(true));
    }
}
fn local_codex_endpoint(base: &str) -> bool {
    reqwest::Url::parse(base).is_ok_and(|url| {
        matches!(
            url.host_str(),
            Some("127.0.0.1" | "localhost" | "::1" | "[::1]")
        )
    })
}
fn codex_resume_endpoint(config: &DocumentMut) -> Option<reqwest::Url> {
    provider_field(config, "xwx_deck", "base_url")
        .and_then(Item::as_str)
        .filter(|base| local_codex_endpoint(base))
        .and_then(|base| reqwest::Url::parse(base).ok())
        .filter(|url| matches!(url.path().trim_matches('/'), "v1" | "backend-api/codex"))
}
fn codex_resume_origins(
    config: &DocumentMut,
    ledger: Option<&Value>,
    target_base: Option<&str>,
) -> Result<Vec<String>> {
    let mut origins = Vec::new();
    if let Some(url) = codex_resume_endpoint(config) {
        origins.push(url.origin().ascii_serialization());
    }
    if let Some(ledger) = ledger {
        if let Some(url) = codex_resume_endpoint(&doc(text(ledger, "before"))?) {
            origins.push(url.origin().ascii_serialization());
        }
        for origin in ledger["adoptedResumeOrigins"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(url) = origin
                .as_str()
                .filter(|s| local_codex_endpoint(s))
                .and_then(|s| reqwest::Url::parse(s).ok())
                .filter(|url| {
                    url.path() == "/" && url.query().is_none() && url.fragment().is_none()
                })
            {
                origins.push(url.origin().ascii_serialization());
            }
        }
    }
    // The explicitly selected local API is a live upstream, not an old manager.
    if let Some(target) = target_base.and_then(|base| reqwest::Url::parse(base).ok()) {
        let origin = target.origin().ascii_serialization();
        origins.retain(|candidate| candidate != &origin);
    }
    origins.sort();
    origins.dedup();
    Ok(origins)
}
fn codex_root_override(config: &DocumentMut, key: &str, origins: &[String]) -> bool {
    config
        .get(key)
        .and_then(Item::as_str)
        .and_then(|base| reqwest::Url::parse(base).ok())
        .is_some_and(|url| {
            origins.contains(&url.origin().ascii_serialization())
                && matches!(url.path().trim_matches('/'), "" | "v1")
        })
}
fn stale_codex_root_override(config: &DocumentMut, origins: &[String]) -> bool {
    let current_origin = provider_field(config, "xwx_deck", "base_url")
        .and_then(Item::as_str)
        .and_then(|base| reqwest::Url::parse(base).ok())
        .map(|url| url.origin().ascii_serialization());
    let old_origins: Vec<_> = origins
        .iter()
        .filter(|origin| Some(origin.as_str()) != current_origin.as_deref())
        .cloned()
        .collect();
    ["openai_base_url", "chatgpt_base_url"]
        .iter()
        .any(|key| codex_root_override(config, key, &old_origins))
}
const GATEWAY_PORT: u16 = crate::edition::config::GATEWAY_PORT;
fn gateway_listen_port(isolated: bool) -> u16 {
    if isolated {
        0
    } else {
        GATEWAY_PORT
    }
}
async fn bind_gateway_listener(port: u16) -> Result<tokio::net::TcpListener> {
    match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
        Ok(listener) => Ok(listener),
        Err(error) if port != 0 && error.kind() == std::io::ErrorKind::AddrInUse => {
            tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .map_err(err)
        }
        Err(error) => Err(format!("Gateway 无法建立监听：{error}")),
    }
}
const CODEX_PROVIDER_FIELDS: &[&str] = &[
    "name",
    "base_url",
    "wire_api",
    "experimental_bearer_token",
    "env_key",
    "env_key_instructions",
    "requires_openai_auth",
    "supports_websockets",
    "auth",
    "http_headers",
    "env_http_headers",
];
const CHATGPT_ACCOUNT_BASE: &str = "https://chatgpt.com/backend-api";
const CHATGPT_CODEX_BASE: &str = "https://chatgpt.com/backend-api/codex";

fn uses_official_codex_route(config: &DocumentMut, active: &str) -> bool {
    active == "openai"
        || active == "xwx_deck"
            && provider_field(config, active, "requires_openai_auth").and_then(Item::as_bool)
                == Some(true)
            && provider_field(config, active, "base_url")
                .and_then(Item::as_str)
                .is_some_and(|url| {
                    matches!(
                        url.trim_end_matches('/'),
                        CHATGPT_ACCOUNT_BASE | CHATGPT_CODEX_BASE | "https://api.openai.com/v1"
                    )
                })
}

fn missing_official_codex_suffix(config: &DocumentMut) -> bool {
    provider_field(config, "xwx_deck", "requires_openai_auth").and_then(Item::as_bool) == Some(true)
        && provider_field(config, "xwx_deck", "base_url")
            .and_then(Item::as_str)
            .is_some_and(|url| url.trim_end_matches('/') == CHATGPT_ACCOUNT_BASE)
}

fn restore_codex_fields(
    source: &str,
    before: &str,
    managed: &str,
    official: bool,
) -> Result<String> {
    let expected = doc(managed)?;
    let previous = doc(before)?;
    // Callers retain the exact source before restoring. A writable malformed
    // target is rebuilt from the known pre-overlay configuration.
    let mut current = doc(source).unwrap_or_else(|_| previous.clone());
    let keys = if official {
        vec!["openai_base_url", "chatgpt_base_url"]
    } else {
        vec![
            "model",
            "model_provider",
            "openai_base_url",
            "chatgpt_base_url",
            "model_context_window",
            "model_catalog_json",
            "web_search",
        ]
    };
    if official {
        if let Some(id) = previous
            .get("model_provider")
            .and_then(Item::as_str)
            .filter(|id| !["openai", "xwx_deck"].contains(id))
        {
            let old = provider_field(&previous, id, "base_url");
            let expected_url = provider_field(&expected, id, "base_url");
            let actual = provider_field(&current, id, "base_url");
            if semantic(old) != semantic(expected_url) {
                if let Some(old) = old {
                    let restored = restored_value(old, actual);
                    set_codex_provider_field(&mut current, id, "base_url", restored);
                }
            }
        }
    }
    let mut fields = vec![];
    for id in ["openai", "xwx_deck"] {
        for key in CODEX_PROVIDER_FIELDS {
            if semantic(provider_field(&previous, id, key))
                != semantic(provider_field(&expected, id, key))
            {
                fields.push((id, *key));
            }
        }
    }
    for key in keys {
        if semantic(previous.get(key)) == semantic(expected.get(key)) {
            continue;
        }
        if let Some(value) = previous.get(key) {
            current[key] = restored_value(value, current.get(key));
        } else {
            current.remove(key);
        }
    }
    for (id, key) in fields {
        if let Some(value) = provider_field(&previous, id, key) {
            let restored = restored_value(value, provider_field(&current, id, key));
            set_codex_provider_field(&mut current, id, key, restored);
        } else if let Some(table) = current
            .get_mut("model_providers")
            .and_then(|p| p.get_mut(id))
            .and_then(Item::as_table_like_mut)
        {
            table.remove(key);
        }
    }
    for id in ["openai", "xwx_deck"] {
        if previous
            .get("model_providers")
            .and_then(|p| p.get(id))
            .is_none()
            && current
                .get("model_providers")
                .and_then(|p| p.get(id))
                .and_then(Item::as_table_like)
                .is_some_and(|t| t.is_empty())
        {
            if let Some(table) = current
                .get_mut("model_providers")
                .and_then(Item::as_table_like_mut)
            {
                table.remove(id);
                if table.is_empty() && previous.get("model_providers").is_none() {
                    current.remove("model_providers");
                }
            }
        }
    }
    if source == managed {
        if !missing_official_codex_suffix(&previous) {
            return Ok(before.into());
        }
        current = previous;
    }
    if missing_official_codex_suffix(&current) {
        set_codex_provider_field(
            &mut current,
            "xwx_deck",
            "base_url",
            value(CHATGPT_CODEX_BASE),
        );
    }
    Ok(current.to_string())
}
fn doc(source: &str) -> Result<DocumentMut> {
    source
        .parse()
        .map_err(|_| "Codex TOML 无法解析，原文件已保留；请在设置中修复配置".into())
}

impl Pilot {
    fn apply_model_target(&mut self, client: &str, input: &Value) -> Result<()> {
        if client == "codex" && !self.settings.codex_models.is_object() {
            self.settings.codex_models = json!({});
        }
        let Some(target) = input.get("expectedProviderId") else {
            return Ok(());
        };
        if !target.is_null()
            && !self
                .settings
                .connections
                .iter()
                .any(|p| Some(p.id.as_str()) == target.as_str())
        {
            return Err("连接不存在".into());
        }
        self.settings.selected[client] = target.clone();
        self.settings.other.insert(
            format!("{client}PreferredMode"),
            json!(if target.is_null() {
                "official"
            } else {
                "compatible"
            }),
        );
        Ok(())
    }
    fn preserve_official_login(&self) -> bool {
        self.settings.codex_enhancements["preserveOfficialLogin"] == true
    }
    pub fn updates_context(&self) -> updates::Updates {
        self.updates.clone()
    }
    pub fn subscription_context(&self) -> subscriptions::Accounts {
        self.subscriptions.clone()
    }
    pub fn official_chatgpt_job(&self) -> official_chatgpt::ReadAccount {
        official_chatgpt::ReadAccount::new(
            self.codex_home(),
            self.subscriptions.official_usage_url(),
            self.data_root(),
        )
    }
    pub fn official_quota_reminder_target(
        &self,
    ) -> Option<(official_chatgpt::ReadAccount, String)> {
        if !self.preserve_official_login() || self.auth_mode() != "chatgpt" {
            return None;
        }
        let provider = self.selected().filter(|p| {
            !p.official
                && !self.codex_native_official(p)
                && !official_accounts::is_official(&p.subscription_account_id)
        })?;
        Some((self.official_chatgpt_job(), provider.display_name.clone()))
    }
    pub fn evaluate_official_quota_reminder(
        &self,
        account: &Value,
        record_reminded: bool,
        force_include_reminded: bool,
    ) -> Value {
        let Some((_, provider_name)) = self.official_quota_reminder_target() else {
            return json!({"eligible":false,"exhausted":false,"shouldRemind":false,"alreadyReminded":false,"reminder":Value::Null});
        };
        let now_sec = (millis() / 1000) as u64;
        let Some((account_key, reset_at)) = official_chatgpt::evaluate_exhaustion(account, now_sec)
        else {
            return json!({"eligible":true,"exhausted":false,"shouldRemind":false,"alreadyReminded":false,"reminder":Value::Null});
        };
        let root = self.data_root();
        let already_reminded =
            official_chatgpt::is_cycle_reminded(&root, &account_key, reset_at, now_sec);
        let should_remind = !already_reminded;
        if record_reminded && should_remind {
            official_chatgpt::mark_cycle_reminded(&root, &account_key, reset_at, now_sec, false);
        }
        let language = self
            .settings
            .language
            .clone()
            .unwrap_or_else(crate::language::system_language);
        let reminder = if should_remind || force_include_reminded {
            official_chatgpt::reminder_payload(&account_key, reset_at, &provider_name, &language)
        } else {
            Value::Null
        };
        json!({
            "eligible": true,
            "exhausted": true,
            "shouldRemind": should_remind,
            "alreadyReminded": already_reminded,
            "reminder": reminder,
        })
    }
    pub fn mark_official_quota_reminded(
        &self,
        account_key: &str,
        reset_at: Option<u64>,
        dismissed: bool,
    ) {
        let now_sec = (millis() / 1000) as u64;
        official_chatgpt::mark_cycle_reminded(
            &self.data_root(),
            account_key,
            reset_at,
            now_sec,
            dismissed,
        );
    }
    pub fn validation_job(&self, input: &Value) -> Result<(PathBuf, Provider, Option<String>)> {
        let provider = self
            .settings
            .connections
            .iter()
            .find(|p| p.id == text(input, "providerId"))
            .cloned()
            .ok_or("连接不存在")?;
        Ok((
            self.root.clone(),
            provider,
            match input.get("model") {
                None => None,
                Some(Value::String(value)) if !value.trim().is_empty() && value.len() <= 512 => {
                    Some(value.trim().to_owned())
                }
                _ => return Err("无效模型名称".into()),
            },
        ))
    }
    pub async fn execute_validation(job: (PathBuf, Provider, Option<String>)) -> Result<Value> {
        clients::validate_provider(job.0, job.1, job.2).await
    }

    fn client_discovery_home(&self) -> Option<PathBuf> {
        let fixture_home =
            if self.isolated && std::env::args().any(|arg| arg == "--rpc" || arg == "--smoke") {
                std::env::var_os("XWX_CLIENT_INSTALLATIONS_TEST_HOME")
                    .map(PathBuf::from)
                    .filter(|path| path.is_absolute() && path.starts_with(&self.root))
            } else {
                None
            };
        self.isolated
            .then(|| fixture_home.unwrap_or_else(|| self.root.join("installations")))
    }
    fn client_discovery(&self) -> client_installations::Discovery {
        let discovery = self
            .client_discovery_home()
            .map(|home| client_installations::Discovery::for_home(&home))
            .unwrap_or_else(client_installations::Discovery::system);
        let locations = client_installations::manual_locations(
            &self.settings.other,
            self.isolated.then_some(self.root.as_path()),
        );
        discovery.with_manual_locations(locations)
    }
    pub fn client_installations_job(&self) -> impl FnOnce() -> Result<Value> + Send + 'static {
        let home = self.client_discovery_home();
        let locations = client_installations::manual_locations(
            &self.settings.other,
            self.isolated.then_some(self.root.as_path()),
        );
        let saved = self
            .settings
            .other
            .get("clientInstallationLocations")
            .cloned();
        move || {
            let discovery = home
                .map(|home| client_installations::Discovery::for_home(&home))
                .unwrap_or_else(client_installations::Discovery::system)
                .with_manual_locations(locations);
            let catalog: Value =
                serde_json::from_str(crate::embedded_assets::clients()?).map_err(err)?;
            Ok(
                json!({"available":true,"clients":catalog.as_array().into_iter().flatten().map(|client|json!({
                "id":client["id"],"installed":discovery.installed(text(client,"id")),
                "modelManagement":client["modelManagement"]==true && discovery.management_supported(text(client,"id")),
                "installationLocation":saved.as_ref().and_then(|locations|locations.get(client_installations::canonical_id(text(client,"id"))))
            })).collect::<Vec<_>>()}),
            )
        }
    }
    fn inspect_client_installation(&self, id: &str, location: &str) -> Result<PathBuf> {
        let catalog: Value =
            serde_json::from_str(crate::embedded_assets::clients()?).map_err(err)?;
        let id = client_installations::canonical_id(id);
        if !catalog.as_array().is_some_and(|rows| {
            rows.iter()
                .any(|row| row["id"] == id && row["modelManagement"] == true)
        }) {
            return Err("暂不支持此客户端的模型配置".into());
        }
        let path = PathBuf::from(location);
        if !path.is_absolute() || !path.is_dir() {
            return Err("请选择已安装的客户端目录".into());
        }
        let path = std::fs::canonicalize(path).map_err(err)?;
        if self.isolated && !path.starts_with(std::fs::canonicalize(&self.root).map_err(err)?) {
            return Err("隔离验证只允许选择本次测试目录中的安装位置".into());
        }
        let discovery = client_installations::Discovery::for_location(&path);
        if !discovery.installed(id) {
            return Err("所选目录未找到对应客户端，请选择已安装的客户端目录".into());
        }
        if !discovery.management_supported(id) {
            return Err("所选客户端版本不支持模型配置，请更新后重试".into());
        }
        Ok(path)
    }
    fn client_configured(&self, client: &str) -> bool {
        if self
            .selected_for(client)
            .is_some_and(|p| !p.base_url.trim().is_empty())
        {
            return true;
        }
        match client {
            "codex" => self.client_codex().ok().flatten().is_some(),
            "claude" => self.official_claude().ok().flatten().is_some(),
            _ => false,
        }
    }
    pub(super) fn client_enabled(&self, client: &str) -> bool {
        self.settings.client_enabled[client]
            .as_bool()
            .unwrap_or_else(|| self.client_configured(client))
    }
    fn model_clients(&self) -> Vec<String> {
        Self::model_clients_from(&self.settings)
    }
    fn model_clients_from(settings: &Settings) -> Vec<String> {
        // Installation discovery is read-only. Only explicit saved enrollment
        // creates model tabs, including on the first run.
        let mut clients = vec![];
        for id in settings
            .other
            .get("modelClients")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let id = client_installations::canonical_id(id).to_owned();
            if !clients.contains(&id) {
                clients.push(id);
            }
        }
        clients
    }
    pub fn open(root: PathBuf) -> Result<Shared> {
        let isolated = std::env::args().any(|a| a == "--pilot-root");
        Self::open_with_isolation(root, isolated)
    }
    fn open_with_isolation(root: PathBuf, isolated: bool) -> Result<Shared> {
        // Isolated verification never discovers live client configuration.
        if !root.is_absolute()
            || root
                .components()
                .any(|p| matches!(p, std::path::Component::ParentDir))
        {
            return Err("必须指定绝对路径的隔离试验目录 --pilot-root".into());
        }
        fs::create_dir_all(&root).map_err(err)?;
        if !same_physical_path(&root)? {
            return Err("试验目录不能经过符号链接".into());
        }
        let marker = root.join(".xwx-rust-pilot");
        if read(&marker)?.is_none() {
            if isolated && fs::read_dir(&root).map_err(err)?.next().is_some() {
                return Err("首次试验必须使用空目录".into());
            }
            write(&marker, "isolated-rust-pilot-v1\n")?;
        } else if read(&marker)?.as_deref() != Some("isolated-rust-pilot-v1\n") {
            return Err("隔离目录标记不匹配".into());
        }
        for name in ["codex", "claude", "traces", "logs"] {
            let path = root.join(name);
            fs::create_dir_all(&path).map_err(err)?;
            if !same_physical_path(&path)? {
                return Err("隔离子目录不能经过符号链接".into());
            }
        }
        let lock_path = root.join("pilot.lock");
        if lock_path.exists() && !same_physical_path(&lock_path)? {
            return Err("目录锁不能经过符号链接".into());
        }
        let mut lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)
            .map_err(err)?;
        native_auth::acquire_root_lock(&root, &lock)?;
        lock.set_len(0).map_err(err)?;
        use std::io::Write;
        lock.write_all(std::process::id().to_string().as_bytes())
            .map_err(err)?;
        if root.join(native_auth::LEASE).exists() {
            fs::remove_file(root.join(native_auth::LEASE)).map_err(err)?;
        }
        credentials::register(&root, isolated)?;
        // Failure to stop a legacy helper must not prevent opening the app.
        // Recovery retries this action and retains a truthful partial result.
        let _ = legacy_helper::preflight(&root, true);
        credentials::migrate_documents(&root)?;
        let settings_source = read(&root.join("settings.json"))?;
        let (settings, settings_problem) = match settings_source.clone() {
            Some(source) => match (|| -> Result<Settings> {
                let mut value: Value = serde_json::from_str(&source).map_err(err)?;
                if value.get("traceWarningGB").is_some() {
                    value
                        .as_object_mut()
                        .ok_or("设置不是对象")?
                        .remove("traceWarningGb");
                }
                if value.get("nativeMigrationVersion").is_none() {
                    let backup = root.join("settings-before-native-migration.json");
                    if !backup.exists() {
                        write(&backup, &source)?;
                    }
                }
                if value.get("connections").is_none() {
                    if let Some(registry) = value
                        .get("providers")
                        .cloned()
                        .filter(|r| r["connections"].is_array())
                    {
                        value["connections"] = registry["connections"].clone();
                        value["selected"] = registry["selected"].clone();
                        let backup = root.join("settings-before-native-migration.json");
                        if !backup.exists() {
                            write(&backup, &source)?;
                        }
                    }
                }
                if value.get("nativeMigrationVersion").is_none() {
                    extension::migrate(&root, &mut value)?;
                    let remembered = value["selected"].clone();
                    for (client, mode) in [
                        ("codex", "codexPreferredMode"),
                        ("claude", "claudePreferredMode"),
                    ] {
                        if value[mode] == "official" {
                            value["selected"][client] = Value::Null;
                        }
                    }
                    value["rememberedProviderIds"] = remembered;
                    if value.get("traceDesiredEnabled").is_none() {
                        value["traceDesiredEnabled"] = json!(
                            value["tracingEnabled"] == true && value["gatewayPaused"] != true
                        );
                    }
                    value["nativeMigrationInputSha256"] = json!(storage::digest(source.as_bytes()));
                    value["nativeMigrationVersion"] = json!(1);
                }
                let mut settings: Settings = serde_json::from_value(value).map_err(err)?;
                extension::normalize_settings(&mut settings);
                Ok(settings)
            })() {
                Ok(settings) => (settings, None),
                Err(_) => (
                    Settings::default(),
                    Some("设置文件损坏，原文件已保留；修复前不会覆盖连接与选择".into()),
                ),
            },
            None => (Settings::fresh(), None),
        };
        let trace_root = Self::directory(&root, &settings.trace_root, "traces")?;
        let initial_log_root = if settings.log_root.is_empty() {
            root.join("logs")
        } else {
            PathBuf::from(&settings.log_root)
        };
        let app_diagnostics = app_diagnostics::Log::new(initial_log_root);
        let store = storage::TraceStore::open_background(
            trace_root,
            (settings.trace_warning_gb * 1024.0f64.powi(3)) as u64,
            settings.trace_auto_cleanup,
            &root,
        )?;
        {
            let mut trace_store = store.lock().map_err(err)?;
            trace_store.usage_only = settings.trace_usage_only();
            trace_store.theme = settings.theme.clone();
            trace_store.language = settings
                .language
                .clone()
                .unwrap_or_else(crate::language::system_language);
        }
        let settings_intent_snapshot =
            serde_json::from_str(&Self::settings_document(&settings)?).map_err(err)?;
        let mut pilot = Self {
            reset_pending: false,
            catalog_generation: 0,
            catalog_repair_generation: 0,
            state_revision: std::sync::Mutex::new((0, Value::Null)),
            subscriptions: subscriptions::Accounts::open(&root, isolated, app_diagnostics.clone())?,
            updates: updates::Updates::new(root.clone()),
            app_diagnostics,
            extension: extension::State::new(&root, isolated),
            metadata: metadata::Metadata::new(root.clone(), isolated)?,
            root,
            isolated,
            settings,
            gateway: None,
            count: Arc::new(AtomicU64::new(0)),
            activity_sequence: Arc::new(AtomicU64::new(0)),
            lock,
            store,
            dashboard: None,
            settings_intent_snapshot: std::sync::Mutex::new(settings_intent_snapshot),
            settings_source: std::sync::Mutex::new(settings_source),
            import_previews: Default::default(),
            settings_problem,
            recovery_problem: None,
            renderer_preferences_problem: None,
            background_cache: std::sync::Mutex::new(None),
            config_error_cache: std::sync::Mutex::new(None),
        };
        pilot.recovery_problem = pilot.recover_runtime().err();
        if let Err(error) = pilot.prepare_desktop_partition() {
            pilot.recovery_problem = Some(match pilot.recovery_problem.take() {
                Some(previous) => format!("{previous}；{error}"),
                None => error,
            });
        }
        if pilot.settings_problem.is_none() {
            pilot
                .settings
                .other
                .entry("nativeMigrationVersion")
                .or_insert(json!(1));
            pilot.persist()?;
        }
        Ok(Arc::new(Mutex::new(pilot)))
    }
    pub fn data_root(&self) -> PathBuf {
        self.root.clone()
    }
    pub fn subscription_notices(&self) -> tokio::sync::broadcast::Receiver<Value> {
        self.subscriptions.pool.subscribe_notices()
    }
    pub fn renderer_preferences_context(&self) -> (PathBuf, Vec<String>) {
        (
            self.root.clone(),
            crate::renderer_preferences::keys(
                self.settings.connections.iter().map(|p| p.id.clone()),
                &self.config_path(),
            ),
        )
    }
    pub fn renderer_preferences_problem(&mut self, problem: &str) {
        self.renderer_preferences_problem = Some(problem.to_owned());
    }
    #[cfg(feature = "update-validation")]
    pub fn update_validation_history(&self, seed: bool) -> Result<Value> {
        crate::update_validation::guard_root(&self.root)?;
        let mut store = self.store.lock().map_err(err)?;
        if seed {
            store.append(json!({"id":"update-retained-trace","source":"codex-cli","startedAt":"2026-10-29T00:00:00Z","request":{"model":"update-fixture","body":{"input":"Retained update request 正文😀"}},"response":{"statusCode":200,"body":{"output_text":"Retained update response 正文😀".repeat(2048)}},"usage":{"inputTokens":3,"outputTokens":4,"totalTokens":7}}),"update-integrity-fixture")?;
        }
        Ok(store.state(false))
    }
    pub fn trace_root(&self) -> PathBuf {
        if self.settings.trace_root.is_empty() {
            self.root.join("traces")
        } else {
            PathBuf::from(&self.settings.trace_root)
        }
    }
    pub fn log_root(&self) -> PathBuf {
        if self.settings.log_root.is_empty() {
            self.root.join("logs")
        } else {
            PathBuf::from(&self.settings.log_root)
        }
    }
    pub fn device_id(&self) -> String {
        app_diagnostics::device_id(&self.root)
    }
    pub fn record_rpc_error(&self, method: &str, error: &str) {
        self.app_diagnostics
            .record("rpc", method, "error", error, json!({ "method": method }));
    }
    fn redacted_provider_summary(provider: &Provider) -> Value {
        json!({
            "id": provider.id,
            "displayName": app_diagnostics::redact_text(&provider.display_name),
            "preset": provider.provider_preset,
            "adapter": provider.adapter,
            "host": app_diagnostics::redact_host(&provider.base_url),
            "apiFormat": provider.codex_api_format,
            "hasToken": !provider.bearer_token.trim().is_empty(),
            "isSubscription": !provider.subscription_account_id.is_empty(),
            "codexModel": provider.codex_model,
            "claudeModels": provider.claude_models,
        })
    }
    pub fn diagnostic_bundle(&self, context: Value) -> Value {
        let update_state = self.updates.state();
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
        let portable = update_state["portable"] == true;
        let sanitized_update = json!({
            "status": update_state["status"],
            "currentVersion": update_state["currentVersion"],
            "targetVersion": update_state["targetVersion"],
            "channel": update_state["channel"],
            "portable": portable,
            "error": update_state["error"].as_str().map(app_diagnostics::redact_text),
            "lastInstallError": update_state["lastInstallError"].as_str().map(app_diagnostics::redact_text),
        });
        let (sessions, traces, storage_bytes, retention_notice, read_problem) = {
            let store = self.store.lock().unwrap();
            let (sessions, traces, bytes) = store.totals();
            (
                sessions,
                traces,
                bytes,
                store.retention_notice.clone(),
                store.read_problem.clone(),
            )
        };
        let config_error = self.cached_config_error();
        let post_stop_warning = self
            .settings
            .other
            .get("postStopWarning")
            .and_then(Value::as_str)
            .map(app_diagnostics::redact_text);
        let claude_desktop_sync_warning = self.settings.claude_desktop["syncWarning"]
            .as_str()
            .map(app_diagnostics::redact_text);
        let mut problems = serde_json::Map::new();
        for (key, value) in [
            (
                "settingsProblem",
                self.settings_problem
                    .as_deref()
                    .map(app_diagnostics::redact_text),
            ),
            (
                "recoveryProblem",
                self.recovery_problem
                    .as_deref()
                    .map(app_diagnostics::redact_text),
            ),
            (
                "rendererPreferencesProblem",
                self.renderer_preferences_problem
                    .as_deref()
                    .map(app_diagnostics::redact_text),
            ),
            ("postStopWarning", post_stop_warning),
            ("claudeDesktopSyncWarning", claude_desktop_sync_warning),
            (
                "storeReadProblem",
                read_problem.as_deref().map(app_diagnostics::redact_text),
            ),
            (
                "traceStorageNotice",
                retention_notice
                    .as_deref()
                    .map(app_diagnostics::redact_text),
            ),
            (
                "configError",
                config_error.as_deref().map(app_diagnostics::redact_text),
            ),
        ] {
            if let Some(text) = value.filter(|s| !s.trim().is_empty()) {
                problems.insert(key.into(), json!(text));
            }
        }
        let last_error = self
            .recovery_problem
            .as_deref()
            .or(self.settings_problem.as_deref())
            .or(self.renderer_preferences_problem.as_deref())
            .or(read_problem.as_deref())
            .or(config_error.as_deref())
            .map(app_diagnostics::redact_text);
        let active = self.gateway.is_some();
        let mut clients = vec![
            json!({
                "id": "claude-cli",
                "label": "Claude",
                "enabled": self.client_enabled("claude"),
                "status": if self.gateway.as_ref().is_some_and(|g| g.claude.is_some()) { "taken" } else { "idle" },
            }),
            json!({
                "id": "codex-cli",
                "label": "ChatGPT",
                "enabled": self.client_enabled("codex"),
                "status": if self.gateway.as_ref().is_some_and(|g| g.codex_managed) { "taken" } else { "idle" },
            }),
        ];
        let routes = self.generic_routes();
        let mut generic_active = serde_json::Map::new();
        for (id, v) in self
            .settings
            .other
            .get("clientRoutes")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            let enabled = v["enabled"] != false;
            let automatic = client_wiring::automatic_client(id);
            let listening = active && routes.contains_key(id);
            let wired = listening
                && (!automatic || self.root.join(format!("client-wiring-{id}.json")).exists());
            let skipped = listening && automatic && !wired;
            clients.push(json!({
                "id": id,
                "label": ingress::label(id),
                "enabled": enabled,
                "status": if !enabled { "off" } else if skipped { "skipped" } else if wired { "taken" } else { "idle" },
            }));
            let provider = self
                .settings
                .connections
                .iter()
                .find(|p| p.id == text(v, "providerId"));
            generic_active.insert(
                id.clone(),
                json!({
                    "enabled": enabled,
                    "providerId": text(v, "providerId"),
                    "displayName": provider.map(|p| app_diagnostics::redact_text(&p.display_name)),
                    "preset": provider.map(|p| p.provider_preset.as_str()),
                    "host": provider.and_then(|p| app_diagnostics::redact_host(&p.base_url)),
                    "model": text(v, "model"),
                }),
            );
        }
        let codex_selected = self.selected_for("codex").map(|p| {
            let mut summary = Self::redacted_provider_summary(p);
            summary["enabled"] = json!(self.client_enabled("codex"));
            summary
        });
        let claude_selected = self.selected_for("claude").map(|p| {
            let mut summary = Self::redacted_provider_summary(p);
            summary["enabled"] = json!(self.client_enabled("claude"));
            summary
        });
        let active_routes = json!({
            "codex": codex_selected.unwrap_or_else(|| json!({
                "official": true,
                "enabled": self.client_enabled("codex"),
                "model": self.settings.codex_models["official"],
            })),
            "claude": claude_selected.unwrap_or_else(|| json!({
                "official": true,
                "enabled": self.client_enabled("claude"),
                "claudeModels": self.settings.claude_models,
            })),
            "generic": generic_active,
        });
        let providers: Vec<Value> = self
            .settings
            .connections
            .iter()
            .map(Self::redacted_provider_summary)
            .collect();
        let switching = self.settings.other.get("serviceSwitching");
        let switching_summary = |client: &str| {
            let entry = switching.and_then(|s| s.get(client));
            json!({
                "enabled": entry.and_then(|e| e.get("enabled")).and_then(Value::as_bool).unwrap_or(false),
                "fallbackCount": entry
                    .and_then(|e| e.get("services"))
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len),
            })
        };
        let channel = crate::edition::ops_update_channel(&self.root);
        let ops_configured = crate::edition::ops_configured(&self.root);
        let codex_candidates = self.subscriptions.official_candidate_diagnostics();
        let proxy_vars = app_diagnostics::proxy_env_summary();
        json!({
            "schemaVersion": 1,
            "generatedAt": storage::iso(millis()),
            "deviceId": self.device_id(),
            "appVersion": env!("CARGO_PKG_VERSION"),
            "platform": platform,
            "arch": arch,
            "portable": portable,
            "osVersion": app_diagnostics::os_version(),
            "updateChannel": channel,
            "opsConfigured": ops_configured,
            "traceActive": active,
            "modelClients": self.model_clients(),
            "runtime": {
                "traceActive": active,
                "gatewayPort": self.gateway.as_ref().map(|g| g.port),
                "activeRequests": self.gateway.as_ref().map(|g| g.activity.count()).unwrap_or(0),
                "waitingTools": self.gateway.as_ref().map(|g| g.activity.waiting_tools()).unwrap_or(0),
                "readiness": {
                    "proxyListening": active,
                    "claudeConfigReady": self.gateway.as_ref().is_some_and(|g| g.claude.is_some()),
                    "codexConfigReady": self.gateway.as_ref().is_some_and(|g| g.codex_managed),
                },
                "sessions": sessions,
                "traces": traces,
                "storageBytes": storage_bytes,
                "storageText": format_bytes(storage_bytes),
                "traceUsageOnly": self.settings.trace_usage_only(),
                "traceDetailLimitGB": self.settings.trace_detail_limit_gb(),
                "traceAutoCleanup": self.settings.trace_auto_cleanup,
                "language": self.settings.language.clone().unwrap_or_else(crate::language::system_language),
                "theme": self.settings.theme,
                "automaticUpdates": self.settings.automatic_updates,
                "startupEnabled": self.settings.startup_enabled,
                "isolated": self.isolated,
                "directories": {
                    "dataRoot": app_diagnostics::redact_path(&self.root),
                    "traceRoot": app_diagnostics::redact_path(&self.trace_root()),
                    "logRoot": app_diagnostics::redact_path(&self.log_root()),
                },
                "problems": problems,
            },
            "clients": clients,
            "activeRoutes": active_routes,
            "providers": providers,
            "features": {
                "preserveOfficialLogin": self.settings.codex_enhancements["preserveOfficialLogin"] != false,
                "unifySessionHistory": self.settings.codex_enhancements["unifySessionHistory"] == true,
                "pendingHistoryRestore": self.settings.codex_enhancements["pendingHistoryRestore"] == true,
                "claudeDesktopSync": self.settings.claude_desktop["syncEnabled"] == true,
                "serviceSwitching": {
                    "codex": switching_summary("codex"),
                    "claude": switching_summary("claude"),
                },
            },
            "environment": {
                "proxyVars": proxy_vars,
                "codexCandidateCount": codex_candidates.len(),
            },
            "codexCandidates": codex_candidates,
            "updateState": sanitized_update,
            "lastError": last_error,
            "context": app_diagnostics::redact_value(context),
            "recentEvents": self.app_diagnostics.recent_events(80),
            "recentUpstreamErrors": self.app_diagnostics.recent_upstream_errors(40),
        })
    }
    pub fn set_official_codex_location(&mut self, location: Option<&str>) -> Result<Value> {
        let mut locations = self
            .settings
            .other
            .get("clientInstallationLocations")
            .cloned()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        let saved_location = match location.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => {
                let candidate = PathBuf::from(raw);
                if !candidate.is_absolute() || (!candidate.is_dir() && !candidate.is_file()) {
                    return Err("请选择有效的 Codex 安装目录或 codex 可执行文件".into());
                }
                if self.isolated {
                    let allowed = candidate
                        .canonicalize()
                        .ok()
                        .zip(self.root.canonicalize().ok())
                        .is_some_and(|(path, root)| path.starts_with(root));
                    if !allowed {
                        return Err("隔离模式下只能选择隔离目录内的程序位置".into());
                    }
                }
                let mut probe = std::collections::BTreeMap::new();
                probe.insert("codex".to_owned(), candidate.clone());
                let found = client_installations::Discovery::for_home(&self.root)
                    .with_manual_locations(probe)
                    .codex_executables();
                if found.is_empty() {
                    return Err(
                        "所选位置未找到可用的 Codex 命令行接口（codex.exe / resources/codex.exe），请勿直接选择 ChatGPT.exe 界面程序"
                            .into(),
                    );
                }
                let normalized = candidate.to_string_lossy().into_owned();
                locations["codex"] = json!(normalized);
                self.app_diagnostics.record(
                    "official-auth",
                    "manual_codex_location_set",
                    "info",
                    "已手动设置 Codex 官方账号接口位置",
                    json!({"location": app_diagnostics::redact_path(&candidate)}),
                );
                Some(normalized)
            }
            None => {
                locations.as_object_mut().unwrap().remove("codex");
                None
            }
        };
        self.settings
            .other
            .insert("clientInstallationLocations".into(), locations);
        self.persist()?;
        Ok(json!({ "location": saved_location }))
    }
    fn default_claude_dir(&self) -> PathBuf {
        self.resolve_claude_directory("")
    }
    fn claude_dir(&self) -> PathBuf {
        self.resolve_claude_directory(&self.settings.claude_config_dir)
    }
    fn resolve_claude_directory(&self, persisted: &str) -> PathBuf {
        let environment = std::env::var("CLAUDE_CONFIG_DIR").ok();
        let fallback = if self.isolated {
            self.root.join("claude")
        } else {
            Self::home().join(".claude")
        };
        claude_directory::resolve(self.isolated, environment.as_deref(), persisted, &fallback)
    }
    fn home() -> PathBuf {
        std::env::var_os(if cfg!(target_os = "windows") {
            "USERPROFILE"
        } else {
            "HOME"
        })
        .map(PathBuf::from)
        .unwrap_or_default()
    }
    fn codex_home(&self) -> PathBuf {
        Self::codex_home_for(&self.root, self.isolated)
    }
    fn codex_home_for(root: &Path, isolated: bool) -> PathBuf {
        if isolated {
            root.join("codex")
        } else {
            std::env::var("CODEX_HOME")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| Self::home().join(".codex"))
        }
    }
    #[allow(dead_code)]
    pub(crate) fn codex_feedback_files(&self) -> Option<Vec<PathBuf>> {
        let store = self.store.lock().ok()?;
        if store.usage_only || store.limit == 0 || store.read_problem.is_some() {
            return None;
        }
        Some(store.recent_codex_files())
    }
    pub(crate) fn config_path(&self) -> PathBuf {
        self.codex_home().join("config.toml")
    }
    fn config(&self) -> Result<DocumentMut> {
        doc(&read(&self.config_path())?.unwrap_or_default())
    }
    fn selected(&self) -> Option<&Provider> {
        self.settings.selected["codex"]
            .as_str()
            .and_then(|id| self.settings.connections.iter().find(|p| p.id == id))
    }
    fn generic_routes(&self) -> std::collections::BTreeMap<String, Provider> {
        self.settings
            .other
            .get("clientRoutes")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(id, v)| ingress::valid_client(id) && v["enabled"] != false)
            .filter_map(|(id, v)| {
                self.settings
                    .connections
                    .iter()
                    .find(|p| p.id == text(v, "providerId"))
                    .map(|p| {
                        let mut p = p.clone();
                        p.codex_model = text(v, "model").into();
                        (id.clone(), p)
                    })
            })
            .collect()
    }
    fn disabled_clients(&self) -> std::collections::BTreeSet<String> {
        let mut disabled = ["codex", "claude"]
            .into_iter()
            .filter(|client| !self.client_enabled(client))
            .map(str::to_string)
            .collect::<std::collections::BTreeSet<_>>();
        disabled.extend(
            self.settings
                .other
                .get("clientRoutes")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter(|(id, route)| ingress::valid_client(id) && route["enabled"] == false)
                .map(|(id, _)| id.clone()),
        );
        disabled
    }
    pub fn update_state(&self) -> Value {
        self.updates.state()
    }
    pub fn trace_events(&self) -> Result<tokio::sync::broadcast::Receiver<String>> {
        Ok(self.store.lock().map_err(err)?.events.subscribe())
    }
    pub fn trace_resource_counts(&self) -> Result<Value> {
        Ok(self.store.lock().map_err(err)?.resource_counts())
    }
    pub fn automatic_update_eligible(&self) -> bool {
        if !self.settings.automatic_updates {
            return false;
        }
        let state = self.updates.state();
        !self.updates.is_declined(text(&state, "targetVersion"))
    }
    pub fn request_busy(&self) -> bool {
        self.gateway.as_ref().is_some_and(|g| g.activity.busy())
    }
    #[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
    pub fn activity_sequence(&self) -> u64 {
        self.activity_sequence.load(Ordering::Relaxed)
    }
    async fn providers(&self) -> Value {
        // Keep saved models and explicit selections, but do not offer an API
        // subscription whose authorization was never added or was signed out.
        let mut connections = Vec::new();
        for provider in &self.settings.connections {
            let id = &provider.subscription_account_id;
            if !id.is_empty()
                && subscription_routing::group(id) == "chatgpt"
                && !self.subscriptions.has_api_authorization(id).await
            {
                continue;
            }
            let official = official_accounts::is_official(id);
            if official && !self.subscriptions.has_official_registration(id).await {
                continue;
            }
            let mut connection = json!(provider);
            connection["clientRoutes"] = json!({"codex":self.client_route(provider,"codex"),"claude":self.client_route(provider,"claude")});
            if official {
                connection["codexNativeOfficial"] = json!(self.codex_native_official(provider));
            }
            if !id.is_empty() {
                connection["codexNativeAuth"] = json!(native_auth::available(provider));
            }
            connections.push(connection);
        }
        json!({"version":1,"identityVersion":2,"connections":connections,"selected":self.settings.selected,"active":self.settings.selected,"warning":self.settings_problem})
    }
    fn cached_config_error(&self) -> Option<String> {
        let path = self.config_path();
        let meta = fs::symlink_metadata(&path).ok();
        let exists = meta.is_some();
        let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified = meta.as_ref().and_then(|m| m.modified().ok());
        let stable = !exists
            || modified
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .is_some_and(|age| age > Duration::from_secs(1));
        if stable {
            if let Ok(guard) = self.config_error_cache.lock() {
                if let Some(entry) = guard.as_ref() {
                    if entry.path == path
                        && entry.exists == exists
                        && entry.len == len
                        && entry.modified == modified
                    {
                        return entry.error.clone();
                    }
                }
            }
        }
        let error = self.config().err();
        if let Ok(mut guard) = self.config_error_cache.lock() {
            *guard = Some(CachedConfigError {
                path,
                exists,
                len,
                modified,
                error: error.clone(),
            });
        }
        error
    }
    pub fn state(&self) -> Value {
        let active = self.gateway.is_some();
        let (sessions, count, bytes, history_revision, retention_notice, read_problem) = {
            let store = self.store.lock().unwrap();
            let (sessions, count, bytes) = store.totals();
            (
                sessions,
                count,
                bytes,
                store.history_revision,
                store.retention_notice.clone(),
                store.read_problem.clone(),
            )
        };
        let mut state = json!({"waitingTools":self.gateway.as_ref().map(|g|g.activity.waiting_tools()).unwrap_or(0),"activeRequests":self.gateway.as_ref().map(|g|g.activity.count()).unwrap_or(0),"tracingEnabled":active,"readiness":{"startupPhase":"ready","proxyListening":active,"recordingEnabled":active,"claudeConfigReady":self.gateway.as_ref().is_some_and(|g|g.claude.is_some()),"claudeRouteReady":self.gateway.as_ref().is_some_and(|g|g.claude.is_some()),"codexConfigReady":self.gateway.as_ref().is_some_and(|g|g.codex_managed),"codexRouteReady":self.gateway.as_ref().is_some_and(|g|g.codex_managed),"codexGatewayEnabled":self.gateway.as_ref().is_some_and(|g|g.codex_managed)},
          "applicationResetArchives":true,
          "traceHistoryRevision":history_revision,
          "localBaseUrl":self.gateway.as_ref().map(|g|format!("http://127.0.0.1:{}",g.port)),"traceRoot":self.trace_root(),"logRoot":self.log_root(),"claudeConfigDir":self.claude_dir(),"claudeConfigPath":self.claude_path(),
          "backgroundGatewayActive":active,"backgroundGatewayAction":if active {Some("close")} else {None},"chatGptRestartRecommended":false,
          "codexModelCatalogManaged":self.client_enabled("codex")&&self.selected().is_some_and(publishes_codex_catalog),
          "sessions":sessions,"traces":count,"storageText":format_bytes(bytes),"traceStorageBytes":bytes,"traceWarningGB":self.settings.trace_warning_gb,"traceUsageOnly":self.settings.trace_usage_only(),"traceDetailLimitGB":self.settings.trace_detail_limit_gb(),"traceAutoCleanup":self.settings.trace_auto_cleanup,"traceStorageNotice":retention_notice,
          "clients":[{"id":"claude-cli","label":"Claude","enabled":self.client_enabled("claude"),"status":if self.gateway.as_ref().is_some_and(|g|g.claude.is_some()){"taken"}else{"idle"},"statusText":if self.gateway.as_ref().is_some_and(|g|g.claude.is_some()){"追踪中"}else{"待命"},"detail":if self.gateway.as_ref().is_some_and(|g|g.claude.is_some()){"客户端请求正在追踪"}else{"客户端直连"}},{"id":"codex-cli","label":"ChatGPT","enabled":self.client_enabled("codex"),"status":if self.gateway.as_ref().is_some_and(|g|g.codex_managed){"taken"}else{"idle"},"statusText":if self.gateway.as_ref().is_some_and(|g|g.codex_managed){"追踪中"}else{"待命"},"detail":if self.gateway.as_ref().is_some_and(|g|g.codex_managed){"客户端请求正在追踪"}else{"客户端直连"}}],
          "metadata":self.metadata.state(),"lastError":self.settings_problem.clone().or_else(||self.recovery_problem.clone()).or_else(||self.renderer_preferences_problem.clone()).or_else(||self.settings.other.get("postStopWarning").and_then(Value::as_str).map(str::to_string)).or_else(||self.settings.claude_desktop["syncWarning"].as_str().map(str::to_string)).or(read_problem).or_else(||self.cached_config_error()),"theme":self.settings.theme,"language":self.settings.language.clone().unwrap_or_else(crate::language::system_language),"automaticUpdates":self.settings.automatic_updates,"traceAppearance":self.trace_appearance(),"startup":{"enabled":self.settings.startup_enabled,"desiredEnabled":self.settings.startup_enabled,"supported":!self.isolated&&cfg!(any(target_os="macos",target_os="windows")),"launchHidden":true,"warning":if self.isolated {Some("隔离验证不注册系统登录项")}else{None}},"update":self.update_state()});
        if let Some(rows) = state["clients"].as_array_mut() {
            let routes = self.generic_routes();
            for (id, v) in self
                .settings
                .other
                .get("clientRoutes")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                let enabled = v["enabled"] != false;
                let automatic = client_wiring::automatic_client(id);
                let listening = active && routes.contains_key(id);
                let wired = listening
                    && (!automatic || self.root.join(format!("client-wiring-{id}.json")).exists());
                let skipped = listening && automatic && !wired;
                rows.push(json!({"id":id,"label":ingress::label(id),"enabled":enabled,
                    "status":if !enabled {"off"} else if skipped {"skipped"} else if wired {"taken"} else {"idle"},
                    "statusText":if !enabled {"已暂停"} else if skipped {"未接管"} else if wired && automatic {"追踪中"} else if wired {"入口已就绪"} else {"待命"},
                    "detail":if skipped {"未检测到客户端，原配置保留"} else if wired && automatic {"客户端请求正在追踪"} else if wired {"将接入地址填入客户端后开始捕获"} else {"客户端直连"}}));
            }
        }
        if !active {
            let clients = [("codex", "ChatGPT"), ("claude", "Claude")]
                .into_iter()
                .filter(|(client, _)| {
                    self.client_enabled(client)
                        && self
                            .selected_for(client)
                            .is_some_and(|p| self.needs_gateway(p, client))
                })
                .map(|(_, label)| label)
                .collect::<Vec<_>>();
            if !clients.is_empty() {
                state["connectionNotice"] = json!({"message":"当前模型需要开启 Trace","description":format!("{} 的所选第三方连接需要通过 Deck 转发。模型选择和登录设置已保留，开启 Trace 后可继续使用。",clients.join("、")),"type":"info","action":"start-trace","actionLabel":"开启 Trace"});
            }
        }
        // A read of unchanged state must not create a broadcast storm. Revision
        // advances only when a complete snapshot changes, under the same lock.
        if let Ok(mut revision) = self.state_revision.lock() {
            if revision.1 != state {
                revision.0 += 1;
                revision.1 = state.clone();
            }
            state["revision"] = json!(revision.0);
        }
        state
    }
    pub fn state_revision(&self) -> u64 {
        self.state_revision.lock().map(|r| r.0).unwrap_or(0)
    }
    pub fn omit_cached_background(state: &mut Value) {
        if let Some(appearance) = state
            .get_mut("traceAppearance")
            .and_then(Value::as_object_mut)
        {
            if appearance
                .get("customImageUrl")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
            {
                appearance.remove("customImageUrl");
                appearance.insert("customImageUnchanged".into(), json!(true));
            }
        }
    }
    /// Lightweight state broadcast for Trace capture events: omits multi-MB
    /// Base64 custom background payloads already cached in the renderer.
    pub fn state_for_capture(&self) -> Value {
        let mut state = self.state();
        Self::omit_cached_background(&mut state);
        state
    }
    fn owns_codex_resume_alias(&self, current: &DocumentMut) -> Result<bool> {
        if self.gateway.as_ref().is_some_and(|g| {
            doc(&g.managed).is_ok_and(|expected| {
                CODEX_PROVIDER_FIELDS.iter().all(|key| {
                    semantic(provider_field(current, "xwx_deck", key))
                        == semantic(provider_field(&expected, "xwx_deck", key))
                })
            })
        }) {
            return Ok(true);
        }
        let Some(source) = read(&self.root.join("codex-direct.json"))? else {
            return Ok(false);
        };
        let ledger: Value = serde_json::from_str(&source).map_err(err)?;
        let before = doc(text(&ledger, "before"))?;
        let expected = doc(text(&ledger, "managed"))?;
        let owned = ledger["providerIds"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|id| id == "xwx_deck"))
            && (ledger["resumeAlias"] == true
                || before
                    .get("model_providers")
                    .and_then(|t| t.get("xwx_deck"))
                    .is_none());
        Ok(owned
            && CODEX_PROVIDER_FIELDS.iter().all(|key| {
                semantic(provider_field(current, "xwx_deck", key))
                    == semantic(provider_field(&expected, "xwx_deck", key))
            }))
    }
    fn codex_snapshot(&self) -> Result<Value> {
        let d = self.config()?;
        let provider = d
            .get("model_provider")
            .and_then(Item::as_str)
            .unwrap_or("openai");
        let model = d.get("model").and_then(Item::as_str).unwrap_or("");
        let base = d
            .get("model_providers")
            .and_then(|t| t.get(provider))
            .and_then(|p| p.get("base_url"))
            .and_then(Item::as_str)
            .or_else(|| {
                (provider == "openai")
                    .then(|| d.get("openai_base_url").and_then(Item::as_str))
                    .flatten()
            })
            .unwrap_or("");
        let selected = self.selected();
        let codex_trace_active = self.gateway.as_ref().is_some_and(|g| g.codex_managed);
        let using_selected = selected.is_some_and(|p| {
            provider == "xwx_deck" && codex_trace_active
                || provider == "openai"
                    && self.preserve_official_login()
                    && !self.codex_native_official(p)
                    && codex_trace_active
                || !self.needs_gateway(p, "codex")
                    && (provider == p.codex_provider_id
                        || provider == p.id
                        || provider == "xwx_deck")
        });
        // A native official account writes directly to the Codex model field.
        // Read that explicit external selection instead of the older value
        // remembered in this connection.
        let selected_native_official =
            provider == "openai" && selected.is_some_and(|p| self.codex_native_official(p));
        let selected_model = if using_selected || selected_native_official {
            model.to_string()
        } else {
            selected.map(|p| p.codex_model.clone()).unwrap_or_default()
        };
        let route = selected.map(|p| {
            let mut effective = p.clone();
            effective.codex_model = selected_model.clone();
            self.client_route(&effective, "codex")
        }).unwrap_or_else(||json!({"traceRequired":false,"reason":"none","directSupported":true,"model":model,"wire":"responses"}));
        let foreign_resume_alias = provider_field(&d, "xwx_deck", "base_url")
            .and_then(Item::as_str)
            .is_some_and(local_codex_endpoint)
            && !self.owns_codex_resume_alias(&d)?;
        let direct_ledger = read(&self.root.join("codex-direct.json"))?
            .map(|source| serde_json::from_str::<Value>(&source).map_err(err))
            .transpose()?;
        let stale_root = stale_codex_root_override(
            &d,
            &codex_resume_origins(
                &d,
                direct_ledger.as_ref(),
                selected.map(|p| p.base_url.as_str()),
            )?,
        );
        let owned_provider = !foreign_resume_alias
            && !stale_root
            && (provider == "openai"
                || provider == "xwx_deck"
                || self.settings.connections.iter().any(|p| {
                    (provider == p.codex_provider_id || provider == p.id)
                        && base == Self::provider_api_root(p)
                }));
        Ok(extension::codex_snapshot(
            json!({"traceRequired":route["traceRequired"],"traceRequirementReason":route["reason"],"directSupported":route["directSupported"],"model":route["model"],"wire":route["wire"],"configPath":self.config_path(),"authPath":self.codex_home().join("auth.json"),"exists":self.config_path().exists(),"mode":if using_selected{"compatible"}else{"official"},"authMode":self.auth_mode(),"activeProvider":provider,"activeBaseUrl":base,"officialModel":if !using_selected{model}else{""},"modelCatalogSource":if d.get("model_catalog_json").and_then(Item::as_str).is_some_and(|p|Path::new(p)==self.codex_home().join(crate::edition::config::CATALOG_FILE)){"compatible"}else{"none"},"configOwnership":if !self.config_path().exists() || owned_provider {"deck"} else {"external"},
          "modelContextWindow":if selected_native_official {d.get("model_context_window").and_then(Item::as_integer).and_then(|n|u64::try_from(n).ok()).filter(|n|*n>0)}else{selected.map(|p|p.codex_context_window).filter(|n|*n>0).or_else(||if selected.is_none(){d.get("model_context_window").and_then(Item::as_integer).and_then(|n|u64::try_from(n).ok()).filter(|n|*n>0)}else{None})},
          "officialCodexPathMissing":!codex_trace_active && provider == "xwx_deck" && missing_official_codex_suffix(&d),
          "compatible":{"provider":selected.map(|p|p.display_name.as_str()).unwrap_or(""),"model":selected_model,"baseUrl":selected.map(|p|p.base_url.as_str()).unwrap_or(""),"bearerToken":selected.map(|p|p.bearer_token.as_str()).unwrap_or("")}}),
        ))
    }
    fn remember_subscription_route(&self, client: &str, source: &str) -> Result<()> {
        use sha2::{Digest, Sha256};
        write(
            &self.root.join(format!("subscription-{client}-route.json")),
            &format!("{:x}", Sha256::digest(source.as_bytes())),
        )
    }
    fn write_direct(&self, _takeover: bool) -> Result<()> {
        file_write::retry_external_edit(|| self.write_direct_once(false))
    }
    fn is_deck_codex_catalog(&self, item: Option<&Item>) -> bool {
        item.and_then(Item::as_str).is_some_and(|path| {
            Path::new(path) == self.codex_home().join(crate::edition::config::CATALOG_FILE)
        })
    }
    fn remove_codex_catalog(&self) -> Result<()> {
        let path = self.codex_home().join(crate::edition::config::CATALOG_FILE);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => Ok(()),
            Ok(meta) if meta.is_file() => match fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(err(error)),
            },
            Ok(_) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(err(error)),
        }
    }
    pub(super) fn repair_stale_codex_catalog(&self) -> Result<()> {
        if self.selected().is_none_or(publishes_codex_catalog) {
            return Ok(());
        }
        let config_result = file_write::retry_external_edit(|| {
            let path = self.config_path();
            let Some(source) = read(&path)? else {
                return Ok(());
            };
            let Ok(mut config) = doc(&source) else {
                return Ok(());
            };
            if !self.is_deck_codex_catalog(config.get("model_catalog_json")) {
                return Ok(());
            }
            self.backup_client_repair("codex", &source)?;
            config.remove("model_catalog_json");
            write_checked(&path, &source, &config.to_string())
        });
        complete_independent([config_result, self.remove_codex_catalog()])
    }
    fn repair_idle_codex_alias(&self) -> Result<()> {
        if self.settings.client_enabled["codex"] == false {
            return Ok(());
        }
        let clear_catalog = self.selected().is_none_or(|p| !publishes_codex_catalog(p));
        let path = self.config_path();
        let config_result = file_write::retry_external_edit(|| {
            let Some(source) = read(&path)? else {
                return Ok(());
            };
            let mut config = doc(&source)?;
            let mut changed = false;
            if missing_official_codex_suffix(&config) {
                set_codex_provider_field(
                    &mut config,
                    "xwx_deck",
                    "base_url",
                    value(CHATGPT_CODEX_BASE),
                );
                changed = true;
            }
            if clear_catalog && self.is_deck_codex_catalog(config.get("model_catalog_json")) {
                config.remove("model_catalog_json");
                changed = true;
            }
            if changed {
                self.backup_client_repair("codex", &source)?;
                write_checked(&path, &source, &config.to_string())?;
            }
            Ok(())
        });
        complete_independent([
            config_result,
            if clear_catalog {
                self.remove_codex_catalog()
            } else {
                Ok(())
            },
        ])
    }
    pub(super) fn refresh_codex_direct(&self) -> Result<()> {
        file_write::retry_external_edit(|| self.write_direct_once(true))
    }
    fn write_direct_once(&self, catalog_refresh: bool) -> Result<()> {
        let native_official = self.selected().filter(|p| self.codex_native_official(p));
        let direct_provider = self
            .selected()
            .filter(|p| !self.codex_native_official(p) && !self.needs_gateway(p, "codex"));
        let source = read(&self.config_path())?.unwrap_or_default();
        let mut d = match doc(&source) {
            Ok(config) => config,
            Err(_) => {
                self.backup_client_repair("codex-unreadable", &source)?;
                DocumentMut::new()
            }
        };
        let journal = self.root.join("codex-direct.json");
        let previous = self.direct_ledger("codex")?;
        // Historical sessions use the reserved Deck alias. Explicit selection
        // always updates it to the same destination as newly created sessions.
        let resume_alias = true;
        // Retain proven local origins even when an older baseline predates
        // this takeover. This is route ownership, never a port-name heuristic.
        let target_base = self.selected().map(|p| p.base_url.as_str());
        let resume_origins = codex_resume_origins(&d, previous.as_ref(), target_base)?;
        let adopted_resume_origins = resume_origins.clone();
        let adopted_root_override =
            |config: &DocumentMut, key: &str| codex_root_override(config, key, &resume_origins);
        let before = source;
        let direct_id = direct_provider
            .map(|p| {
                if self.settings.codex_enhancements["unifySessionHistory"] == true
                    || p.codex_provider_id == "openai"
                {
                    "xwx_deck"
                } else if p.codex_provider_id.is_empty() {
                    p.id.as_str()
                } else {
                    p.codex_provider_id.as_str()
                }
            })
            .unwrap_or("openai");
        self.backup_client_repair("codex", &before)?;
        if direct_provider.is_none() {
            if let Some(ref ledger) = previous {
                legacy_codex::release_direct_fields(&mut d, ledger)?;
            }
        }
        // Apply approved cleanup to every target, including API providers.
        // Independent origins and custom paths remain outside this takeover.
        {
            for key in ["openai_base_url", "chatgpt_base_url"] {
                d.remove(key);
            }
        }
        // Any redefinition of the built-in provider makes Codex configuration
        // invalid, including when the selected destination is another provider.
        if let Some(providers) = d
            .get_mut("model_providers")
            .and_then(Item::as_table_like_mut)
        {
            providers.remove("openai");
        }
        let catalog_result = if let Some(p) = direct_provider.filter(|p| publishes_codex_catalog(p))
        {
            self.local_catalog(p).and_then(|entries| {
                self.publish_codex_catalog(
                    p,
                    entries.as_array().map(Vec::as_slice).unwrap_or(&[]),
                    false,
                )
            })
        } else if self.selected().is_none_or(|p| !publishes_codex_catalog(p)) {
            self.remove_codex_catalog()
        } else {
            Ok(())
        };
        if let Some(p) = direct_provider {
            set_codex_field(&mut d, "model_provider", value(direct_id));
            if !p.codex_model.is_empty() {
                set_codex_field(&mut d, "model", value(&p.codex_model));
            } else if let Some(current_model) =
                d.get("model").and_then(Item::as_str).map(str::to_owned)
            {
                let previous_connection = previous
                    .as_ref()
                    .and_then(|ledger| ledger["connectionId"].as_str());
                let same_connection = previous_connection == Some(p.id.as_str());
                if !same_connection {
                    let previous_managed_model = previous
                        .as_ref()
                        .and_then(|ledger| doc(text(ledger, "managed")).ok())
                        .and_then(|config| {
                            config
                                .get("model")
                                .and_then(Item::as_str)
                                .map(str::to_owned)
                        });
                    let previous_before_model = previous
                        .as_ref()
                        .and_then(|ledger| doc(text(ledger, "before")).ok())
                        .and_then(|config| {
                            config
                                .get("model")
                                .and_then(Item::as_str)
                                .map(str::to_owned)
                        });
                    let from_other_connection = self.settings.connections.iter().any(|other| {
                        other.id != p.id
                            && !other.codex_model.is_empty()
                            && other.codex_model == current_model
                            && !self.codex_native_official(other)
                    });
                    let from_previous_managed = previous_connection.is_some()
                        && previous_managed_model.as_deref() == Some(current_model.as_str())
                        && (previous_before_model.as_deref() != Some(current_model.as_str())
                            || from_other_connection);
                    if from_previous_managed || from_other_connection {
                        d.remove("model");
                    }
                }
            }
            set_codex_provider_field(&mut d, direct_id, "name", value(&p.display_name));
            set_codex_provider_field(
                &mut d,
                direct_id,
                "base_url",
                value(Self::provider_api_root(p)),
            );
            set_codex_provider_field(&mut d, direct_id, "wire_api", value("responses"));
            set_codex_provider_field(
                &mut d,
                direct_id,
                "experimental_bearer_token",
                value(&p.bearer_token),
            );
            if p.codex_context_window > 0 {
                set_codex_field(
                    &mut d,
                    "model_context_window",
                    value(p.codex_context_window as i64),
                );
            } else {
                d.remove("model_context_window");
            }
            // A compatible-service provider authenticates with its own bearer
            // token. Never send the ChatGPT login to a third-party endpoint.
            set_codex_provider_field(&mut d, direct_id, "requires_openai_auth", value(false));
            if p.subscription_account_id.is_empty() {
                if let Some(table) = d
                    .get_mut("model_providers")
                    .and_then(|p| p.get_mut(direct_id))
                    .and_then(Item::as_table_like_mut)
                {
                    // Release only the helper fields published by Deck.
                    {
                        for key in [
                            "auth",
                            "http_headers",
                            "env_http_headers",
                            "env_key",
                            "env_key_instructions",
                        ] {
                            table.remove(key);
                        }
                    }
                }
            } else {
                native_auth::configure(&mut d, direct_id, &self.root, self.isolated, p)?;
            }
            let catalog_path = self.codex_home().join(crate::edition::config::CATALOG_FILE);
            if publishes_codex_catalog(p) && catalog_result.is_ok() && catalog_path.exists() {
                set_codex_field(
                    &mut d,
                    "model_catalog_json",
                    value(catalog_path.to_string_lossy().to_string()),
                );
            } else {
                d.remove("model_catalog_json");
            }
        } else {
            set_codex_field(&mut d, "model_provider", value("openai"));
            if let Some(model) = native_official
                .map(|p| p.codex_model.as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| self.settings.codex_models["official"].as_str())
                .filter(|s| !s.is_empty())
            {
                set_codex_field(&mut d, "model", value(model));
            } else {
                let is_third_party_model = |model: &Item| {
                    self.settings.connections.iter().any(|p| {
                        !p.codex_model.is_empty()
                            && model.as_str() == Some(p.codex_model.as_str())
                            && !self.codex_native_official(p)
                    })
                };
                let official_model = |config: &DocumentMut| {
                    let active = config
                        .get("model_provider")
                        .and_then(Item::as_str)
                        .unwrap_or("openai");
                    uses_official_codex_route(config, active)
                        .then(|| config.get("model").cloned())
                        .flatten()
                        .filter(|model| !is_third_party_model(model))
                };
                let original = doc(&before)
                    .ok()
                    .and_then(|config| official_model(&config))
                    .or_else(|| {
                        previous
                            .as_ref()
                            .and_then(|ledger| doc(text(ledger, "before")).ok())
                            .and_then(|config| official_model(&config))
                    });
                if let Some(model) = original {
                    set_codex_field(&mut d, "model", model);
                } else {
                    d.remove("model");
                }
            }
            let context_window = native_official
                .map(|p| p.codex_context_window)
                .or_else(|| self.settings.codex_models["officialContextWindow"].as_u64())
                .unwrap_or(0);
            if context_window > 0 {
                set_codex_field(&mut d, "model_context_window", value(context_window as i64));
            } else {
                d.remove("model_context_window");
            }
            d.remove("model_catalog_json");
            if self.settings.codex_enhancements["unifySessionHistory"] == true || resume_alias {
                let oauth = self.auth_mode() == "chatgpt";
                if self.settings.codex_enhancements["unifySessionHistory"] == true
                    && !self.preserve_official_login()
                {
                    set_codex_field(&mut d, "model_provider", value("xwx_deck"));
                }
                set_codex_provider_field(&mut d, "xwx_deck", "name", value("XwX Deck"));
                set_codex_provider_field(&mut d, "xwx_deck", "wire_api", value("responses"));
                set_codex_provider_field(
                    &mut d,
                    "xwx_deck",
                    "base_url",
                    value(if oauth {
                        CHATGPT_CODEX_BASE
                    } else {
                        "https://api.openai.com/v1"
                    }),
                );
                set_codex_provider_field(&mut d, "xwx_deck", "requires_openai_auth", value(true));
                if let Some(table) = d
                    .get_mut("model_providers")
                    .and_then(|t| t.get_mut("xwx_deck"))
                    .and_then(Item::as_table_like_mut)
                {
                    for key in [
                        "experimental_bearer_token",
                        "env_key",
                        "env_key_instructions",
                        "auth",
                        "http_headers",
                        "env_http_headers",
                    ] {
                        table.remove(key);
                    }
                }
            }
        }
        // Refreshing model facts is not a new runtime-setting choice.
        if catalog_refresh {
            if let Ok(original) = doc(&before) {
                for key in [
                    "model_context_window",
                    "model_auto_compact_token_limit",
                    "model_verbosity",
                ] {
                    if let Some(current) = original.get(key) {
                        set_codex_field(&mut d, key, current.clone());
                    } else {
                        d.remove(key);
                    }
                }
            }
        }
        // Reapplying an unchanged route must preserve the original bytes,
        // including key order and comments, before Trace journals its baseline.
        if let Ok(original) = doc(&before) {
            if semantic(Some(d.as_item())) == semantic(Some(original.as_item())) {
                d = original;
            }
        }
        let managed = direct_provider.is_some()
            || self.settings.codex_enhancements["unifySessionHistory"] == true
            || resume_alias;
        let publish_resume_alias =
            direct_provider.is_some() && direct_id != "xwx_deck" && resume_alias;
        if publish_resume_alias {
            for key in CODEX_PROVIDER_FIELDS {
                if let Some(next) = provider_field(&d, direct_id, key).cloned() {
                    set_codex_provider_field(&mut d, "xwx_deck", key, next);
                } else if let Some(table) = d
                    .get_mut("model_providers")
                    .and_then(|t| t.get_mut("xwx_deck"))
                    .and_then(Item::as_table_like_mut)
                {
                    table.remove(key);
                }
            }
        }
        if managed {
            let managed_id = d
                .get("model_provider")
                .and_then(Item::as_str)
                .unwrap_or(direct_id);
            let mut ids: Vec<String> = previous
                .as_ref()
                .and_then(|l| l["providerIds"].as_array())
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            if let Some(old) = previous
                .as_ref()
                .map(|l| text(l, "providerId"))
                .filter(|s| !s.is_empty())
            {
                ids.push(old.into());
            }
            ids.push(managed_id.into());
            if resume_alias {
                ids.push("xwx_deck".into());
            }
            ids.sort();
            ids.dedup();
            let mut baseline = doc(previous
                .as_ref()
                .map(|l| text(l, "before"))
                .unwrap_or(&before))
            .unwrap_or_default();
            // The exact original remains in the takeover backup. The routing
            // baseline must not resurrect a repaired dead root on later switches.
            {
                for key in ["openai_base_url", "chatgpt_base_url"] {
                    if d.get(key).is_none() && adopted_root_override(&baseline, key) {
                        baseline.remove(key);
                    }
                }
                if d.get("model_catalog_json").is_none()
                    && self.is_deck_codex_catalog(baseline.get("model_catalog_json"))
                {
                    baseline.remove("model_catalog_json");
                }
                if let Ok(before_doc) = doc(&before) {
                    let active = before_doc
                        .get("model_provider")
                        .and_then(Item::as_str)
                        .unwrap_or("openai");
                    if uses_official_codex_route(&before_doc, active) {
                        if let Some(model) = before_doc.get("model").filter(|model| {
                            !self.settings.connections.iter().any(|p| {
                                !p.codex_model.is_empty()
                                    && model.as_str() == Some(p.codex_model.as_str())
                                    && !self.codex_native_official(p)
                            })
                        }) {
                            set_codex_field(&mut baseline, "model", model.clone());
                        }
                    }
                }
            }
            write(&journal,&json!({"providerId":managed_id,"connectionId":self.settings.selected["codex"],"providerIds":ids,"resumeAlias":resume_alias,"adoptedResumeOrigins":adopted_resume_origins,"before":baseline.to_string(),"managed":d.to_string()}).to_string())?;
        }
        write_checked(&self.config_path(), &before, &d.to_string())?;
        if !managed && previous.is_some() {
            fs::remove_file(journal).map_err(err)?;
        }
        catalog_result
    }
    async fn prepare_routes(
        &mut self,
        _validate: bool,
    ) -> Result<(Option<Provider>, Option<Provider>)> {
        self.prepare_routes_for(_validate, RouteScope::All).await
    }
    async fn prepare_routes_for(
        &mut self,
        _validate: bool,
        scope: RouteScope,
    ) -> Result<(Option<Provider>, Option<Provider>)> {
        if scope.touches_codex() && self.client_enabled("codex") && self.config().is_err() {
            self.write_direct(false)?;
        }
        if scope.touches_claude() && self.client_enabled("claude") && self.claude_config().is_err()
        {
            self.write_claude_direct(false)?;
        }
        // Unreadable client settings are actionable errors, not empty configurations.
        // An explicit off choice excludes that client from route preparation.
        if scope.touches_codex()
            && self.settings.client_enabled["codex"] != false
            && self.selected().is_none()
        {
            self.client_codex()?;
        }
        if scope.touches_claude()
            && self.settings.client_enabled["claude"] != false
            && self.selected_for("claude").is_none()
        {
            self.official_claude()?;
        }
        let provider = if scope.touches_codex() && self.client_enabled("codex") {
            if let Some(p) = self.selected() {
                Some(p.clone())
            } else {
                self.client_codex()?
            }
        } else {
            None
        };
        let claude = if scope.touches_claude() && self.client_enabled("claude") {
            if let Some(p) = self.selected_for("claude") {
                Some(p.clone())
            } else {
                self.official_claude()?
            }
        } else {
            None
        };
        if let Some(ref p) = provider {
            if !p.official {
                let auth_sync = self.sync_official_codex_auth(false).await.map(|_| ());
                let written = self.write_direct(false);
                complete_independent([auth_sync, written])?;
            }
            self.warm_subscription_catalog(p);
        }
        if let Some(ref p) = claude {
            if !p.official {
                self.write_claude_direct(false)?;
            }
            self.warm_subscription_catalog(p);
        }
        if scope == RouteScope::All {
            let mut seen = std::collections::HashSet::new();
            for p in [&provider, &claude].into_iter().flatten() {
                seen.insert(p.id.clone());
            }
            let generic_providers: Vec<Provider> = self
                .generic_routes()
                .into_values()
                .filter(|p| !p.id.is_empty() && seen.insert(p.id.clone()))
                .collect();
            for p in generic_providers {
                self.warm_subscription_catalog(&p);
            }
        }
        Ok((provider, claude))
    }
    fn warm_subscription_catalog(&self, p: &Provider) {
        if p.subscription_account_id.is_empty() || !publishes_codex_catalog(p) {
            return;
        }
        let empty = self
            .local_catalog(p)
            .ok()
            .and_then(|v| v.as_array().map(|a| a.is_empty()))
            .unwrap_or(true);
        if !empty {
            return;
        }
        let subscriptions = self.subscriptions.clone();
        let mut catalog_ctx = self.catalog_context();
        catalog_ctx.trace_enabled = true;
        let provider = p.clone();
        tokio::spawn(async move {
            if let Ok(raw) = subscriptions.model_catalog(&provider).await {
                if let Ok(enriched) = catalog_ctx.enrich_subscription(&provider, raw) {
                    let rows = enriched.as_array().map(Vec::as_slice).unwrap_or(&[]);
                    let still_selected = read(&catalog_ctx.root.join("settings.json"))
                        .ok()
                        .flatten()
                        .and_then(|source| serde_json::from_str::<Value>(&source).ok())
                        .is_some_and(|settings| settings["selected"]["codex"] == provider.id);
                    if !still_selected {
                        catalog_ctx.selected.clear();
                    }
                    let _ = catalog_ctx.publish_catalog(&provider, rows);
                }
            }
        });
    }
    fn manage_routes(&self, port: u16, provider: &Option<Provider>) -> Result<ManagedClientRoutes> {
        self.manage_routes_for(port, provider, None)
    }
    fn manage_routes_for(
        &self,
        port: u16,
        provider: &Option<Provider>,
        retained: Option<(&Gateway, RouteScope)>,
    ) -> Result<ManagedClientRoutes> {
        let touch_codex = retained.is_none_or(|(_, scope)| scope.touches_codex());
        let touch_claude = retained.is_none_or(|(_, scope)| scope.touches_claude());
        let claude_path = match retained {
            Some((g, _)) if !touch_claude => g.claude_path.clone(),
            _ => self.resolve_claude_path()?,
        };
        let codex_managed = match retained {
            Some((g, _)) if !touch_codex => g.codex_managed,
            _ => provider.is_some(),
        };
        let codex_official = match retained {
            Some((g, _)) if !touch_codex => g.codex_official,
            _ => provider.as_ref().is_some_and(|p| p.official),
        };
        let codex_oauth = provider.as_ref().is_some_and(|p| p.oauth);
        let before = match retained {
            Some((g, _)) if !touch_codex => g.before.clone(),
            _ => read(&self.config_path())?.unwrap_or_default(),
        };
        let mut managed = if touch_codex {
            doc(&before)?
        } else {
            DocumentMut::new()
        };
        if touch_codex && codex_managed {
            if codex_official && provider.as_ref().is_some_and(|p| p.id == "client-codex") {
                let p = provider.as_ref().unwrap();
                set_codex_provider_field(
                    &mut managed,
                    &p.codex_provider_id,
                    "base_url",
                    value(format!("http://127.0.0.1:{port}/v1")),
                );
            } else if codex_official {
                set_codex_field(
                    &mut managed,
                    "openai_base_url",
                    value(format!(
                        "http://127.0.0.1:{port}{}",
                        if codex_oauth { "" } else { "/v1" }
                    )),
                );
                if codex_oauth && managed.get("chatgpt_base_url").is_none() {
                    set_codex_field(
                        &mut managed,
                        "chatgpt_base_url",
                        value("https://chatgpt.com/backend-api"),
                    );
                }
                if managed.get("model_provider").and_then(Item::as_str) == Some("xwx_deck")
                    || self.owns_codex_resume_alias(&managed)?
                {
                    set_codex_provider_field(
                        &mut managed,
                        "xwx_deck",
                        "base_url",
                        value(format!(
                            "http://127.0.0.1:{port}{}",
                            if codex_oauth {
                                "/backend-api/codex"
                            } else {
                                "/v1"
                            }
                        )),
                    );
                }
            } else if self.preserve_official_login() {
                let p = provider.as_ref().unwrap();
                set_codex_field(&mut managed, "model_provider", value("openai"));
                set_codex_field(
                    &mut managed,
                    "openai_base_url",
                    value(format!("http://127.0.0.1:{port}/v1")),
                );
                if !p.codex_model.is_empty() {
                    set_codex_field(&mut managed, "model", value(&p.codex_model));
                }
                if p.codex_context_window > 0 {
                    set_codex_field(
                        &mut managed,
                        "model_context_window",
                        value(p.codex_context_window as i64),
                    );
                } else {
                    managed.remove("model_context_window");
                }
                let codex_wire = resolve_wire(&self.root, p, Some(&p.codex_model), "responses");
                if disable_response_builtins(p, &codex_wire)
                    || (managed.get("web_search").is_none()
                        && p.subscription_account_id.is_empty()
                        && !["responses", "openai-responses"].contains(&codex_wire.as_str()))
                {
                    set_codex_field(&mut managed, "web_search", value("disabled"));
                }
                if publishes_codex_catalog(p) {
                    let catalog_path = self.codex_home().join(crate::edition::config::CATALOG_FILE);

                    self.publish_codex_catalog(
                        p,
                        self.local_catalog(p)?
                            .as_array()
                            .map(Vec::as_slice)
                            .unwrap_or(&[]),
                        true,
                    )?;
                    set_codex_field(
                        &mut managed,
                        "model_catalog_json",
                        value(catalog_path.to_string_lossy().to_string()),
                    );
                } else {
                    managed.remove("model_catalog_json");
                    self.remove_codex_catalog()?;
                }
                if self.owns_codex_resume_alias(&doc(&before)?)? {
                    set_codex_provider_field(
                        &mut managed,
                        "xwx_deck",
                        "base_url",
                        value(format!("http://127.0.0.1:{port}/v1")),
                    );
                }
            } else {
                let gateway_provider = "xwx_deck";
                if let Some(p) = provider.as_ref() {
                    // Codex defaults to adding a cached web_search tool even
                    // when the generated model catalog declares no search.
                    // Restricted conversion routes also suppress an inherited
                    // explicit setting: upstream built-ins are disabled here.
                    let codex_wire = resolve_wire(&self.root, p, Some(&p.codex_model), "responses");
                    if disable_response_builtins(p, &codex_wire)
                        || (managed.get("web_search").is_none()
                            && p.subscription_account_id.is_empty()
                            && !["responses", "openai-responses"].contains(&codex_wire.as_str()))
                    {
                        set_codex_field(&mut managed, "web_search", value("disabled"));
                    }
                    let direct = managed
                        .get("model_provider")
                        .and_then(Item::as_str)
                        .unwrap_or("openai")
                        .to_owned();
                    if direct != gateway_provider
                        && managed
                            .get("model_providers")
                            .and_then(|p| p.get(gateway_provider))
                            .is_none()
                    {
                        if let Some(table) = managed
                            .get("model_providers")
                            .and_then(|t| t.get(&direct))
                            .cloned()
                        {
                            managed["model_providers"][gateway_provider] = table;
                        }
                    }
                    set_codex_field(&mut managed, "model_provider", value(gateway_provider));
                    set_codex_provider_field(
                        &mut managed,
                        gateway_provider,
                        "name",
                        value(&p.display_name),
                    );
                    set_codex_provider_field(
                        &mut managed,
                        gateway_provider,
                        "wire_api",
                        value("responses"),
                    );
                    set_codex_provider_field(
                        &mut managed,
                        gateway_provider,
                        "supports_websockets",
                        value(false),
                    );
                    set_codex_provider_field(
                        &mut managed,
                        gateway_provider,
                        "requires_openai_auth",
                        value(false),
                    );
                    if let Some(table) = managed
                        .get_mut("model_providers")
                        .and_then(|t| t.get_mut(gateway_provider))
                        .and_then(Item::as_table_like_mut)
                    {
                        for key in ["env_key", "env_key_instructions"] {
                            table.remove(key);
                        }
                    }
                    if !p.codex_model.is_empty() {
                        set_codex_field(&mut managed, "model", value(&p.codex_model));
                    }
                    if p.codex_context_window > 0 {
                        set_codex_field(
                            &mut managed,
                            "model_context_window",
                            value(p.codex_context_window as i64),
                        );
                    } else {
                        managed.remove("model_context_window");
                    }
                    if p.subscription_account_id.is_empty() {
                        set_codex_provider_field(
                            &mut managed,
                            gateway_provider,
                            "experimental_bearer_token",
                            value(&p.bearer_token),
                        );
                    }
                    if publishes_codex_catalog(p) {
                        self.publish_codex_catalog(
                            p,
                            self.local_catalog(p)?
                                .as_array()
                                .map(Vec::as_slice)
                                .unwrap_or(&[]),
                            true,
                        )?;
                        set_codex_field(
                            &mut managed,
                            "model_catalog_json",
                            value(
                                self.codex_home()
                                    .join(crate::edition::config::CATALOG_FILE)
                                    .to_string_lossy()
                                    .to_string(),
                            ),
                        );
                    } else {
                        managed.remove("model_catalog_json");
                        self.remove_codex_catalog()?;
                    }
                }
                if let Some(p) = provider
                    .as_ref()
                    .filter(|p| !p.subscription_account_id.is_empty())
                {
                    set_codex_field(&mut managed, "model_provider", value(gateway_provider));
                    if !p.codex_model.is_empty() {
                        set_codex_field(&mut managed, "model", value(&p.codex_model));
                    }
                    set_codex_provider_field(
                        &mut managed,
                        gateway_provider,
                        "name",
                        value(&p.display_name),
                    );
                    set_codex_provider_field(
                        &mut managed,
                        gateway_provider,
                        "wire_api",
                        value("responses"),
                    );
                    set_codex_provider_field(
                        &mut managed,
                        gateway_provider,
                        "experimental_bearer_token",
                        value("xwx-local-subscription"),
                    );
                }
                set_codex_provider_field(
                    &mut managed,
                    gateway_provider,
                    "base_url",
                    value(format!("http://127.0.0.1:{port}/v1")),
                );
                for id in [gateway_provider, "xwx_deck"] {
                    if native_auth::owns_auth(&managed, id) {
                        if let Some(table) = managed
                            .get_mut("model_providers")
                            .and_then(|p| p.get_mut(id))
                            .and_then(Item::as_table_like_mut)
                        {
                            for key in ["auth", "http_headers", "env_http_headers"] {
                                table.remove(key);
                            }
                        }
                    }
                }
            }
        }
        let managed = match retained {
            Some((g, _)) if !touch_codex => g.managed.clone(),
            _ => managed.to_string(),
        };
        let claude = match retained {
            Some((g, _)) if !touch_claude => g.claude.clone(),
            _ => self.claude_managed(port, &claude_path)?,
        };
        if let Some(pending) = read(&self.root.join("gateway-recovery.json"))? {
            self.backup_client_repair("pending-gateway-recovery", &pending)?;
        }
        let result=write(&self.root.join("gateway-recovery.json"),&json!({"before":before,"managed":managed,"port":port,"codexManaged":codex_managed,"codexOfficial":codex_official,"claude":claude,"claudeConfigPath":claude_path}).to_string()).and_then(|_| {
            if touch_codex && codex_managed {write_checked(&self.config_path(),&before,&managed)?;}
            if let Some((ref before,ref managed))=claude.as_ref().filter(|_|touch_claude) {
                let parent = claude_path.parent().ok_or("Claude 配置目录无效")?;
                Self::directory(&self.root, &parent.to_string_lossy(), "claude")?;
                write_checked(&claude_path,before,managed)?;
            }
            Ok(())
        });
        if let Err(e) = result {
            if touch_codex && codex_managed {
                let _ = write_checked(&self.config_path(), &managed, &before);
            }
            if let Some((ref before, ref managed)) = claude.as_ref().filter(|_| touch_claude) {
                let _ = write_checked(&claude_path, managed, before);
            }
            return Err(e);
        }
        Ok(ManagedClientRoutes {
            before,
            managed,
            claude,
            codex_managed,
            codex_official,
            claude_path,
        })
    }
    fn restore_gateway_config(&self, g: &Gateway) -> Result<()> {
        self.restore_gateway_config_for(g, RouteScope::All)
    }
    fn restore_gateway_config_for(&self, g: &Gateway, scope: RouteScope) -> Result<()> {
        file_write::retry_external_edit(|| self.restore_gateway_config_once(g, scope))
    }
    fn restore_gateway_config_once(&self, g: &Gateway, scope: RouteScope) -> Result<()> {
        let codex = (|| {
            if scope.touches_codex() && g.codex_managed {
                let source = read(&self.config_path())?.unwrap_or_default();
                self.backup_client_repair("codex-restore", &source)?;
                let restored =
                    restore_codex_fields(&source, &g.before, &g.managed, g.codex_official)?;
                write_checked(&self.config_path(), &source, &restored)?;
            }
            Ok(())
        })();
        let claude = g
            .claude
            .as_ref()
            .filter(|_| scope.touches_claude())
            .map(|(before, managed)| -> Result<(String, String)> {
                let source = read(&g.claude_path)?.unwrap_or_default();
                self.backup_client_repair("claude-restore", &source)?;
                let restored = self.check_claude_restore_source(&source, before, managed)?;
                Ok((
                    source,
                    serde_json::to_string_pretty(&restored).map_err(err)?,
                ))
            })
            .transpose()
            .and_then(|pair| match pair {
                Some((source, restored)) => write_checked(&g.claude_path, &source, &restored),
                None => Ok(()),
            });
        // The Gateway menu may include bridged models. Restore the direct
        // menu together with the direct endpoint, including after live edits.
        let catalog = (|| {
            if scope.touches_codex() && g.codex_managed {
                if let Some(p) = self
                    .selected()
                    .filter(|p| publishes_codex_catalog(p) && !self.needs_gateway(p, "codex"))
                {
                    let entries = self.local_catalog(p)?;
                    self.publish_codex_catalog(
                        p,
                        entries.as_array().map(Vec::as_slice).unwrap_or(&[]),
                        false,
                    )?;
                }
            }
            Ok(())
        })();
        let desktop = if scope.touches_claude() {
            self.desktop_restore()
        } else {
            Ok(())
        };
        complete_independent([codex, claude, catalog, desktop])
    }
    // Long-lived clients can still present an earlier API key after a hot switch.
    fn remember_route_keys(&self, keys: &mut Vec<String>, active: Option<&Provider>) {
        for provider in self
            .settings
            .connections
            .iter()
            .chain(active.filter(|p| p.id == "client-codex"))
        {
            if !provider.bearer_token.is_empty() && !keys.contains(&provider.bearer_token) {
                keys.push(provider.bearer_token.clone());
            }
        }
    }

    async fn publish_routes_for(&mut self, g: &mut Gateway, scope: RouteScope) -> Result<()> {
        let forwarding = gateway_forwarding::Bindings::capture(self);
        let (provider, claude) = self.prepare_routes_for(false, scope).await?;
        let config = self.manage_routes_for(
            g.port,
            &provider,
            if scope == RouteScope::All {
                None
            } else {
                Some((g, scope))
            },
        )?;
        {
            let mut routes = g.routes.write().map_err(err)?;
            routes.forwarding.extend(forwarding);
            routes.switching.configure(&self.settings);
            routes.clients = self.generic_routes();
            routes.disabled_clients = self.disabled_clients();
            if scope.touches_codex() {
                self.remember_route_keys(&mut routes.third_party_tokens, provider.as_ref());
                routes.provider = provider;
            }
            if scope.touches_claude() {
                routes.claude = claude;
            }
        }
        g.bump_routes();
        let applied = file_write::publish_live_configs(|client, current| {
            self.backup_client_repair(&format!("{client}-live-switch"), current)
        });
        g.before = config.before;
        g.managed = config.managed;
        g.claude = config.claude;
        g.codex_managed = config.codex_managed;
        g.codex_official = config.codex_official;
        g.claude_path = config.claude_path;
        let desktop = (|| {
            if scope.touches_claude() {
                let partition = g.routes.read().map_err(err)?.desktop_partition.clone();
                self.desktop_apply_for(
                    self.client_enabled("claude").then_some(g.port),
                    partition.as_ref(),
                )?;
                g.routes.write().map_err(err)?.desktop_partition = self.desktop_partition()?;
            }
            Ok(())
        })();
        complete_independent([applied, desktop])
    }
    pub(crate) async fn start(&mut self) -> Result<()> {
        if self.gateway.is_some() {
            return Ok(());
        }
        // Recovery warnings belong to the affected action, never a global veto.
        self.recovery_problem = self.recover_runtime().err();
        self.prepare_desktop_partition()?;
        let forwarding = gateway_forwarding::Bindings::capture(self);
        // Claim exclusive Trace ownership before preparing or rewriting any
        // client route. A competing window must fail with its bytes untouched.
        self.store.lock().map_err(err)?.begin_writer()?;
        let result = async {
            let (provider, claude) = self.prepare_routes(true).await?;
            self.start_gateway(provider, claude, forwarding).await
        }
        .await;
        if result.is_err() && self.gateway.is_none() {
            self.store.lock().map_err(err)?.end_writer();
            // Trace did not start, so the client resumes directly.
            return complete_independent([result, self.repair_direct_threads()]);
        }
        result
    }
    async fn start_gateway(
        &mut self,
        provider: Option<Provider>,
        claude: Option<Provider>,
        forwarding: gateway_forwarding::Bindings,
    ) -> Result<()> {
        let preferred_port = gateway_listen_port(self.isolated);
        let uses_port = |provider: &Provider| {
            preferred_port != 0
                && legacy_recovery::endpoint(&provider.base_url)
                    .is_some_and(|address| address.port() == preferred_port)
        };
        let upstream_uses_port = provider.as_ref().is_some_and(uses_port)
            || claude.as_ref().is_some_and(uses_port)
            || self.generic_routes().values().any(uses_port);
        let listener = bind_gateway_listener(if upstream_uses_port {
            0
        } else {
            preferred_port
        })
        .await?;
        let port = listener.local_addr().map_err(err)?.port();
        let (cancel, cancelled) = tokio::sync::watch::channel(false);
        let (route_version, route_version_rx) = tokio::sync::watch::channel(0u64);
        let activity = Arc::new(request_activity::Activity::with_sequence(
            self.activity_sequence.clone(),
        ));
        let mut third_party_tokens = vec![];
        self.remember_route_keys(&mut third_party_tokens, provider.as_ref());
        let route = Route {
            desktop_partition: self.desktop_partition()?,
            forwarding,
            transport: gateway_transport::client()?,
            local_port: port,
            switching: service_switching::Routing::new(&self.root, &self.settings),
            model_override: None,
            diagnostics: upstream_diagnostics::Log::new(self.log_root()),
            activity: activity.clone(),
            subscriptions: self.subscriptions.clone(),
            provider: provider.clone(),
            third_party_tokens,
            clients: self.generic_routes(),
            disabled_clients: self.disabled_clients(),
            claude,
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(3))
                .build()
                .map_err(err)?,
            count: self.count.clone(),
            store: self.store.clone(),
            root: self.root.clone(),
            cancel: cancelled,
            route_version: route_version_rx,
            codex_home: self.codex_home(),
        };
        let routes = Arc::new(std::sync::RwLock::new(route));
        let (shutdown, receive) = oneshot::channel();
        let app = Router::new()
            .route("/v1/responses", any(forward_with_desktop_partition))
            .route("/responses", any(forward_with_desktop_partition))
            .route("/v1/messages", any(forward_with_desktop_partition))
            .route(
                "/anthropic/v1/messages",
                any(forward_with_desktop_partition),
            )
            .fallback(forward_with_desktop_partition)
            .with_state(routes.clone());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = receive.await;
                })
                .await;
        });
        let result = self.manage_routes(port, &provider);
        let ManagedClientRoutes {
            before,
            managed,
            claude,
            codex_managed,
            codex_official,
            claude_path,
        } = match result {
            Ok(config) => config,
            Err(e) => {
                let _ = shutdown.send(());
                task.abort();
                return Err(e);
            }
        };
        {
            let mut store = self.store.lock().map_err(err)?;
            store.active = true;
            let _ = store.events.send("event: reset\ndata: {}\n\n".into());
        }
        self.gateway = Some(Gateway {
            activity,
            routes,
            port,
            shutdown,
            task,
            before,
            managed,
            claude,
            claude_path,
            codex_managed,
            codex_official,
            cancel,
            route_version,
        });
        let applied = complete_independent([
            self.apply_client_wiring(port),
            self.desktop_apply(self.client_enabled("claude").then_some(port)),
        ])
        .map_err(|error| format!("Trace 已开启，部分客户端配置写入失败：{error}"));
        let partition = self.desktop_partition()?;
        if let Some(gateway) = &self.gateway {
            gateway.routes.write().map_err(err)?.desktop_partition = partition;
        }
        if let Err(error) = &applied {
            self.recovery_problem = Some(error.clone());
        }
        applied
    }
    pub async fn stop(&mut self) -> Result<()> {
        let Some(g) = self.gateway.as_ref() else {
            let result = self.recover_runtime();
            self.recovery_problem = result.as_ref().err().cloned();
            return result;
        };
        let admission = g.activity.begin_stop();
        let _ = g.cancel.send(true);
        // Deliver cancellation before synchronous backups and configuration I/O.
        tokio::task::yield_now().await;
        let restored = complete_independent([
            admission,
            self.restore_client_wiring(None),
            self.restore_gateway_config(g),
        ]);
        let g = self.gateway.take().unwrap();
        let store_result = (|| {
            let mut store = self.store.lock().map_err(err)?;
            store.active = false;
            let _ = store.events.send("event: reset\ndata: {}\n\n".into());
            Ok(())
        })();
        let _ = g.shutdown.send(());
        let mut task = g.task;
        if tokio::time::timeout(Duration::from_millis(500), &mut task)
            .await
            .is_err()
        {
            task.abort();
            let _ = task.await;
        }
        if let Ok(mut store) = self.store.lock() {
            store.end_writer();
        }
        let result = complete_independent([
            restored,
            store_result,
            if g.codex_managed && self.selected().is_some() {
                self.write_direct(false)
            } else {
                Ok(())
            },
            if g.claude.is_some() && self.selected_for("claude").is_some() {
                self.write_claude_direct(false)
            } else {
                Ok(())
            },
            if g.codex_managed {
                self.repair_direct_threads_now()
            } else {
                Ok(())
            },
            self.desktop_apply(None),
            self.write_vscode_direct(true),
        ]);
        let result = result
            .and_then(|_| fs::remove_file(self.root.join("gateway-recovery.json")).map_err(err));
        self.recovery_problem = result.as_ref().err().map(|error| format!(
            "Trace 已停止，部分直连恢复未完成：{error}。修复文件权限或配置后可重试；恢复记录已保留。"));
        result
    }
    pub async fn stop_for_install(&mut self, path: &Path) -> Result<Value> {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        self.stop().await?;
        let mut update = self.updates.state();
        update["path"] = json!(path);
        Ok(update)
    }
    pub async fn dashboard_url(&mut self) -> Result<String> {
        if let Some(ref dashboard) = self.dashboard {
            return Ok(format!("http://127.0.0.1:{}/", dashboard.port));
        }
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(err)?;
        let port = listener.local_addr().map_err(err)?.port();
        let (stopped, receiver) = tokio::sync::watch::channel(false);
        let app = Router::new()
            .fallback(storage::dashboard)
            .with_state(storage::DashboardState {
                store: self.store.clone(),
                stopped: receiver,
            });
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        self.dashboard = Some(Dashboard {
            port,
            task,
            stopped,
        });
        Ok(format!("http://127.0.0.1:{port}/"))
    }
    pub fn choose_background(&mut self, file: &Path) -> Result<Value> {
        use base64::Engine;
        let bytes = fs::read(file).map_err(err)?;
        if bytes.len() > 8 * 1024 * 1024 {
            return Err("背景图最大 8 MB".into());
        }
        let kind = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "image/png"
        } else if bytes.starts_with(b"\xff\xd8\xff") {
            "image/jpeg"
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            "image/webp"
        } else {
            return Err("请选择 PNG、JPEG 或 WebP 图像".into());
        };
        let directory = self.root.join("appearance");
        fs::create_dir_all(&directory).map_err(err)?;
        if !same_physical_path(&directory)? {
            return Err("背景目录不能经过符号链接".into());
        }
        let filename = format!("{}-background", &storage::digest(&bytes)[..24]);
        let path = directory.join(&filename);
        if !path.exists() {
            let mut output = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)
                .map_err(err)?;
            use std::io::Write;
            output.write_all(&bytes).map_err(err)?;
            output.sync_all().map_err(err)?;
        }
        self.settings.trace_appearance["customImageFile"] = json!(filename);
        self.settings.trace_appearance["skin"] = json!("custom");
        self.persist()?;
        let data_url = format!(
            "data:{kind};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&bytes)
        );
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if let Ok(mut cache) = self.background_cache.lock() {
                *cache = Some(CachedBackground {
                    name: filename,
                    len: meta.len(),
                    modified: meta.modified().ok(),
                    url: data_url.clone(),
                });
            }
        }
        let mut state = self.state();
        state["traceAppearance"]["customImageUrl"] = json!(data_url);
        Ok(state)
    }
    fn trace_appearance(&self) -> Value {
        use base64::Engine;
        let mut appearance = self.settings.trace_appearance.clone();
        if let Some(name) = appearance["customImageFile"]
            .as_str()
            .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
        {
            let path = self.root.join("appearance").join(name);
            if let Ok(meta) = fs::symlink_metadata(&path) {
                if meta.is_file() && !meta.file_type().is_symlink() && meta.len() <= 8 * 1024 * 1024
                {
                    let len = meta.len();
                    let modified = meta.modified().ok();
                    let cached = self.background_cache.lock().ok().and_then(|cache| {
                        cache.as_ref().and_then(|entry| {
                            (entry.name == name && entry.len == len && entry.modified == modified)
                                .then(|| entry.url.clone())
                        })
                    });
                    if let Some(url) = cached {
                        appearance["customImageUrl"] = json!(url);
                    } else if let Ok(bytes) = fs::read(&path) {
                        let kind = if bytes.starts_with(b"\x89PNG") {
                            "image/png"
                        } else if bytes.starts_with(b"\xff\xd8") {
                            "image/jpeg"
                        } else {
                            "image/webp"
                        };
                        let url = format!(
                            "data:{kind};base64,{}",
                            base64::engine::general_purpose::STANDARD.encode(bytes)
                        );
                        if let Ok(mut cache) = self.background_cache.lock() {
                            *cache = Some(CachedBackground {
                                name: name.to_owned(),
                                len,
                                modified,
                                url: url.clone(),
                            });
                        }
                        appearance["customImageUrl"] = json!(url);
                    }
                }
            }
        }
        appearance
    }
    pub fn active(&self) -> bool {
        self.gateway.is_some()
    }
    pub fn release_lock(&mut self) {
        self.dashboard = None;
        self.metadata.shutdown();
        let _ = self.lock.unlock();
    }
    pub async fn call(&mut self, method: &str, args: &[Value]) -> Result<Value> {
        let pending =
            self.preflight_settings_write(method, args.first().unwrap_or(&Value::Null))?;
        let mut result = self.call_inner(method, args).await;
        if method == "updateCodexEnhancements" {
            if let (Ok(snapshot), Some(input)) = (&mut result, args.first()) {
                let migrate = input["unifySessionHistory"] == true
                    && input["migrateExisting"] == true
                    || (input.get("preserveOfficialLogin").is_some()
                        && input["unifySessionHistory"] != false
                        && self.settings.codex_enhancements["unifySessionHistory"] == true
                        && self.config_path().exists());
                let restore =
                    input["unifySessionHistory"] == false && input["restoreExisting"] == true;
                if migrate || restore {
                    match self.history_update(restore) {
                        Ok(history) => snapshot["history"] = history,
                        Err(error) => snapshot["historyError"] = json!(error),
                    }
                    snapshot["historyRestorePending"] =
                        self.settings.codex_enhancements["pendingHistoryRestore"].clone();
                    snapshot["hasHistoryBackup"] =
                        json!(self.root.join("history-ledger.json").exists());
                }
            }
        }
        if result.is_err() {
            if let Some((source, baseline)) = pending {
                if *self.settings_source.lock().map_err(err)? == source {
                    *self.settings_intent_snapshot.lock().map_err(err)? = baseline;
                }
            }
        }
        if self.settings_problem.is_some()
            && read(&self.root.join("settings.json"))
                .ok()
                .flatten()
                .is_some_and(|source| serde_json::from_str::<Settings>(&source).is_ok())
        {
            self.settings_problem = None;
            if let Ok(value) = &mut result {
                if value.get("lastError").is_some() {
                    value["lastError"] = self.state()["lastError"].clone();
                }
            }
        }
        result
    }
    async fn call_inner(&mut self, method: &str, args: &[Value]) -> Result<Value> {
        if self.reset_pending {
            return Err("正在重置，请等待应用重新启动".into());
        }
        if method == "smokeStorageMigration" && self.isolated {
            let target = args
                .first()
                .and_then(|v| v["destination"].as_str())
                .ok_or("缺少隔离目标目录")?;
            let target = PathBuf::from(target);
            if !target.starts_with(&self.root) {
                return Err("迁移试验只能使用隔离根目录".into());
            }
            if self.active() {
                let _ = self.stop().await;
            }
            let mut progress = vec![];
            let mut state = self.migrate_storage_to(&target, |value| progress.push(value))?;
            state["migrationProgress"] = json!(progress);
            return Ok(state);
        }
        let live_toggle = method == "toggleClient"
            && args
                .first()
                .and_then(Value::as_str)
                .is_some_and(|id| matches!(id, "claude-cli" | "codex-cli"));
        if self.active()
            && (live_toggle
                || [
                    "saveProvider",
                    "switchClientProvider",
                    "updateCodexConfig",
                    "updateClaudeModels",
                    "updateProviderClientModel",
                    "setModelService",
                    "updateCompatibleServiceConfig",
                    "updateCodexEnhancements",
                    "repairInvalidCodexConfiguration",
                ]
                .contains(&method))
        {
            return file_write::with_live_configs(
                self.config_path(),
                self.gateway.as_ref().map(|g| g.claude_path.clone()),
                self.change_live_routes(method, args),
            )
            .await;
        }
        self.dispatch_call(method, args).await
    }
    async fn change_live_routes(&mut self, method: &str, args: &[Value]) -> Result<Value> {
        let input = args.first().cloned().unwrap_or(Value::Null);
        // A client-specific edit must not restore or republish another
        // client's files. Shared provider edits retain the full preflight.
        let scope = if matches!(method, "updateCodexConfig" | "updateCodexEnhancements")
            || (matches!(method, "switchClientProvider" | "updateProviderClientModel")
                && input["client"] == "codex")
            || (method == "toggleClient" && input == "codex-cli")
        {
            RouteScope::CodexOnly
        } else if method == "updateClaudeModels"
            || (matches!(method, "switchClientProvider" | "updateProviderClientModel")
                && input["client"] == "claude")
            || (method == "toggleClient" && input == "claude-cli")
        {
            RouteScope::ClaudeOnly
        } else {
            RouteScope::All
        };
        let mut gateway = self.gateway.take().unwrap();
        let restored = self.restore_gateway_config_for(&gateway, scope);
        let result = self.dispatch_call(method, args).await;
        let direct_restored = if result.is_ok() && method == "toggleClient" {
            match scope {
                RouteScope::CodexOnly if !self.client_enabled("codex") && gateway.codex_managed => {
                    complete_independent([
                        if self.selected().is_some() {
                            self.write_direct(false)
                        } else {
                            Ok(())
                        },
                        self.repair_direct_threads_now(),
                    ])
                }
                RouteScope::ClaudeOnly
                    if !self.client_enabled("claude") && gateway.claude.is_some() =>
                {
                    if self.selected_for("claude").is_some() {
                        self.write_claude_direct(false)
                    } else {
                        Ok(())
                    }
                }
                _ => Ok(()),
            }
        } else {
            Ok(())
        };
        let resumed = self.publish_routes_for(&mut gateway, scope).await;
        self.gateway = Some(gateway);
        let restored = complete_independent([restored, direct_restored]);
        if let Err(error) = restored {
            self.recovery_problem = Some(error);
        }
        match (result, resumed) {
            (Err(e), _) => Err(e),
            (Ok(_), Err(e)) => Err(format!("选择已保存，Gateway 更新失败，原请求继续运行：{e}")),
            (Ok(value), Ok(())) => {
                if method == "updateCodexConfig" {
                    self.codex_snapshot()
                } else if value.get("connections").is_some() {
                    let mut snapshot = self.providers().await;
                    if method == "switchClientProvider" {
                        self.apply_client_route(
                            &mut snapshot,
                            args.first().map(|v| text(v, "client")).unwrap_or("codex"),
                        );
                    }
                    // The recursive call sees the Gateway temporarily detached.
                    // Its Trace prerequisite is resolved by publish_routes above.
                    if let Some(warning) = value
                        .get("warning")
                        .filter(|_| value["tracePrerequisiteWarning"] != true)
                    {
                        snapshot["warning"] = warning.clone();
                    }
                    Ok(snapshot)
                } else if value.get("readiness").is_some() {
                    Ok(self.state())
                } else {
                    Ok(value)
                }
            }
        }
    }
    async fn dispatch_call(&mut self, method: &str, args: &[Value]) -> Result<Value> {
        let input = args.first().cloned().unwrap_or(Value::Null);
        match method {
            "inspectStorageMigration" => self.inspect_storage_migration(),
            "migrateStorage" => {
                let repair = input.as_bool().unwrap_or(false);
                let resume = self.active();
                if resume {
                    let _ = self.stop().await;
                }
                let mut progress = vec![];
                let migrated = self.migrate_storage(repair, |value| progress.push(value));
                let resumed = if resume { self.start().await } else { Ok(()) };
                let mut state = migrated?;
                if let Err(error) = resumed {
                    let report = state["storageMigrationResult"].take();
                    state = self.state();
                    state["storageMigrationResult"] = report;
                    state["warning"] = json!(format!("数据已迁移，Trace 未能恢复运行：{error}"));
                }
                state["migrationProgress"] = json!(progress);
                Ok(state)
            }
            "getServiceSwitching" => self.service_switching_snapshot(),
            "setServiceSwitching" => self.set_service_switching(&input),
            "updateProviderClientModel" => self.update_provider_client_model(&input).await,
            "getClientRoute" => self.client_route_snapshot(input.as_str().ok_or("无效客户端")?),
            "setClientRoute" => {
                let id=text(&input,"client");
                let provider_id=text(&input,"providerId");if !self.settings.connections.iter().any(|p|p.id==provider_id){return Err("模型服务不存在".into());}
                let model=text(&input,"model");client_wiring::checked_model(id,model)?;
                self.normalize_client_intent(id)?;
                let snapshot=self.client_route_snapshot(id)?;
                if !self.settings.other.contains_key("clientRoutes"){self.settings.other.insert("clientRoutes".into(),json!({}));}
                self.settings.other.get_mut("clientRoutes").unwrap()[id]=json!({"providerId":provider_id,"model":model,"enabled":snapshot["enabled"],"acceptedDigest":snapshot["configDigest"]});
                let saved = self.persist();
                let restored = self.restore_client_wiring(Some(id));
                let vscode = if id=="vscode" { self.restore_vscode_direct() } else { Ok(()) };
                let port=self.gateway.as_ref().map(|g|g.port);
                let applied = if let Some(port)=port { self.apply_client_wiring_for(port,Some(id)) }
                    else if id=="vscode" { self.write_vscode_direct(true) } else { Ok(()) };
                let result = complete_independent([saved, restored, vscode, applied]);
                self.recovery_problem = result.as_ref().err().cloned();
                if let Some(g) = self.gateway.as_ref() {
                    let clients = self.generic_routes();
                    {
                        let mut routes = g.routes.write().map_err(err)?;
                        routes.forwarding.add_clients(&clients);
                        routes.clients = clients;
                        routes.disabled_clients = self.disabled_clients();
                    }
                    g.bump_routes();
                }
                result?;
                self.client_route_snapshot(id)
            }
            "resumeTracing" => {
                self.recovery_problem = self.recover_runtime().err();
                if self.trace_desired()&&!self.active(){self.start().await?;}Ok(self.state())
            }
            "getMetadataState" => Ok(self.metadata.state()),
            "getSubscriptionNotices" => Ok(self.subscriptions.pool.notices()),
            "getSubscriptionAccounts" => Ok(self.subscriptions.snapshot().await),
            "setSubscriptionRouting" => {
                let service=text(&input,"platform");
                let policy:subscription_routing::Policy=serde_json::from_value(input["policy"].clone()).map_err(err)?;
                let snapshot=self.subscriptions.snapshot().await;
                for id in policy.account_order.iter().chain(policy.excluded_account_ids.iter()).chain(if policy.strategy=="fixed" {Some(&policy.fixed_account_id)}else{None}) {
                    let visible=snapshot["accounts"].as_array().is_some_and(|rows|rows.iter().any(|a|a["id"]==*id));
                    // API sign-out hides the row, while its sealed registration and routing metadata remain.
                    let registered=service=="chatgpt" && self.subscriptions.has_registered_api_account(id).await;
                    if subscription_routing::group(id)!=service || (!visible && !registered){return Err("策略中的账号不属于此订阅".into());}
                }
                self.subscriptions.pool.save(service,policy)?;
                Ok(self.subscriptions.snapshot().await)
            }
            "refreshSubscriptionUsage" => {self.subscriptions.refresh_usage(text(&input,"platform")).await?;Ok(self.subscriptions.snapshot().await)} ,
            "beginSubscriptionSignIn" => self.subscriptions.begin_input(&input).await,
            "cancelSubscriptionSignIn" => Ok(self.subscriptions.cancel().await),
            "subscriptionTestAuthorizationUrl" => Ok(json!(self.subscriptions.test_url().await?)),
            "getDiagnosticPreview" => Ok(self.diagnostic_bundle(input)),
            "recordFrontendDiagnostic" => {
                let category = text(&input, "category");
                let event = text(&input, "event");
                let level = text(&input, "level");
                let summary = text(&input, "summary");
                let id = self.app_diagnostics.record(
                    if category.is_empty() { "frontend" } else { category },
                    if event.is_empty() { "ui_error" } else { event },
                    if matches!(level, "info" | "warning" | "error") { level } else { "error" },
                    if summary.is_empty() { "前端异常" } else { summary },
                    input.get("detail").cloned().unwrap_or(Value::Null),
                );
                Ok(json!({ "eventId": id }))
            }
            "setOfficialCodexLocation" => {
                let loc = input.get("location").and_then(Value::as_str);
                let mut result = self.set_official_codex_location(loc)?;
                result["snapshot"] = self.subscriptions.snapshot().await;
                Ok(result)
            }
            "connectSubscriptionAccount" => {
                let id = input.as_str().ok_or("无效订阅账号")?;
                if self.settings.other.get("removedSubscriptionAccounts").and_then(Value::as_array).is_some_and(|rows| rows.iter().any(|row| row["id"] == id)) {
                    let snapshot = self.subscriptions.snapshot().await;
                    if snapshot["flow"]["status"] != "complete" || snapshot["flow"]["accountId"] != id { return Err("此账号已从 Deck 移除，请重新添加或导入".into()); }
                }
                let mut provider = self.subscriptions.provider(input.as_str().ok_or("无效订阅账号")?).await?;
                if !self.codex_native_official(&provider) {native_auth::prepare(&self.subscriptions,&mut provider).await?;}
                self.subscriptions.pool.recovered(&provider.subscription_account_id);
                let before = self.settings.clone();
                if let Some(rows) = self.settings.other.get_mut("removedSubscriptionAccounts").and_then(Value::as_array_mut) { rows.retain(|row| row["id"] != id); }
                if !self.settings.connections.iter().any(|p|p.id==provider.id) { self.settings.connections.push(provider); }
                if let Err(error) = self.persist() { self.settings = before; return Err(error); }
                Ok(self.providers().await)
            }
            "getConfigurationRemovalImpact" => {
                let providers: Vec<String> = serde_json::from_value(input["providerIds"].clone()).map_err(err)?;
                let accounts: Vec<String> = serde_json::from_value(input.get("accountIds").cloned().unwrap_or(json!([]))).map_err(err)?;
                Ok(json!(self.removal_impact(&providers, &accounts)))
            }
            "removeSubscriptionAccounts" => self.remove_subscription_accounts(&input).await,
            "renameSubscriptionAccount" => {
                let id=text(&input,"accountId"); let label=text(&input,"label").trim();
                if label.is_empty() || label.chars().count()>80 || label.chars().any(char::is_control) { return Err("账号名称须为 1–80 个字符".into()); }

                self.subscriptions.rename(id,label).await?;
                if let Some(p)=self.settings.connections.iter_mut().find(|p|p.subscription_account_id==id) { p.display_name=label.into(); self.persist()?; }
                Ok(self.providers().await)
            }
            "signOutSubscriptionAccount" => {
                if imported_subscriptions::is_imported(input.as_str().unwrap_or("")) {return self.remove_imported_account(input.as_str().unwrap());}
                // Clearing one registration must not tear down other accounts' in-flight replies.
                // Already accepted requests own their credential snapshot; new requests observe sign-out.
                self.subscriptions.sign_out_input(&input).await
            }
            "detectClientInstallations" => {
                self.client_installations_job()()
            }
            "getModelClients" => Ok(json!(self.model_clients())),
            "inspectClientInstallation" => {
                let id = text(&input,"client");
                let path = self.inspect_client_installation(id, text(&input,"location"))?;
                Ok(json!({"location":path,"installed":true,"modelManagement":true}))
            }
            "addModelClient" | "removeModelClient" => {
                let id = input.as_str().ok_or("无效客户端")?;
                let catalog: Value = serde_json::from_str(crate::embedded_assets::clients()?).map_err(err)?;
                if !catalog.as_array().is_some_and(|rows|rows.iter().any(|row|row["id"]==id)) { return Err("未知客户端".into()); }
                let id = client_installations::canonical_id(id);
                // Explicit null restores automatic discovery; omitted retains the saved choice.
                let restore_detection = method == "addModelClient" && args.get(1).is_some_and(Value::is_null);
                let location = if method == "addModelClient" {
                    args.get(1).and_then(Value::as_str).map(|path| self.inspect_client_installation(id,path)).transpose()?
                } else { None };
                let active_installation = self.root.join(format!("client-wiring-{id}.json")).exists()
                    || (self.gateway.is_some() && ((self.client_enabled(id) && self.client_configured(id))
                        || self.settings.other.get("clientRoutes").and_then(|routes|routes.get(id)).is_some_and(|route|route["enabled"]!=false && !text(route,"providerId").is_empty())));
                let changing_location = location.is_some() || restore_detection;
                let recovered = if changing_location && active_installation { self.restore_client_wiring(Some(id)) } else { Ok(()) };
                let direct_restored = if id == "vscode" && changing_location { self.restore_vscode_direct() } else { Ok(()) };
                let mut clients = self.model_clients();
                if method == "removeModelClient" {
                    if ingress::valid_client(id)&&self.settings.other.get("clientRoutes").and_then(|r|r.get(id)).is_some_and(|r|r["enabled"]!=false){Box::pin(self.call("toggleClient",&[json!(id)])).await?;}
                    clients.retain(|client|client!=id);
                }
                else if !clients.iter().any(|client|client==id) {
                    if !catalog.as_array().is_some_and(|rows|rows.iter().any(|row|row["id"]==id && row["modelManagement"]==true)) { return Err("暂不支持此客户端的模型配置".into()); }
                    if location.is_none() && !self.client_discovery().installed(id) { return Err("未检测到客户端安装，请先安装、定位已装目录或重新检测".into()); }
                    if location.is_none() && !self.client_discovery().management_supported(id) { return Err("当前客户端版本不支持模型配置，请更新后重试".into()); }
                    clients.push(id.to_owned());
                }
                let value=json!(clients);
                self.settings.other.insert("modelClients".into(), value.clone());
                self.settings.other.insert("modelClientsVersion".into(),json!(2));
                let locations_before = self.settings.other.get("clientInstallationLocations").cloned();
                if location.is_some() || restore_detection {
                    let mut locations = locations_before.clone().unwrap_or(json!({}));
                    if !locations.is_object() {
                        self.backup_client_repair("client-installation-locations", &locations.to_string())?;
                        locations = json!({});
                    }
                    if let Some(location) = location { locations[id] = json!(location); }
                    else { locations.as_object_mut().unwrap().remove(id); }
                    self.settings.other.insert("clientInstallationLocations".into(),locations);
                }
                let persisted = self.persist();
                let applied = if changing_location {
                    if let Some(gateway) = &self.gateway { self.apply_client_wiring_for(gateway.port, Some(id)) }
                    else if id == "vscode" { self.write_vscode_direct(false) } else { Ok(()) }
                } else { Ok(()) };
                complete_independent([persisted, recovered, direct_restored, applied])?;
                Ok(value)
            }
            "getState" | "refresh" => Ok(self.state()),
            "getProviders" => Ok(self.providers().await),
            "previewConfigurationImport" => self.preview_import(&input).await,
            "importConfigurations" => self.apply_import(&input).await,
            "getBackupHistory" => self.backup_history(),
            "restoreBackup" => {
                let resume = self.active();
                if resume {
                    if let Err(error) = self.stop().await {
                        eprintln!("恢复备份前暂停 Trace 提示：{error}");
                    }
                }
                let restored = self.restore_backup(&input);
                let resumed = if resume { self.start().await } else { Ok(()) };
                match (restored, resumed) {
                    (Err(error), _) => Err(error),
                    (Ok(mut value), Err(error)) => {
                        value["warning"] = json!(format!("备份已恢复，Trace 未能恢复运行：{error}"));
                        Ok(value)
                    }
                    (Ok(value), Ok(())) => Ok(value),
                }
            }
            "repairUnreadableSettings" => {
                let source = read(&self.root.join("settings.json"))?.ok_or("设置文件不存在")?;
                let backup = self.save_backup("settings-backup", "json", &source)?;
                let settings = Settings::default();
                let updated = Self::settings_document(&settings)?;
                write_checked(&self.root.join("settings.json"), &source, &updated)?;
                self.settings = settings;
                self.settings_problem = None;
                *self.settings_source.lock().map_err(err)? = Some(updated);
                Ok(json!({"backupPath":backup,"lostProviderSettings":true}))
            }
            "repairInvalidCodexConfiguration" => {
                let source = read(&self.config_path())?.unwrap_or_default();
                let backup = self.save_backup("config-backup", "toml", &source)?;
                let auth_sync = self.sync_official_codex_auth(true).await.map(|_| ());
                let written = self.write_direct(false);
                complete_independent([auth_sync, written])?;
                Ok(
                    json!({"backupPath":backup,"mode":if self.selected().is_some(){"compatible"}else{"official"},"conflicts":[]}),
                )
            }
            "repairClientProviderSwitch" => {
                let mut request = input.clone();
                let client = text(&input, "client");
                if !["codex", "claude"].contains(&client) { return Err("此客户端不需要修复配置".into()); }
                if input.get("providerId").is_none() {
                    request["providerId"] = if self.settings.other.get(&format!("{client}PreferredMode")) == Some(&json!("official")) { Value::Null } else { self.settings.selected[client].clone() };
                }
                if !request["providerId"].is_null()
                    && !request["providerId"].as_str().is_some_and(|id| self.settings.connections.iter().any(|provider| provider.id == id)) {
                    return Err("连接不存在，配置未修改".into());
                }
                let repaired = self.repair_active_client(client)?;
                if self.active() && request["providerId"] == self.settings.selected[client] {
                    if !repaired {
                        if client == "codex" && self.config_path().exists() { self.write_direct(true)?; }
                        else if client == "claude" && self.claude_path().exists() { self.write_claude_direct(true)?; }
                    }
                    return Ok(self.providers().await);
                }
                request["takeOverExternalConfig"] = json!(true);
                Box::pin(self.call("switchClientProvider", &[request])).await
            }
            "getDashboardUrl" => Ok(json!(self.dashboard_url().await?)),















            "getTraceStats" => Ok(self.store.lock().map_err(err)?.stats()),
            "inspectTraceIndexRepair" => self.store.lock().map_err(err)?.inspect_repair(),
            "applyTraceIndexRepair" => {
                if self.request_busy() {
                    return Err("当前有请求正在进行，请等待完成后再修复索引".into());
                }
                self.store.lock().map_err(err)?.apply_repair(input.as_str())
            }
            "clearHistory" => {
                if self.request_busy() {
                    return Err("当前有请求正在进行，请等待完成后再删除记录".into());
                }
                self.store.lock().map_err(err)?.clear()?;
                Ok(self.state())
            }
            "clearTraceBackground" => {
                self.settings.trace_appearance["customImageFile"] = json!("");
                self.settings.trace_appearance["skin"] = json!("classic");
                self.persist()?;
                Ok(self.state())
            }
            "getUpdateState" => Ok(self.update_state()),
            "checkForUpdates"=>self.updates.check().await,
            "checkForAutomaticUpdates"=>{
                let state = self.updates.state();
                if state["status"] != "idle" { Ok(state) }
                else { self.updates.check().await }
            },
            "downloadAutomaticUpdate"=>{
                let state = self.updates.state();
                if !self.automatic_update_eligible() || state["status"] != "available" { Ok(state) }
                else { self.updates.download_with(true) }
            },
            "downloadUpdate"=>self.updates.download_with(false),
            "cancelUpdate"=>self.updates.cancel(),
            "restartAndInstall" => {
                // Validate the immutable release before changing a working route.
                let path = self.updates.installer().await?;
                self.stop_for_install(&path).await
            },
            "repairApplication"=>Err("快速修复必须由共享修复流程发起".into()),
            "resetApplication"=>{
                if !self.isolated || !std::env::args().any(|arg|arg=="--rpc") {return Err("重置必须由原生主窗口发起".into());}
                let reset_clients=input["resetClientConfigs"].as_bool().ok_or("无效重置选项")?;
                let job=self.prepare_reset(reset_clients).await?;
                self.launch_reset(job).await
            }
            "getApplicationResetResult"=>{
                let source=read(&self.root.join("application-reset-result.json"))?;
                source.map(|source|serde_json::from_str::<Value>(&source).map_err(err)).transpose().map(|value|value.unwrap_or(Value::Null))
            }
            "ackApplicationResetResult"=>{
                let path=self.root.join("application-reset-result.json");let before=read(&path)?;
                let mut result:Value=serde_json::from_str(before.as_deref().ok_or("重置结果不存在")?).map_err(err)?;
                if input["atMs"]!=result["atMs"] {return Err("重置结果已变化，请重新查看".into());}
                result["noticeSeen"]=json!(true);write_checked(&path,before.as_deref().ok_or("重置结果不存在")?,&result.to_string())?;Ok(Value::Null)
            }
            "isChatGptRunning"=>{
                if self.isolated{return Ok(json!(false));}
                #[cfg(unix)]{let output=std::process::Command::new("/bin/ps").args(["-A","-o","comm="]).output().map_err(err)?;let running=String::from_utf8_lossy(&output.stdout).lines().any(|line|line.ends_with("/Codex")||line.ends_with("/ChatGPT"));Ok(json!(running))}
                #[cfg(not(unix))]{
                    let mut command=std::process::Command::new("tasklist.exe");
                    command.args(["/FO","CSV","/NH"]);
                    #[cfg(windows)]
                    {
                        use std::os::windows::process::CommandExt;
                        command.creation_flags(0x08000000);
                    }
                    let output=command.output().map_err(err)?;
                    Ok(json!(String::from_utf8_lossy(&output.stdout).lines().any(|line|line.to_lowercase().starts_with("\"codex.exe\"")||line.to_lowercase().starts_with("\"chatgpt.exe\""))))
                }
            },
            "setStartupEnabled"=>{let enabled=input.as_bool().ok_or("无效启动设置")?;if self.isolated{return Err("隔离验证不注册系统登录项".into());}self.settings.startup_enabled=enabled;self.persist()?;Ok(self.state())},
            "updateTraceDirectories" => {
                let trace_changed = input["traceRoot"].as_str().is_some_and(|path| Path::new(path) != self.trace_root());
                let claude_changed = input["claudeConfigDir"].as_str().is_some_and(|path| Path::new(path) != self.claude_dir());
                let resume = self.active() && (trace_changed || claude_changed);
                let stopped = if resume { self.stop().await } else { Ok(()) };
                let released = if claude_changed { self.release_claude_direct() } else { Ok(()) };
                let updated = self.update_directories(&input);
                let reapplied = if updated.is_ok() && claude_changed { self.write_claude_direct(false) } else { Ok(()) };
                let resumed = if resume { self.start().await } else { Ok(()) };
                complete_independent([stopped, released, updated.map(|_| ()), reapplied, resumed])?;
                Ok(self.state())
            },
            "setModelService" => {
                let client=text(&input,"client");if !["codex","claude"].contains(&client){return Err("无效客户端".into());}
                let id=if input["enabled"]==true {self.settings.selected[client].as_str().ok_or("请先保存并选择连接")?.to_string()}else{String::new()};
                Box::pin(self.call("switchClientProvider",&[json!({"client":client,"providerId":if id.is_empty(){Value::Null}else{json!(id)}})])).await?;
                Box::pin(self.call("getModelServices",&[])).await
            }
            "updateCompatibleServiceConfig" => {
                let selected=self.selected().ok_or("请先保存并选择连接")?;
                let mut update=serde_json::to_value(selected).map_err(err)?;
                for (key,value) in input.as_object().ok_or("无效连接设置")?{update[key]=value.clone();}
                if !extension::automatic_adapter(text(&update,"adapter")) {if let Some(format)=input["codexApiFormat"].as_str(){update["adapter"]=json!(format);}}
                Box::pin(self.call("saveProvider",&[update])).await?;
                Box::pin(self.call("getCompatibleServiceConfig",&[])).await
            }
            "getClaudeModels" => Ok(self.claude_models()),
            "getClaudeDesktopSync" => self.desktop_snapshot(),
            "updateClaudeDesktopSync"=>{
                let enabled=input.as_bool().ok_or("无效开关")?;
                self.settings.claude_desktop["syncEnabled"]=json!(enabled);self.persist()?;
                let outcome=if enabled{self.desktop_apply(self.desktop_gateway_port())}else{self.desktop_restore()};
                if let Err(ref error)=outcome {self.settings.claude_desktop["syncWarning"]=json!(error);}
                else if let Some(options)=self.settings.claude_desktop.as_object_mut(){options.remove("syncWarning");}
                self.persist()?;
                let mut snapshot=self.desktop_snapshot().unwrap_or_else(|_|json!({"enabled":enabled,"supported":cfg!(any(target_os="macos",target_os="windows")),"active":false,"modelCount":0}));
                if let Err(error)=outcome {snapshot["warning"]=json!(error);snapshot["detail"]=snapshot["warning"].clone();}
                Ok(snapshot)
            },
            "getCodexConfig" => self.codex_snapshot(),
            "getCodexEnhancements" => Ok(
                json!({"preserveOfficialLogin":self.settings.codex_enhancements["preserveOfficialLogin"],"authMode":self.auth_mode(),"unifySessionHistory":self.settings.codex_enhancements["unifySessionHistory"],"historyRestorePending":self.settings.codex_enhancements["pendingHistoryRestore"],"hasHistoryBackup":self.root.join("history-ledger.json").exists()}),
            ),
            "updateCodexEnhancements"=>{
                let mut changed=false;
                for key in ["preserveOfficialLogin","unifySessionHistory"]{if let Some(v)=input.get(key){if !v.is_boolean(){return Err("无效增强设置".into());}self.settings.codex_enhancements[key]=v.clone();changed=true;}}
                if !changed{return Err("无效增强设置".into());}self.persist()?;
                // A local preference does not create an unused external CLI home.
                if self.selected().is_some() || self.config_path().exists() || self.root.join("codex-direct.json").exists() || self.active() {
                    self.prepare_first_client_home("codex")?;
                    // A history preference is not a provider switch. A hand-written
                    // third-party route already using the history alias needs no rewrite.
                    let custom_alias = self.selected().is_none() && self.config().is_ok_and(|d|
                        d.get("model_provider").and_then(Item::as_str) == Some("xwx_deck")
                        && provider_field(&d, "xwx_deck", "base_url").and_then(Item::as_str).is_some()
                        && !uses_official_codex_route(&d, "xwx_deck"));
                    if !custom_alias {
                        let auth_sync = self.sync_official_codex_auth(false).await.map(|_| ());
                        let written = self.write_direct(false);
                        complete_independent([auth_sync, written])?;
                    }
                }
                Box::pin(self.call("getCodexEnhancements", &[])).await
            }
            "dismissOfficialQuotaReminder" => {
                let account_key = text(&input, "accountKey");
                if account_key.is_empty() {
                    return Err("缺少官方账号标识".into());
                }
                let reset_at = input["resetAt"].as_u64();
                self.mark_official_quota_reminded(account_key, reset_at, true);
                Ok(json!({"ok":true}))
            }
            "getCompatibleServiceConfig" => Ok(
                self.selected().map(|p|json!({"displayName":p.display_name,"providerPreset":p.provider_preset,"baseUrl":p.base_url,"bearerToken":p.bearer_token,"codexApiFormat":p.codex_api_format})).unwrap_or_else(||json!({"displayName":"自定义连接","providerPreset":"custom","baseUrl":"","bearerToken":"","codexApiFormat":"responses"})),
            ),
            "getModelServices" => Ok(
                json!({"claude":self.selected_for("claude").is_some(),"codex":self.selected().is_some(),"claudeStatus":self.claude_service()?}),
            ),
            "getClaudeEnvironmentOverrides" => Ok(self.env_overrides()),
            "clearClaudeEnvironmentOverrides" => {
                Err("进程环境变量需要在启动来源中移除并重启客户端；未修改系统环境".into())
            }
            "validateProvider" => {
                let model = match input.get("model") {
                    None => None,
                    Some(Value::String(value)) if !value.trim().is_empty() && value.len() <= 512 => Some(value.trim()),
                    _ => return Err("无效模型名称".into()),
                };
                self.validate(text(&input, "providerId"), model).await
            },
            "updateClaudeModels" => {
                self.apply_model_target("claude", &input)?;
                let mut models = self.claude_models();
                if !models.is_object() { models = json!({}); }
                for role in ["fable", "opus", "sonnet", "haiku"] {
                    if let Some(v) = input.get(role) {
                        if !v.is_string() {
                            return Err("无效模型".into());
                        }
                        models[role] = v.clone();
                    }
                }
                if let Some(id) = self.settings.selected["claude"].as_str() {
                    let p = self
                        .settings
                        .connections
                        .iter_mut()
                        .find(|p| p.id == id)
                        .ok_or("连接不存在")?;
                    p.claude_models = models.clone();
                } else {
                    self.settings.claude_models = models.clone();
                }
                self.persist()?;
                self.write_claude_direct(false)?;
                self.refresh_desktop_selection()?;
                Ok(models)
            }
            "toggleClient" => {
                if let Some(id)=input.as_str().filter(|id|ingress::valid_client(id)) {
                    let routes=self.settings.other.get("clientRoutes").and_then(Value::as_object).ok_or("客户端未配置")?;
                    let route=routes.get(id).ok_or("客户端未配置")?;let enabled=route["enabled"]==false;
                    self.settings.other.get_mut("clientRoutes").unwrap()[id]["enabled"]=json!(enabled);
                    let saved=self.persist();
                    let restored=if !enabled { self.restore_client_wiring(Some(id)) } else { Ok(()) };
                    let vscode=if id=="vscode" { self.restore_vscode_direct() } else { Ok(()) };
                    let port=self.gateway.as_ref().map(|g|g.port);
                    let applied=if enabled { if let Some(port)=port {self.apply_client_wiring_for(port,Some(id))}else if id=="vscode"{self.write_vscode_direct(true)}else{Ok(())} }else{Ok(())};
                    let result=complete_independent([saved,restored,vscode,applied]);
                    self.recovery_problem=result.as_ref().err().cloned();
                    if let Some(g) = self.gateway.as_ref() {
                        let clients = self.generic_routes();
                        {
                            let mut routes = g.routes.write().map_err(err)?;
                            routes.forwarding.add_clients(&clients);
                            routes.clients = clients;
                            routes.disabled_clients = self.disabled_clients();
                        }
                        g.bump_routes();
                    }
                    result?;
                    return Ok(self.state());
                }
                let client = match input.as_str() {
                    Some("claude-cli") => "claude",
                    Some("codex-cli") => "codex",
                    _ => return Err("无效客户端".into()),
                };
                self.settings.client_enabled[client] = json!(!self.client_enabled(client));
                self.persist()?;
                Ok(self.state())
            }
            "disableBreaksCodex" => Ok(json!(self.client_enabled("codex") && self.selected().is_some_and(|p|self.needs_gateway(p,"codex")))),
            "saveProvider" => {
                let name = text(&input, "displayName");
                if name.trim().is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
                    return Err("名称需为 1–80 个字符，不能包含控制字符".into());
                }
                let base = text(&input, "baseUrl").trim_end_matches('/');
                let url = reqwest::Url::parse(base).map_err(err)?;
                if !["http", "https"].contains(&url.scheme())
                    || !url.username().is_empty()
                    || url.password().is_some()
                    || url.query().is_some()
                    || url.fragment().is_some()
                {
                    return Err("无效的 API 地址".into());
                }
                let adapter = text(&input, "adapter");
                if ![
                    "responses",
                    "auto",
                    "chat-completions",
                    "anthropic-messages",
                    "gemini",
                ]
                .contains(&adapter) && !extension::adapter_supported(adapter)
                {
                    return Err("无效协议".into());
                }
                // A new connection must never reuse a renamed connection's identity.
                let supplied_id = text(&input, "id");
                let id = if supplied_id.is_empty() {
                    let stem = if name.bytes().all(|c|c.is_ascii_alphanumeric() || c==b'_' || c==b'-') && !["openai","xwx_deck"].contains(&name.to_lowercase().as_str()) {name.to_string()} else {format!("provider-{}",&storage::digest(name.as_bytes())[..12])};
                    let mut candidate = stem.clone();
                    let mut suffix = 2;
                    while self.settings.connections.iter().any(|p| p.id == candidate) {
                        candidate = format!("{}-{}", stem, suffix);
                        suffix += 1;
                    }
                    candidate
                } else {
                    supplied_id.to_string()
                };
                let old = self.settings.connections.iter().find(|p| p.id == id);
                if old.is_some_and(|p| !p.subscription_account_id.is_empty()) { return Err("订阅账号请在订阅账号页面管理".into()); }
                let mut provider = Provider {
                    other: old.map(|p|p.other.clone()).unwrap_or_default(),
                    subscription_account_id: String::new(),
                    account_label: String::new(),
                    official: false,
                    oauth: false,
                    id: id.clone(),
                    codex_provider_id: old.map(|p|p.codex_provider_id.clone()).filter(|id|!id.is_empty()).unwrap_or_else(||id.clone()),
                    display_name: name.into(),
                    provider_preset: input["providerPreset"].as_str().unwrap_or("custom").into(),
                    base_url: base.into(),
                    bearer_token: text(&input, "bearerToken").into(),
                    adapter: adapter.into(),
                    codex_api_format: input["codexApiFormat"].as_str().filter(|v|["responses","chat-completions","anthropic-messages","gemini"].contains(v)).unwrap_or_else(||if adapter=="auto" || extension::automatic_adapter(adapter){old.map(|p|p.codex_api_format.as_str()).filter(|s|!s.is_empty()).unwrap_or(extension::default_protocol(adapter))}else{adapter}).into(),
                    codex_model: input
                        .get("codexModel")
                        .and_then(Value::as_str)
                        .unwrap_or_else(|| old.map(|p| p.codex_model.as_str()).unwrap_or(""))
                        .into(),
                    codex_context_window: old.map(|p| p.codex_context_window).unwrap_or(0),
                    claude_models: old
                        .map(|p| p.claude_models.clone())
                        .unwrap_or_else(|| json!({"fable":"","opus":"","sonnet":"","haiku":""})),
                };
                extension::normalize_provider(&mut provider);
                if let Some(index) = self.settings.connections.iter().position(|p| p.id == id) {
                    self.settings.connections[index] = provider;
                } else {
                    self.settings.connections.push(provider);
                }
                self.persist()?;
                if self.settings.selected["codex"] == id
                    && (self.codex_home().exists()
                        || self.config_path().exists()
                        || self.root.join("codex-direct.json").exists())
                {
                    self.write_direct(false)?;
                }
                if self.settings.selected["claude"]==id {self.write_claude_direct(false)?;self.refresh_desktop_selection()?;}
                if !self.active() && self.settings.other.get("clientRoutes").and_then(|routes| routes.get("vscode")).is_some_and(|route| route["providerId"]==id) {
                    self.write_vscode_direct(false)?;
                }
                Ok(self.providers().await)
            }
            "switchClientProvider" => {
                let client = text(&input, "client");
                if !crate::edition::config::PROVIDER_CLIENTS.contains(&client) {
                    return Err("无效客户端".into());
                }
                let selected = input.get("providerId").cloned().unwrap_or(Value::Null);
                if !selected.is_null()
                    && !self
                        .settings
                        .connections
                        .iter()
                        .any(|p| Some(p.id.as_str()) == selected.as_str())
                {
                    return Err("连接不存在".into());
                }
                if !selected.is_null() {
                    let remembered=self.settings.other.entry("rememberedProviderIds").or_insert_with(||json!({}));remembered[client]=selected.clone();
                }
                self.settings.other.insert(format!("{client}PreferredMode"),json!(if selected.is_null(){"official"}else{"compatible"}));
                self.settings.selected[client] = selected;
                self.persist()?;
                if self.settings.selected[client].is_string() && matches!(client, "codex" | "claude") {
                    self.prepare_first_client_home(client)?;
                }
                let takeover = input["takeOverExternalConfig"].as_bool().unwrap_or(false);
                let old_alias = if client == "codex" {
                    self.config().ok().as_ref().and_then(|config| provider_field(config, "xwx_deck", "base_url")).and_then(Item::as_str).map(str::to_string)
                } else { None };
                let old_auth = if client == "codex" {self.config().ok().as_ref().and_then(|config| provider_field(config, "xwx_deck", "auth")).map(ToString::to_string)} else {None};
                if client == "codex" {
                    let auth_sync = self.sync_official_codex_auth(true).await.map(|_| ());
                    let native_prepared = self.prepare_native_auth().await;
                    let direct_written = self.write_direct(takeover);
                    complete_independent([auth_sync, native_prepared, direct_written])?;
                } else if client == "claude" {
                    if takeover { self.desktop_reauthorize()?; }
                    self.write_claude_direct(takeover)?;
                    self.refresh_desktop_selection()?;
                }
                let mut snapshot = self.providers().await;
                let route = self.selected_for(client).map(|p|self.client_route(p,client))
                    .unwrap_or_else(||json!({"traceRequired":false,"reason":"none","directSupported":true,"model":"","wire":""}));
                snapshot["traceRequired"] = route["traceRequired"].clone();
                snapshot["traceRequirementReason"] = route["reason"].clone();
                snapshot["directSupported"] = route["directSupported"].clone();
                snapshot["model"] = route["model"].clone();
                snapshot["wire"] = route["wire"].clone();
                snapshot["tracePrerequisiteWarning"] = json!(false);
                let trace_notice = snapshot["warning"].is_null() && route["traceRequired"] == true && !self.active();
                if trace_notice {
                    snapshot["warning"] = json!(if route["reason"] == "preserve-official-login" {
                        "选择已保存。保留官方登录时，第三方请求需要开启 Trace 后通过 Gateway 转发。"
                    } else {
                        "选择已保存，需要开启 Trace 后用于客户端请求。"
                    });
                    snapshot["tracePrerequisiteWarning"] = json!(true);
                }
                if let Some(old) = old_alias {
                    let current_config = self.config()?;
                    let changed_auth = self.settings.other.get("traceDesiredEnabled") != Some(&json!(true))
                        && provider_field(&current_config, "xwx_deck", "auth").map(ToString::to_string) != old_auth;
                    if snapshot["traceRequired"] != true && (changed_auth || provider_field(&current_config, "xwx_deck", "base_url").and_then(Item::as_str) != Some(old.as_str())) {
                        snapshot["warning"] = json!("客户端连接配置已更新。运行中的 Codex 可能缓存旧配置，重启 Codex 后可继续原会话。");
                    }
                }
                Ok(snapshot)
            }
            "updateCodexConfig" => {
                self.apply_model_target("codex", &input)?;
                if let Some(id) = self.settings.selected["codex"].as_str() {
                    let p = self
                        .settings
                        .connections
                        .iter_mut()
                        .find(|p| p.id == id)
                        .ok_or("连接不存在")?;
                    if let Some(model) = input["compatibleModel"].as_str() {
                        p.codex_model = model.into();
                    }
                    if let Some(window) = input.get("modelContextWindow") {
                        p.codex_context_window = if window.is_null() { 0 } else { window.as_u64().ok_or("无效上下文长度")? };
                    }
                    self.persist()?;
                    let auth_sync = self.sync_official_codex_auth(false).await.map(|_| ());
                    let native_prepared = self.prepare_native_auth().await;
                    let direct_written = self.write_direct(false);
                    complete_independent([auth_sync, native_prepared, direct_written])?;
                } else {
                    if let Some(model)=input["officialModel"].as_str(){self.settings.codex_models["official"]=json!(model);}
                    if let Some(window)=input.get("modelContextWindow"){let window=if window.is_null(){0}else{window.as_u64().ok_or("无效上下文长度")?};self.settings.codex_models["officialContextWindow"]=json!(window);}
                    self.persist()?;
                    self.write_direct(false)?;
                }
                let mut snapshot = self.codex_snapshot()?;
                if snapshot["traceRequired"] == true && !self.active() {
                    snapshot["warning"] = json!(if snapshot["traceRequirementReason"] == "preserve-official-login" {
                        "模型选择已保存。保留官方登录时，第三方请求需要开启 Trace 后通过 Gateway 转发。"
                    } else { "模型选择已保存，需要开启 Trace 后用于客户端请求。" });
                    snapshot["tracePrerequisiteWarning"] = json!(true);
                }
                Ok(snapshot)
            }
            "deleteProvider" => {
                let id = input.as_str().ok_or("无效连接")?;
                let impact = self.removal_impact(&[id.to_string()], &[]);
                if !impact.is_empty() { return Err(format!("请先在模型页切换以下客户端，再移除配置：{}", impact.join("、"))); }
                let before = self.settings.clone();
                self.prune_removed_connections(&[id.to_string()]);
                if let Err(error) = self.persist() { self.settings = before; return Err(error); }
                self.refresh_removal_routes();
                Ok(self.providers().await)
            }
            "fetchProviderModels" | "fetchModels" => {
                let provider = if method == "fetchProviderModels" {
                    self.settings
                        .connections
                        .iter()
                        .find(|p| p.id == text(&input, "providerId"))
                } else {
                    self.selected()
                };
                if method == "fetchModels" && input.get("expectedProviderId").is_some() && input["expectedProviderId"] != self.settings.selected["codex"] { return Err("连接已切换，请重新加载模型目录".into()); }
                let Some(provider) = provider else {return self.official_catalog(input["refresh"]==true).await;};
                if provider.subscription_account_id.is_empty() {
                    self.connection_catalog(provider, input["refresh"] == true).await
                } else {
                    let entries = self.catalog(provider).await?;
                    let enriched = self.catalog_context().enrich_subscription(provider, entries)?;
                    if publishes_codex_catalog(provider) {
                        let rows = enriched.as_array().map(Vec::as_slice).unwrap_or(&[]);
                        self.catalog_context().publish_catalog(provider, rows)?;
                    }
                    Ok(enriched)
                }
            }
            "setAutomaticUpdates" => {
                let enabled = input.as_bool().ok_or("无效更新设置")?;
                let before = self.settings.automatic_updates;
                self.settings.automatic_updates = enabled;
                if let Err(error) = self.persist() { self.settings.automatic_updates = before; return Err(error); }
                Ok(self.state())
            }
            "setLanguage" => {
                let language = input.as_str().ok_or("无效语言")?;
                if !crate::language::is_supported(language) { return Err("无效语言".into()); }
                let before = self.settings.language.clone();
                self.settings.language = Some(language.into());
                if let Err(error) = self.persist() { self.settings.language = before; return Err(error); }
                let mut store = self.store.lock().map_err(err)?;
                store.language = language.into();
                let _ = store.events.send(format!("event: theme\ndata: {}\n\n", json!({"theme":store.theme,"language":store.language})));
                drop(store);
                Ok(self.state())
            }
            "setTheme" => {
                let theme = input.as_str().ok_or("无效主题")?;
                if !["day", "night", "system"].contains(&theme) {
                    return Err("无效主题".into());
                }
                self.settings.theme = theme.into();
                self.persist()?;
                let mut store = self.store.lock().map_err(err)?;
                store.theme = theme.into();
                let _ = store.events.send(format!("event: theme\ndata: {}\n\n", json!({"theme":theme})));
                drop(store);
                Ok(self.state())
            }
            "setTraceAppearance" => {
                for key in [
                    "skin",
                    "showThroughput",
                    "customImageFit",
                    "customImageOverlay",
                ] {
                    if let Some(v) = input.get(key) {
                        self.settings.trace_appearance[key] = v.clone();
                    }
                }
                self.persist()?;
                Ok(self.state())
            }
            "setTraceStoragePolicy" => {
                for key in ["usageOnly", "clearDetails"] {
                    if input.get(key).is_some_and(|v| !v.is_boolean()) {
                        return Err("无效的详细记录选项".into());
                    }
                }
                if let Some(value) = input.get("limitGB") {
                    let limit = value.as_f64().ok_or("无效容量")?;
                    if !limit.is_finite() || limit < 0.0 {
                        return Err("无效容量".into());
                    }
                }
                if input["clearDetails"] == true
                    && !input["usageOnly"].as_bool().unwrap_or(self.settings.trace_usage_only())
                {
                    return Err("请先选择仅记录用量，再清理已有详细记录".into());
                }
                if input.get("clearUsage").is_some_and(|v| !v.is_boolean()) {
                    return Err("无效的用量清理选项".into());
                }
                if input["clearUsage"] == true && input["limitGB"].as_f64() != Some(0.0) {
                    return Err("仅在明确切换为 0 GB 时可同时清空用量".into());
                }
                let previous = self.settings.clone();
                if let Some(usage_only) = input["usageOnly"].as_bool() {
                    if self.settings.trace_warning_gb == 0.0 {
                        self.settings.trace_warning_gb = self.settings.trace_detail_limit_gb();
                    }
                    self.settings.other.insert("traceUsageOnly".into(), json!(usage_only));
                }
                if let Some(limit) = input["limitGB"].as_f64() {
                    let detail_limit = if limit > 0.0 { limit } else { self.settings.trace_detail_limit_gb() };
                    self.settings.other.insert("traceDetailLimitGB".into(), json!(detail_limit));
                    self.settings.trace_warning_gb = limit;
                }
                if let Some(auto) = input["autoCleanup"].as_bool() {
                    self.settings.trace_auto_cleanup = auto;
                }
                if let Err(error) = self.persist() {
                    self.settings = previous;
                    return Err(error);
                }
                {
                    let clear_busy = self.gateway.as_ref().is_some_and(|g| {
                        g.activity.count() > 0 || g.activity.waiting_tools() > 0
                    });
                    let mut store = self.store.lock().map_err(err)?;
                    store.usage_only = self.settings.trace_usage_only();
                    let limit = (self.settings.trace_warning_gb * 1024.0f64.powi(3)) as u64;
                    if input.get("limitGB").is_some() || input.get("autoCleanup").is_some() {
                        store.set_retention(limit, self.settings.trace_auto_cleanup);
                    } else {
                        store.limit = limit;
                    }
                    if input["clearDetails"] == true {
                        if clear_busy {
                            return Err("仅用量设置已保存，已有请求仍在生成；详细记录未删除，请等待本轮结束后重试清理".into());
                        }
                        store.clear_details()?;
                    }
                    if input["clearUsage"] == true { store.reset_usage()?; }
                }
                Ok(self.state())
            }
            "toggleTracing" => {
                let desired=input.as_bool().unwrap_or(!self.active());
                self.settings.other.insert("traceDesiredEnabled".into(),json!(desired));
                let saved = self.persist();
                if desired {
                    let started = self.start().await;
                    complete_independent([saved, started])?;
                } else {
                    let already_direct = !self.active();
                    let stopped = self.stop().await;
                    let direct = if already_direct { self.repair_idle_codex_alias() } else { Ok(()) };
                    complete_independent([saved, stopped, direct])?;
                }
                Ok(self.state())
            }
            _ => extension::call(self,method,args).await,
        }
    }
}

async fn forward_request(
    State(routes): State<Arc<std::sync::RwLock<Route>>>,
    request: Request,
) -> Response {
    let route = match routes.read() {
        Ok(r) => r.clone(),
        Err(_) => return protocol_error(503, "responses", "路由暂不可用，请重试"),
    };
    service_switching::forward(route, routes, request).await
}
async fn forward_subscription(
    route: Route,
    routes: Arc<std::sync::RwLock<Route>>,
    request: Request,
) -> Response {
    if request.headers().contains_key("upgrade") {
        return forward_once(route, routes, request).await;
    }
    let request = match request_encoding::decode(request).await {
        Ok(request) => request,
        Err((status, message)) => return protocol_error(status, "responses", &message),
    };
    let is_claude = request.uri().path().ends_with("/messages")
        || request.uri().path().starts_with("/claude-desktop/");
    let provider = if is_claude {
        route.claude.as_ref()
    } else {
        route.provider.as_ref()
    };
    let Some(provider) = provider.filter(|p| !p.subscription_account_id.is_empty()) else {
        return forward_once(route, routes, request).await;
    };
    let preferred = provider.subscription_account_id.clone();
    let (parts, body) = request.into_parts();
    let body = match request_encoding::read_body(body).await {
        Ok(body) => body,
        Err((status, message)) => return protocol_error(status, "responses", &message),
    };
    let payload = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
    let session = conversation_identity::session(&parts.headers, &payload, !is_claude)
        .or_else(|| payload["metadata"]["user_id"].as_str().map(str::to_owned))
        .unwrap_or_else(|| {
            payload["previous_response_id"]
                .as_str()
                .map(|id| format!("response:{id}"))
                .unwrap_or_default()
        });
    let session = conversation_identity::client_scope(
        parts
            .extensions
            .get::<ingress::Origin>()
            .map(|o| o.client.as_str()),
        &session,
    );
    let claude_model;
    let model = if is_claude {
        claude_model = desktop::request_model(
            &route.root,
            provider,
            text(&payload, "model"),
            parts.uri.path().starts_with("/claude-desktop/"),
        );
        claude_model.as_str()
    } else {
        payload["model"].as_str().unwrap_or(&provider.codex_model)
    };
    let model = route.model_override.as_deref().unwrap_or(model);
    let service = subscription_routing::group(&preferred);
    if route.subscriptions.pool.refresh_due(service) {
        let subscriptions = route.subscriptions.clone();
        tokio::spawn(async move {
            let _ = subscriptions.refresh_usage(service).await;
        });
    }
    let accounts = route.subscriptions.snapshot().await;
    let mut attempted = std::collections::HashSet::new();
    let mut previous = None;
    let language = client_messages::language(&route.store);
    let incoming = if is_claude {
        "anthropic-messages"
    } else {
        "responses"
    };
    loop {
        let lease = match route
            .subscriptions
            .pool
            .choose(&preferred, &accounts, &session, model, &attempted)
        {
            Ok(lease) => lease,
            Err(_) => {
                return previous.unwrap_or_else(|| {
                    let fixed = route.subscriptions.pool.fixed(service);
                    protocol_error(
                        503,
                        incoming,
                        &client_messages::no_subscription_account(&language, fixed),
                    )
                })
            }
        };
        attempted.insert(lease.id.clone());
        let account = client_messages::account_name(&accounts, &lease.id);
        let mut attempt = route.clone();
        let mut selected = match route.subscriptions.provider(&lease.id).await {
            Ok(p) => p,
            Err(error) => {
                let message =
                    client_messages::subscription_unavailable(&language, &account, &error);
                return protocol_error(401, incoming, &message);
            }
        };
        selected.codex_model = provider.codex_model.clone();
        selected.claude_models = provider.claude_models.clone();
        if is_claude {
            attempt.claude = Some(selected);
        } else {
            attempt.provider = Some(selected);
        }
        if let Err(error) = route.subscriptions.credential(&lease.id).await {
            let latest = route.subscriptions.snapshot().await;
            if latest["accounts"].as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|a| a["id"] == lease.id && a["status"] == "signed-out")
            }) {
                route
                    .subscriptions
                    .pool
                    .reject(&lease.id, 401, &axum::http::HeaderMap::new(), b"");
                let message = client_messages::subscription_signed_out(&language, &account);
                previous = Some(protocol_error(401, incoming, &message));
                continue;
            }
            let message = client_messages::subscription_unavailable(&language, &account, &error);
            return protocol_error(503, incoming, &message);
        }
        let request = Request::from_parts(parts.clone(), Body::from(body.clone()));
        let response = forward_once(attempt, routes.clone(), request).await;
        let status = response.status().as_u16();
        if [400, 401, 403, 404, 429].contains(&status) {
            let (response_parts, response_body) = response.into_parts();
            let error_body = match to_bytes(response_body, 1024 * 1024).await {
                Ok(body) => body,
                Err(_) => return protocol_error(status, "responses", "订阅请求被拒绝"),
            };
            let retry = route.subscriptions.pool.reject(
                &lease.id,
                status,
                &response_parts.headers,
                &error_body,
            ) || routing_errors::unsupported_model(&error_body);
            previous = Some(Response::from_parts(response_parts, Body::from(error_body)));
            if retry {
                continue;
            }
            return previous.unwrap();
        }
        if response.status().is_success() {
            route
                .subscriptions
                .pool
                .switched(&preferred, &lease.id, &accounts);
        }
        let (response_parts, response_body) = response.into_parts();
        let pool = route.subscriptions.pool.clone();
        let sse = response_parts
            .headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.contains("text/event-stream"));
        let stream = async_stream::stream! {
            let lease=lease;let mut pending=Vec::new();let mut upstream=response_body.into_data_stream();use futures_util::StreamExt;
            while let Some(chunk)=upstream.next().await {
                if let Ok(bytes)=&chunk {
                    if pending.len()+bytes.len()<=256*1024 {pending.extend_from_slice(bytes);}else{pending.clear();}
                    if sse {while let Some(end)=pending.windows(2).position(|pair|pair==b"\n\n") {
                        let event:Vec<_>=pending.drain(..end+2).collect();
                        for line in event.split(|byte|*byte==b'\n') {if let Some(data)=line.strip_prefix(b"data: "){pool.observe(&lease.id,data);}}
                    }}else{pool.observe(&lease.id,&pending);}
                }
                yield chunk;
            }
        };
        return Response::from_parts(response_parts, Body::from_stream(stream));
    }
}
fn forward_once(
    route: Route,
    routes: Arc<std::sync::RwLock<Route>>,
    request: Request,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Response> + Send>> {
    Box::pin(forward_once_impl(route, routes, request))
}
async fn forward_once_impl(
    route: Route,
    routes: Arc<std::sync::RwLock<Route>>,
    request: Request,
) -> Response {
    let (mut parts, body) = request.into_parts();
    if parts
        .headers
        .get("upgrade")
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"websocket"))
    {
        return websocket::upgrade(route, routes, &mut parts).await;
    }
    if ![axum::http::Method::POST, axum::http::Method::GET].contains(&parts.method) {
        return Response::builder()
            .status(StatusCode::METHOD_NOT_ALLOWED)
            .body(Body::empty())
            .unwrap();
    }
    let body = match request_encoding::read_body(body).await {
        Ok(b) => b,
        Err((status, message)) => return protocol_error(status, "responses", &message),
    };
    let is_claude =
        parts.uri.path().ends_with("/messages") || parts.uri.path().starts_with("/claude-desktop/");
    let Some(provider) = (if is_claude {
        route.claude.as_ref()
    } else {
        route.provider.as_ref()
    }) else {
        return client_access::reject(
            &route,
            if is_claude { "claude" } else { "codex" },
            if is_claude {
                "anthropic-messages"
            } else {
                "responses"
            },
        );
    };
    let mut hydrated = provider.clone();
    if !provider.subscription_account_id.is_empty() {
        hydrated.bearer_token = match route
            .subscriptions
            .credential(&provider.subscription_account_id)
            .await
        {
            Ok(t) => t,
            Err(e) => {
                return protocol_error(
                    401,
                    if is_claude {
                        "anthropic-messages"
                    } else {
                        "responses"
                    },
                    &e,
                )
            }
        };
        hydrated.base_url = match route
            .subscriptions
            .endpoint_for(&provider.subscription_account_id)
            .await
        {
            Ok(url) => url,
            Err(error) => {
                return protocol_error(
                    401,
                    if is_claude {
                        "anthropic-messages"
                    } else {
                        "responses"
                    },
                    &error,
                )
            }
        };
        hydrated.official = false;
        hydrated.oauth = official_accounts::is_official(&provider.subscription_account_id);
    }
    let provider = &hydrated;
    let original_payload = serde_json::from_slice::<Value>(&body).ok();
    let started = millis();
    let index = route.count.fetch_add(1, Ordering::Relaxed) + 1;
    let origin = parts.extensions.get::<ingress::Origin>();
    let source = origin.map(|o| o.client.as_str()).unwrap_or(if is_claude {
        "claude-cli"
    } else {
        "codex-cli"
    });
    let native_key = conversation_identity::session(
        &parts.headers,
        original_payload.as_ref().unwrap_or(&Value::Null),
        !is_claude,
    );
    let key = native_key
        .as_deref()
        .map(|key| format!("{source}:{key}"))
        .unwrap_or_else(|| format!("{source}:request-{started}-{index}"));
    let detail_lease = storage::DetailLease::new(route.store.clone(), &key);
    let mut payload = original_payload.clone();
    if is_claude {
        if let Some(ref mut v) = payload {
            v["model"] = json!(desktop::request_model(
                &route.root,
                provider,
                text(v, "model"),
                parts.uri.path().starts_with("/claude-desktop/")
            ));
        }
    }
    if let (Some(ref mut payload), Some(model)) = (&mut payload, &route.model_override) {
        payload["model"] = json!(model);
    }
    let native_session = conversation_identity::session(
        &parts.headers,
        payload.as_ref().unwrap_or(&Value::Null),
        !is_claude,
    );
    let session = native_session.as_deref().unwrap_or("");
    let scoped_session = conversation_identity::client_scope(
        parts
            .extensions
            .get::<ingress::Origin>()
            .map(|o| o.client.as_str()),
        session,
    );
    let session = scoped_session.as_str();
    if !is_claude {
        if let Some(ref mut body) = payload {
            match continuation::selected_model(&route.root, provider, session, text(body, "model"))
            {
                Ok(model) if !model.is_empty() => body["model"] = json!(model),
                Ok(_) => {}
                Err(error) => return protocol_error(400, "responses", &error),
            }
        }
    }
    let model = payload
        .as_ref()
        .and_then(|v| v["model"].as_str().map(String::from));
    let frozen_reference = storage::reference_price(&route.store, model.as_deref().unwrap_or(""));
    let frozen_provider_price =
        provider_pricing::snapshot(&route.root, provider, model.as_deref().unwrap_or("")).map(
            |price| storage::provider_price(&route.store, model.as_deref().unwrap_or(""), price),
        );
    let path = parts.uri.path();
    let metadata = parts.method == axum::http::Method::GET;
    let account = path.starts_with("/backend-api/wham");
    if !(path.ends_with("/responses")
        || path.ends_with("/responses/compact")
        || path.ends_with("/messages")
        || (metadata && path.ends_with("/models"))
        || (account && provider.oauth))
    {
        return protocol_error(404, "responses", "Unknown Gateway route");
    }
    let incoming = if is_claude {
        "anthropic-messages"
    } else {
        "responses"
    };
    let resolved_wire = resolve_wire(&route.root, provider, model.as_deref(), incoming);
    let wire = resolved_wire.as_str();
    let subscription = !provider.subscription_account_id.is_empty();
    if wire == "gemini" && (subscription || provider.official || provider.oauth) {
        return protocol_error(
            400,
            incoming,
            "当前 Gemini 原生桥接仅支持普通 API 连接；未更改客户端或转发登录凭据",
        );
    }
    let client_scoped = parts
        .extensions
        .get::<ingress::Origin>()
        .is_some_and(|o| o.client != "api-client");
    if wire == "gemini" && !metadata && native_session.is_none() && !client_scoped {
        return protocol_error(
            400,
            incoming,
            "Gemini 桥接需要客户端提供稳定的会话标识；无法隔离签名续聊，未发送上游请求",
        );
    }
    let native_chat = parts
        .extensions
        .get::<ingress::Origin>()
        .is_some_and(|o| o.protocol == "chat-completions")
        && wire == "chat-completions";
    let convert = incoming != wire && !metadata && !account && !native_chat;
    // Converted routes cannot run Claude's server-side safeguards. Drop the
    // field so the upstream never receives a check it cannot run. Claude Code
    // then uses its own classifier, as its gateway notice describes. No verdict
    // is fabricated, and Auto or Bypass settings are unchanged.
    if convert && is_claude {
        if let Some(body) = payload.as_mut().filter(|b| has_requested_safeguards(b)) {
            if let Some(object) = body.as_object_mut() {
                object.remove("safeguards");
            }
        }
    }
    // A third-party Responses route may answer a compaction trigger as an
    // ordinary turn. Pass compaction through only when the service is
    // official or the model explicitly advertises native compact support.
    let native_compact = provider.official
        || provider.oauth
        || catalog::supports_responses_compact(
            &route.root,
            provider,
            model.as_deref().unwrap_or(""),
        );
    let compact = (convert || (subscription && !provider.oauth) || !native_compact)
        && !is_claude
        && !metadata
        && !account
        && (path.ends_with("/compact")
            || payload.as_ref().is_some_and(|b| {
                b["input"]
                    .as_array()
                    .and_then(|a| a.last())
                    .is_some_and(|v| v["type"] == "compaction_trigger")
            }));
    let client_stream = payload.as_ref().is_some_and(|v| v["stream"] == true);
    let mut recovered_items = 0;
    let mut summarized_history = false;
    if !is_claude && !metadata && !account {
        if let Some(ref body) = payload {
            match continuation::prepare(
                &route.root,
                &route.codex_home,
                provider,
                session,
                body,
                convert,
            )
            .await
            {
                Ok((expanded, recovered)) => {
                    recovered_items = recovered;
                    let before_summary = expanded.clone();
                    let expanded = match portable_summary::prepare(
                        &route,
                        &parts.headers,
                        session,
                        provider,
                        expanded,
                        recovered,
                    )
                    .await
                    {
                        Ok(body) => body,
                        Err(error) => return protocol_error(502, incoming, &error),
                    };
                    summarized_history = expanded != before_summary;
                    let expanded = if wire == "responses" {
                        match continuation::strict_responses(&expanded) {
                            Ok(body) => body,
                            Err(error) => return protocol_error(400, incoming, &error),
                        }
                    } else {
                        expanded
                    };
                    payload = Some(expanded);
                }
                Err(e) => return protocol_error(400, incoming, &e),
            }
        }
    }
    // Summary fragments are stateless auxiliary requests. Their completed text
    // has its own bounded cache; do not retain a second conversation per chunk.
    let continuation_body = if parts.extensions.get::<portable_summary::Parent>().is_some() {
        None
    } else {
        payload.clone()
    };
    let tool_input = if native_chat {
        parts
            .extensions
            .get::<ingress::Origin>()
            .and_then(|o| ingress::chat_input(&o.body).ok())
            .map(|b| b["input"].clone())
            .unwrap_or(Value::Null)
    } else if is_claude {
        continuation_body
            .as_ref()
            .and_then(|b| protocol::messages_responses(b).ok())
            .map(|b| b["input"].clone())
            .unwrap_or(Value::Null)
    } else {
        continuation_body
            .as_ref()
            .map(|b| b["input"].clone())
            .unwrap_or(Value::Null)
    };
    // Retire proven client results before contacting the upstream. Its next reply
    // may fail or never complete, but the tool results have already arrived here.
    let tool_observer = if !metadata && !account && !compact && !path.ends_with("/compact") {
        let mut observer = tool_wait::Observer::new(
            route.activity.clone(),
            index,
            provider,
            source,
            native_key.as_deref().unwrap_or(""),
            &tool_input,
            origin.map(|o| o.protocol.as_str()).unwrap_or(incoming),
        );
        if convert && !is_claude && client_stream {
            observer.converted_responses();
        }
        if wire == "responses" {
            if let Some(body) = &continuation_body {
                observer.native_request(body);
            }
        }
        Some(observer)
    } else {
        None
    };
    if convert && !is_claude && disable_response_builtins(provider, wire) {
        if let Some(body) = payload.as_mut() {
            if let Err(error) = protocol::disable_upstream_builtins(body) {
                return protocol_error(400, incoming, &error);
            }
        }
    }
    if native_chat {
        payload = parts
            .extensions
            .get::<ingress::Origin>()
            .map(|o| o.body.clone());
    }
    if compact {
        if let Some(ref mut body) = payload {
            if let Some(input) = body["input"].as_array_mut() {
                input.retain(|v| {
                    v["type"] != "compaction_trigger" && v["type"] != "additional_tools"
                });
                input.push(json!({"role":"user","content":"Create the context checkpoint now. Summarize completed work, decisions, constraints and next steps; do not call tools."}));
            }
            body["instructions"]=json!(format!("{}\nYou are performing a CONTEXT CHECKPOINT COMPACTION. Output only a concise handoff summary including progress, decisions, user constraints, next steps and critical references.",text(body,"instructions")));
            body["tools"] = json!([]);
            body["stream"] = json!(false);
            if wire != "gemini"
                || gemini_outbound::thinking_levels(text(body, "model")).contains(&"low")
            {
                body["reasoning"] = json!({"effort":"low"});
            }
            for key in [
                "stream_options",
                "tool_choice",
                "parallel_tool_calls",
                "context_management",
            ] {
                body.as_object_mut().unwrap().remove(key);
            }
        }
    }
    let mut context = protocol::ToolContext::default();
    if convert {
        let conversion = (|| -> Result<Value> {
            let original = payload.as_ref().ok_or("无效请求 JSON")?;
            let mut responses = if is_claude {
                protocol::messages_responses(original)?
            } else {
                original.clone()
            };
            let output_limit = if responses["max_output_tokens"].is_null()
                && matches!(wire, "anthropic-messages" | "chat-completions" | "gemini")
            {
                catalog::output_limit(&route.root, provider, model.as_deref().unwrap_or(""))
            } else {
                None
            };
            // Converted requests must not inherit a relay's small default.
            // Preserve a client-supplied limit and leave native Responses alone.
            if matches!(wire, "chat-completions" | "gemini")
                && responses["max_output_tokens"].is_null()
            {
                if let Some(limit) = output_limit {
                    responses["max_output_tokens"] = json!(limit);
                }
            }
            match wire {
                "responses" => Ok(responses),
                "chat-completions" => {
                    let (mut body, tools) = protocol::responses_chat(&responses)?;
                    protocol::prepare_chat_request(&mut body);
                    reasoning::chat(&mut body, &responses, provider);
                    context = tools;
                    Ok(body)
                }
                "anthropic-messages" => {
                    let (mut body, tools) = protocol::responses_messages(&responses, output_limit)?;
                    reasoning::messages(&mut body, &responses);
                    if provider.subscription_account_id.starts_with("kiro-") {
                        // Kiro converts output_config.format into a structured-output prompt rule
                        // and validates output_config.effort against each model's live schema.
                        if responses["text"]["format"]["type"] == "json_schema"
                            && responses["text"]["format"]["schema"].is_object()
                        {
                            if !body["output_config"].is_object() {
                                body["output_config"] = json!({});
                            }
                            body["output_config"]["format"] = json!({
                                "type": "json_schema",
                                "schema": responses["text"]["format"]["schema"]
                            });
                        }
                        let effort = text(&responses["reasoning"], "effort");
                        if !effort.is_empty() {
                            if ["none", "off", "disabled"].contains(&effort) {
                                body["thinking"] = json!({"type": "disabled"});
                            } else {
                                if body["output_config"]["effort"].is_null() {
                                    if !body["output_config"].is_object() {
                                        body["output_config"] = json!({});
                                    }
                                    body["output_config"]["effort"] =
                                        json!(if effort == "minimal" { "low" } else { effort });
                                }
                                if body["thinking"].is_null() {
                                    body["thinking"] = json!({"type": "adaptive"});
                                }
                            }
                        }
                    }
                    context = tools;
                    Ok(body)
                }
                "gemini" => {
                    let records = gemini_continuation::load_history(
                        &route.root,
                        provider,
                        source,
                        incoming,
                        session,
                        text(&responses, "model"),
                        &responses["input"],
                    )?;
                    let (body, tools) =
                        gemini_outbound::request_with_records(&responses, &records)?;
                    context = tools;
                    Ok(body)
                }
                _ => Err("未知协议".into()),
            }
        })();
        match conversion {
            Ok(body) => payload = Some(body),
            Err(error) => return protocol_error(400, incoming, &error),
        }
    }
    if wire == "responses" && !metadata && !account {
        if let Some(ref mut body) = payload {
            if provider.oauth {
                if let Err(error) = official_responses::normalize(body) {
                    return protocol_error(400, incoming, &error);
                }
            }
            if !provider.official && !provider.oauth {
                protocol::restore_unpaired_responses_context(body);
            }
            reasoning::responses(body, provider);
        }
    }
    // Only the official backend runs Codex's tool search as Codex sends it.
    let search_tidy = wire == "responses"
        && !metadata
        && !account
        && !is_claude
        && !provider.official
        && !provider.oauth
        && provider.subscription_account_id.is_empty()
        && payload.as_mut().is_some_and(protocol::search_as_function);
    let mut grok_tools = None;
    if provider.subscription_account_id.starts_with("grok-") && !metadata && !is_claude {
        if let Some(ref mut body) = payload {
            if body["tools"].as_array().is_some_and(|a| !a.is_empty())
                || body["input"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|v| v["type"] == "additional_tools"))
            {
                match protocol::grok_request(body) {
                    Ok(context) => grok_tools = Some(context),
                    Err(error) => return protocol_error(400, incoming, &error),
                }
            }
        }
    }
    if subscription && !metadata && wire == "responses" {
        if let Some(ref mut body) = payload {
            body["store"] = json!(false);
            body["stream"] = json!(true);
        }
    }
    // Claude rejects many-image requests whose screenshots exceed 2000 px, and
    // the client resends that history on every turn. Scale those images here.
    if wire == "anthropic-messages" && !metadata {
        if let Some(ref mut body) = payload {
            image_limits::fit(body);
        }
    }
    let body = if is_claude || convert || subscription || payload != original_payload {
        payload
            .as_ref()
            .map(|v| serde_json::to_vec(v).unwrap())
            .unwrap_or_else(|| body.to_vec())
    } else {
        body.to_vec()
    };
    let query = parts.uri.query().unwrap_or("");
    // Claude's SDK adds beta=true for Messages. That protocol flag is not an
    // OpenAI Chat/Responses parameter and must not leak across conversion.
    // Preserve all other caller parameters and native Messages passthrough.
    let query = if wire == "gemini" {
        // OpenAI/client query flags and credentials must never cross protocols.
        String::new()
    } else if is_claude && wire != "anthropic-messages" {
        query
            .split('&')
            .filter(|part| part.split('=').next() != Some("beta"))
            .collect::<Vec<_>>()
            .join("&")
    } else {
        query.to_string()
    };
    let suffix = if query.is_empty() {
        String::new()
    } else {
        format!("?{query}")
    };
    let normalized = extension::endpoint(provider, wire).unwrap_or_else(|| {
        if wire == "gemini" {
            provider.base_url.trim_end_matches('/').to_owned()
        } else {
            Pilot::provider_api_root(provider)
        }
    });
    let base = normalized.as_str();
    let endpoint = if wire == "gemini" {
        match gemini_endpoint(
            base,
            model.as_deref().unwrap_or(""),
            client_stream && !compact,
            metadata,
        ) {
            Ok(endpoint) => endpoint,
            Err(error) => return protocol_error(400, incoming, &error),
        }
    } else if provider.oauth {
        if account {
            format!(
                "{base}{}{suffix}",
                path.strip_prefix("/backend-api").unwrap_or(path)
            )
        } else if metadata {
            format!("{base}/codex/models{suffix}")
        } else if path.ends_with("/compact") {
            format!("{base}/codex/responses/compact{suffix}")
        } else {
            format!("{base}/codex/responses{suffix}")
        }
    } else if metadata {
        format!("{base}/models{suffix}")
    } else if path.ends_with("/compact") && !compact {
        format!("{base}/responses/compact{suffix}")
    } else {
        match wire {
            "anthropic-messages" => {
                if base.rsplit('/').next().is_some_and(|s| {
                    s.strip_prefix('v')
                        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
                }) {
                    format!("{base}/messages{suffix}")
                } else {
                    format!("{base}/v1/messages{suffix}")
                }
            }
            "chat-completions" => format!("{base}/chat/completions{suffix}"),
            _ => format!("{base}/responses{suffix}"),
        }
    };
    let mut request = route
        .client
        .request(parts.method.clone(), &endpoint)
        .body(body);
    let credential = official_chatgpt::authorization(
        provider,
        parts
            .headers
            .get("authorization")
            .and_then(|v| v.to_str().ok()),
        &route.third_party_tokens,
    );
    if wire == "gemini" {
        request = request.header("content-type", "application/json");
        if !provider.bearer_token.is_empty() {
            if extension::automatic_adapter(&provider.adapter) {
                request = request.bearer_auth(&provider.bearer_token);
            } else {
                request = request.header("x-goog-api-key", &provider.bearer_token);
            }
        }
    } else if let Some(credential) = credential {
        request = request.header("authorization", credential);
    }
    if wire == "anthropic-messages" {
        if provider.official {
            if let Some(key) = parts.headers.get("x-api-key") {
                request = request.header("x-api-key", key);
            }
        } else if !subscription && !provider.bearer_token.is_empty() {
            request = request.header("x-api-key", &provider.bearer_token);
        }
        if !provider
            .subscription_account_id
            .starts_with("claude-subscription-")
        {
            request = request.header(
                "anthropic-version",
                parts
                    .headers
                    .get("anthropic-version")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("2023-06-01"),
            );
        }
    }
    for (name, value) in &parts.headers {
        if wire == "gemini" {
            // Use only this upstream's configured authentication and body headers.
            continue;
        }
        if official_chatgpt::omit_client_version(provider, name.as_str()) {
            continue;
        }
        if subscription
            && [
                "chatgpt-account-id",
                "openai-organization",
                "openai-project",
            ]
            .contains(&name.as_str())
        {
            continue;
        }
        if !(subscription
            && (name.as_str().starts_with("x-grok-")
                || name.as_str() == "x-xai-token-auth"
                || name.as_str() == "user-agent"
                || name.as_str() == "anthropic-version"
                || name.as_str() == "anthropic-beta"
                || name.as_str() == "editor-version"
                || name.as_str() == "editor-plugin-version"
                || name.as_str() == "copilot-integration-id"
                || name.as_str() == "x-github-api-version"))
            && ![
                "host",
                "authorization",
                "x-api-key",
                "x-goog-api-key",
                "connection",
                "content-length",
                "transfer-encoding",
                "accept-encoding",
                "proxy-authorization",
                "cookie",
            ]
            .contains(&name.as_str())
        {
            request = request.header(name, value);
        }
    }
    if subscription {
        match route
            .subscriptions
            .bound_headers(&provider.subscription_account_id, &provider.bearer_token)
            .await
        {
            Ok(headers) => {
                for (name, value) in headers {
                    request = request.header(name, value);
                }
            }
            Err(error) => return protocol_error(401, incoming, &error),
        }
        if provider.subscription_account_id.starts_with("grok-") {
            if let Some(model) = payload.as_ref().and_then(|v| v["model"].as_str()) {
                request = request.header("x-grok-model-override", model);
            }
        }
    }
    let index = route.count.fetch_add(1, Ordering::Relaxed) + 1;
    let mut pending_capture = if metadata || account {
        None
    } else {
        let headers: serde_json::Map<_, _> = parts
            .headers
            .iter()
            .filter(|(k, _)| {
                ![
                    "authorization",
                    "x-api-key",
                    "x-goog-api-key",
                    "cookie",
                    "proxy-authorization",
                    "set-cookie",
                ]
                .contains(&k.as_str())
            })
            .map(|(k, v)| (k.to_string(), json!(v.to_str().unwrap_or(""))))
            .collect();
        let mut record = json!({"id":format!("trace-{started}-{index}"),"startedAt":storage::iso(started),"startedAtMs":started as u64,"completedAt":storage::iso(millis()),"source":source,"clientConversationKey":key,"protocol":if is_claude{"anthropic-messages"}else{"openai-responses"},"captureMode":"reverse-proxy","provider":{"id":provider.id,"name":provider.display_name,"connectionId":provider.id},"request":{"method":"POST","path":parts.uri.path(),"url":parts.uri.to_string(),"headers":headers,"body":original_payload,"model":model,"apiType":if is_claude{"messages"}else{"responses"}},"upstream":{"baseUrl":provider.base_url,"url":endpoint,"connectionId":provider.id},"response":{"statusCode":null,"headers":{}},"timings":{}});
        record["clientFirstPrompt"] = json!(ingress::first_prompt(
            original_payload.as_ref().unwrap_or(&Value::Null)
        ));
        if let Some(origin) = origin {
            record["sourceLabel"] = json!(ingress::label(&origin.client));
            record["clientFirstPrompt"] = json!(ingress::first_prompt(&origin.body));
            record["protocol"] = json!(origin.protocol);
            record["request"]["body"] = origin.body.clone();
            record["request"]["path"] = json!(origin.path);
            record["request"]["url"] = json!(origin.path);
            record["request"]["apiType"] = json!(origin.protocol);
            record["normalizedRequest"] = original_payload.clone().unwrap_or(Value::Null);
        }
        record["upstream"]["requestBody"] = if wire == "gemini" {
            gemini_outbound::sanitize(&payload.clone().unwrap_or(Value::Null))
        } else {
            payload.clone().unwrap_or(Value::Null)
        };
        record["upstream"]["model"] = json!(model);
        record["request"]["clientModel"] = original_payload
            .as_ref()
            .map(|body| body["model"].clone())
            .unwrap_or(Value::Null);
        if compact || path.ends_with("/responses/compact") {
            record["compact"] = json!(true);
        }
        record["contextChanges"] = json!({"clientProtocol":incoming,"upstreamProtocol":wire,"historyRestored":original_payload.as_ref().is_some_and(|p|p.get("previous_response_id").is_some()) && payload.as_ref().is_some_and(|p|p.get("previous_response_id").is_none()),"transformed":payload!=original_payload});
        if recovered_items > 0 {
            record["contextChanges"]["recoveredHistoryItems"] = json!(recovered_items);
            record["contextChanges"]["portableSummary"] = json!(summarized_history);
        }
        record["contextChanges"]["modelRemapped"] = json!(
            payload.as_ref().map(|b| &b["model"]) != original_payload.as_ref().map(|b| &b["model"])
        );
        if route.model_override.is_some() {
            record["contextChanges"]["serviceSwitch"] = json!({"providerId":provider.id,"providerName":provider.display_name,"model":model});
        }
        if parts.headers.contains_key("version")
            && official_chatgpt::omit_client_version(provider, "version")
        {
            record["contextChanges"]["omittedUpstreamHeaders"] = json!(["version"]);
        }
        if record["compact"] == true {
            record["contextChanges"]["compactionMode"] = json!(if compact {
                "gateway-summary"
            } else {
                "upstream"
            });
        }
        trace_compaction::annotate(&mut record);
        if let Some(parent) = parts.extensions.get::<portable_summary::Parent>() {
            record["compact"] = json!(true);
            record["contextChanges"]["compactionMode"] = json!("portable-summary");
            record["contextChanges"]["parentNativeSession"] = json!(parent.0);
        }
        if let Some(origin) = origin {
            if origin.protocol == "gemini" {
                let mut notes = vec![];
                if origin.body["generationConfig"].get("topK").is_some() {
                    notes.push("topK 无跨协议等价项，使用上游采样规则");
                }
                if origin.body["generationConfig"]["thinkingConfig"]
                    .get("includeThoughts")
                    .is_some()
                {
                    notes.push("展示上游提供的思考摘要，不生成或估算隐藏思考内容");
                }
                record["contextChanges"]["conversionNotes"] = json!(notes);
            }
            record["contextChanges"]["clientProtocol"] = json!(origin.protocol);
            record["contextChanges"]["transformed"] = json!(payload != Some(origin.body.clone()));
        }
        record["catalogIdentity"] = json!(catalog::identity(provider));
        if let Some(price) = frozen_provider_price {
            record["providerPrice"] = price;
        }
        record["referencePriceVersion"] = json!(1);
        record["referencePrice"] = frozen_reference;
        Some(storage::Capture {
            _detail_lease: Some(detail_lease),
            store: route.store.clone(),
            record,
            wire: wire.into(),
            key,
            raw: vec![],
            chunk_receipts: vec![],
            overflow: false,
            done: false,
            client_evidence: parts
                .extensions
                .get::<storage::ClientEvidence>()
                .map(|e| e.capture()),
        })
    };
    let response = match if provider.subscription_account_id.starts_with("cursor-") && !metadata {
        route
            .subscriptions
            .cursor_response(
                &provider.subscription_account_id,
                payload.as_ref().unwrap_or(&Value::Null),
            )
            .await
    } else if provider.subscription_account_id.starts_with("cursor-")
        && metadata
        && path.ends_with("/models")
    {
        route
            .subscriptions
            .cursor_model_response(&provider.subscription_account_id)
            .await
    } else if provider.subscription_account_id.starts_with("kiro-") && !metadata {
        route
            .subscriptions
            .kiro_response(
                &provider.subscription_account_id,
                payload.as_ref().unwrap_or(&Value::Null),
                session,
                route.cancel.clone(),
            )
            .await
    } else if provider.subscription_account_id.starts_with("kiro-")
        && metadata
        && path.ends_with("/models")
    {
        route
            .subscriptions
            .kiro_model_response(&provider.subscription_account_id)
            .await
    } else {
        let mut cancel = route.cancel.clone();
        match upstream_wait::send(request, &mut cancel).await {
            Ok(response) => Ok(response),
            Err(upstream_wait::SendError::Transport(error)) => {
                route.diagnostics.transport(
                    &error,
                    &endpoint,
                    provider,
                    wire,
                    started,
                    index,
                    &parts.headers,
                );
                Err(client_messages::connection(
                    &client_messages::language(&route.store),
                    upstream_diagnostics::failure(&error),
                    provider,
                    &endpoint,
                ))
            }
            Err(upstream_wait::SendError::Timeout) => {
                route
                    .diagnostics
                    .first_response_timeout(&endpoint, provider, wire, started, index);
                Err(client_messages::connection(
                    &client_messages::language(&route.store),
                    upstream_diagnostics::Failure::Timeout,
                    provider,
                    &endpoint,
                ))
            }
            Err(upstream_wait::SendError::Cancelled) => {
                let message =
                    client_messages::trace_stopped(&client_messages::language(&route.store));
                if let Some(capture) = pending_capture.take() {
                    capture.fail(503, incoming, &message, "gateway_protocol_error");
                }
                return protocol_error(503, incoming, &message);
            }
        }
    } {
        Ok(r) => r,
        Err(error) => {
            if let Some(capture) = pending_capture.take() {
                capture.fail(502, incoming, &error, "upstream_connection_error");
            }
            if provider.subscription_account_id.starts_with("cursor-")
                || provider.subscription_account_id.starts_with("kiro-")
            {
                return protocol_error(502, incoming, &error);
            }
            return upstream_diagnostics::response(incoming, &error);
        }
    };
    if wire == "gemini" && metadata && response.status().is_success() {
        let mut cancel = route.cancel.clone();
        let mut stream = response.bytes_stream();
        let mut bytes = vec![];
        loop {
            let chunk = tokio::select! {
                _ = cancel.changed() => return protocol_error(503, incoming, "Gateway 已停止，目录读取未完成"),
                chunk = upstream_wait::next(&mut stream) => chunk,
            };
            let Some(chunk) = chunk else {
                break;
            };
            match chunk {
                Ok(chunk) if bytes.len() + chunk.len() <= 8 * 1024 * 1024 => {
                    bytes.extend_from_slice(&chunk)
                }
                _ => return protocol_error(502, incoming, "Gemini 模型目录读取失败或超过 8 MB"),
            }
        }
        let value = serde_json::from_slice::<Value>(&bytes).ok();
        if value
            .as_ref()
            .is_some_and(|v| v["nextPageToken"].as_str().is_some_and(|s| !s.is_empty()))
        {
            return protocol_error(
                502,
                incoming,
                "此模型接口需要分页，请使用 Deck 已合并的完整目录；未将首批数据冒充完整目录",
            );
        }
        let Some(rows) = value.as_ref().and_then(|v| v["models"].as_array()) else {
            return protocol_error(502, incoming, "Gemini 模型目录无效或超过 8 MB");
        };
        let data: Vec<_> = rows.iter().filter(|row| row["supportedGenerationMethods"].as_array().is_none_or(|methods| methods.iter().any(|method| method == "generateContent"))).filter_map(|row| {
            row["name"].as_str().map(|name| json!({"id":name.trim_start_matches("models/"),"object":"model","owned_by":"configured-upstream"}))
        }).collect();
        return Response::builder()
            .status(200)
            .header("content-type", "application/json")
            .body(Body::from(json!({"object":"list","data":data}).to_string()))
            .unwrap();
    }
    if response.status().is_client_error() || response.status().is_server_error() {
        route
            .diagnostics
            .http_status(&response, &endpoint, provider, wire, started, index);
    }
    let mut output = Response::builder().status(response.status());
    if native_chat {
        output = output.header("x-xwx-native-chat", "1");
    }
    if !metadata
        && !account
        && (response.status().is_client_error() || response.status().is_server_error())
    {
        output = output.extension(client_messages::UpstreamFailure {
            provider: provider.clone(),
            endpoint: endpoint.clone(),
            incoming: incoming.to_string(),
        });
    }
    for (name, value) in response.headers() {
        if ![
            "connection",
            "transfer-encoding",
            "content-length",
            "set-cookie",
        ]
        .contains(&name.as_str())
        {
            output = output.header(name, value);
        }
    }
    if metadata || account {
        return output
            .body(upstream_wait::body(response, route.cancel.clone()))
            .unwrap();
    }
    let Some(mut capture) = pending_capture.take() else {
        unreachable!("generation capture");
    };
    capture.record["response"]["statusCode"] = json!(response.status().as_u16());
    if let Some(adapter) = response.extensions().get::<cursor_accounts::CursorWire>() {
        capture.record["upstream"]["baseUrl"] = json!(adapter.base);
        capture.record["upstream"]["url"] = json!(adapter.url);
        capture.record["upstream"]["transport"] = json!("cursor-connect-protobuf");
        capture.record["upstream"]["transportRequest"] = adapter.request.clone();
    }
    if let Some(adapter) = response.extensions().get::<kiro_protocol::KiroWire>() {
        capture.record["upstream"]["baseUrl"] = json!(adapter.base);
        capture.record["upstream"]["url"] = json!(adapter.url);
        capture.record["upstream"]["transport"] = json!(adapter.transport);
        capture.record["upstream"]["transportRequest"] = adapter.request.clone();
    }
    if response.status().is_success() && !compact {
        if let (Some(evidence), Some(observer)) = (
            parts.extensions.get::<storage::ClientEvidence>(),
            tool_observer,
        ) {
            evidence.tools(observer);
        }
    }
    capture.record["upstream"]["statusCode"] = json!(response.status().as_u16());
    if wire == "gemini" && !response.status().is_success() {
        let status = response.status().as_u16();
        let mut cancel = route.cancel.clone();
        let mut stream = response.bytes_stream();
        let mut bytes = Vec::new();
        let mut read_error = None;
        loop {
            let chunk = tokio::select! {
                biased;
                _ = cancel.changed() => {
                    read_error = Some("Gateway 已停止，错误详情读取已中断");
                    break;
                }
                chunk = upstream_wait::next(&mut stream) => chunk,
            };
            match chunk {
                Some(Ok(chunk)) if bytes.len() + chunk.len() <= 64 * 1024 => {
                    bytes.extend_from_slice(&chunk);
                }
                Some(Ok(_)) => {
                    read_error = Some("错误详情超过 64 KB");
                    break;
                }
                Some(Err(_)) => {
                    read_error = Some("上游错误详情读取中断");
                    break;
                }
                None => break,
            }
        }
        let message = upstream_diagnostics::gemini_rejection(
            status,
            &bytes,
            read_error,
            &provider.bearer_token,
        );
        let detail = json!({"error":{"code":status,"message":message}});
        capture.record["error"] = json!(message);
        capture.record["response"]["body"] = detail.clone();
        capture.finish(Some(detail));
        return protocol_error(status, incoming, &message);
    }
    if (convert || compact || grok_tools.is_some() || (subscription && !client_stream))
        && response.status().is_success()
    {
        if convert && !is_claude && client_stream && !compact && grok_tools.is_none() {
            return live::responses(
                response,
                capture,
                live::ResponseContext {
                    tools: context,
                    provider: provider.clone(),
                    root: route.root.clone(),
                    session: session.into(),
                },
                continuation_body.clone().unwrap_or(Value::Null),
                route.cancel.clone(),
            );
        }
        if is_claude && client_stream {
            return live::claude(
                response,
                capture,
                live::ResponseContext {
                    tools: context,
                    provider: provider.clone(),
                    root: route.root.clone(),
                    session: session.into(),
                },
                continuation_body
                    .as_ref()
                    .and_then(|body| protocol::messages_responses(body).ok())
                    .unwrap_or(Value::Null),
                model.unwrap_or_default(),
                route.cancel.clone(),
            );
        }
        let upstream_sse = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("text/event-stream"));
        let mut stream = response.bytes_stream();
        let mut bytes = vec![];
        let mut cancel = route.cancel.clone();
        loop {
            let next = tokio::select! {
                biased;
                _ = cancel.changed() => {
                    let message = client_messages::trace_stopped(&client_messages::language(&route.store));
                    capture.fail(503, incoming, &message, "gateway_protocol_error");
                    return protocol_error(503, incoming, &message);
                },
                next = upstream_wait::next(&mut stream) => next,
            };
            let Some(chunk) = next else {
                break;
            };
            match chunk {
                Ok(chunk) => {
                    if bytes.len() + chunk.len() > 32 * 1024 * 1024 {
                        return protocol_error(502, incoming, "上游转换响应超过 32 MB 上限");
                    }
                    if wire != "gemini" {
                        capture.chunk(&chunk);
                    }
                    bytes.extend_from_slice(&chunk);
                }
                Err(error) => {
                    let message = error.to_string();
                    capture.fail(502, incoming, &message, "gateway_protocol_error");
                    return protocol_error(502, incoming, &message);
                }
            }
        }
        let parsed = if upstream_sse {
            std::str::from_utf8(&bytes)
                .map_err(err)
                .and_then(|raw| protocol::collapse_sse(raw, wire, model.as_deref().unwrap_or("")))
        } else {
            serde_json::from_slice::<Value>(&bytes).map_err(err)
        };
        let mut value = match parsed {
            Ok(v) => v,
            Err(error) => {
                capture.fail(502, incoming, &error, "gateway_protocol_error");
                return protocol_error(502, incoming, &error);
            }
        };
        if let Err(error) = protocol::validate_response(&value, wire) {
            capture.fail(502, incoming, &error, "gateway_protocol_error");
            return protocol_error(502, incoming, &error);
        }
        if subscription && wire == "responses" && value["status"] != "completed" {
            let account = if provider.display_name.is_empty() {
                &provider.subscription_account_id
            } else {
                &provider.display_name
            };
            let message = client_messages::subscription_incomplete(
                &client_messages::language(&route.store),
                account,
                text(&value, "status"),
                &client_messages::provider_reason(value.to_string().as_bytes()),
            );
            return protocol_error(502, incoming, &message);
        }
        let upstream_value = value.clone();
        if let Some(ref context) = grok_tools {
            protocol::grok_response(&mut value, context);
        }
        if search_tidy {
            protocol::restore_search_calls(&mut value);
        }
        let mut response = match wire {
            "chat-completions" => protocol::chat_response(&value, &context),
            "anthropic-messages" => protocol::messages_response(&value, &context),
            "gemini" => match gemini_outbound::response(&value, &context) {
                Ok(value) => value,
                Err(error) => return protocol_error(502, incoming, &error),
            },
            _ => value,
        };
        if wire == "gemini" && response["status"] == "completed" && continuation_body.is_some() {
            let records = match gemini_outbound::signature_records(&upstream_value, &response) {
                Ok(records) => records,
                Err(error) => return protocol_error(502, incoming, &error),
            };
            let input = continuation_body.clone().unwrap_or(Value::Null);
            let input = if is_claude {
                protocol::messages_responses(&input).unwrap_or(Value::Null)
            } else {
                input
            };
            if let Err(error) = gemini_continuation::save_history(
                &route.root,
                provider,
                (source, incoming, session),
                model.as_deref().unwrap_or(""),
                &input,
                &response,
                &records,
            ) {
                return protocol_error(502, incoming, &error);
            }
        }
        if !is_claude {
            if !client_stream {
                for item in response["output"].as_array_mut().into_iter().flatten() {
                    protocol::finish_converted_item(item, wire);
                }
            }
            if let Some(ref body) = continuation_body {
                if let Err(e) = continuation::save(
                    &route.root,
                    provider,
                    session,
                    body,
                    &response,
                    original_payload
                        .as_ref()
                        .map(|b| text(b, "model"))
                        .unwrap_or(""),
                ) {
                    eprintln!("{e}");
                }
            }
        }
        let value = if compact {
            use base64::Engine;
            let summary = response["output"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|i| i["type"] == "message")
                .flat_map(|i| i["content"].as_array().into_iter().flatten())
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if summary.trim().is_empty() {
                return protocol_error(502, incoming, "上游未返回压缩摘要");
            }
            let mut result = json!({"id":format!("cmp_{}",millis()),"object":"response.compaction","created_at":millis() as u64/1000,"output":[{"id":format!("ci_{}",millis()),"type":"compaction","encrypted_content":format!("xwxc1:{}",base64::engine::general_purpose::STANDARD.encode(summary))}],"usage":response["usage"]});
            if client_stream && !path.ends_with("/compact") {
                result["object"] = json!("response");
                result["status"] = json!("completed");
                result["model"] = response["model"].clone();
                result["error"] = Value::Null;
            }
            result
        } else if is_claude {
            protocol::responses_message(&response)
        } else {
            response
        };
        if !is_claude && compact {
            if let Some(ref body) = continuation_body {
                if let Err(e) = continuation::save(
                    &route.root,
                    provider,
                    session,
                    body,
                    &value,
                    original_payload
                        .as_ref()
                        .map(|b| text(b, "model"))
                        .unwrap_or(""),
                ) {
                    capture.record["contextChanges"]["cacheWarning"] = json!(e);
                }
            }
        }
        capture.record["response"]["body"] = value.clone();
        capture.record["clientRawBody"] = json!(if client_stream {
            if is_claude {
                protocol::message_sse(&value)
            } else {
                protocol::response_sse(&value)
            }
        } else {
            value.to_string()
        });
        capture.finish(Some(if wire == "gemini" {
            gemini_outbound::sanitize(&upstream_value)
        } else {
            upstream_value
        }));
        return if client_stream && !path.ends_with("/compact") {
            Response::builder()
                .status(200)
                .header("content-type", "text/event-stream")
                .header("cache-control", "no-cache")
                .body(Body::from(if is_claude {
                    protocol::message_sse(&value)
                } else {
                    protocol::response_sse(&value)
                }))
                .unwrap()
        } else {
            Response::builder()
                .status(200)
                .header("content-type", "application/json")
                .body(Body::from(value.to_string()))
                .unwrap()
        };
    }
    let continuation_root = route.root.clone();
    let continuation_provider = provider.clone();
    let continuation_session = session.to_string();
    let save_body = continuation_body.clone();
    let native_sse = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("text/event-stream"));
    let upstream = response.bytes_stream();
    let stream = futures_util::stream::unfold(
        (upstream, Some(capture), route.cancel.clone(), false, false),
        move |(mut upstream, mut capture, mut cancel, mut saved, mut terminal_seen)| {
            let root = continuation_root.clone();
            let provider = continuation_provider.clone();
            let session = continuation_session.clone();
            let body = save_body.clone();
            async move {
                let next = tokio::select! {biased;_=cancel.changed()=>None,chunk=upstream_wait::next(&mut upstream)=>chunk};
                match next {
                    Some(chunk) => {
                        if let (Err(error), Some(guard)) = (&chunk, &mut capture) {
                            guard.record["error"] = json!(error.to_string());
                        }
                        let mut completed = None;
                        if let Ok(ref bytes) = chunk {
                            if let Some(ref mut guard) = capture {
                                let previous = guard.raw.len();
                                guard.chunk(bytes);
                                let response_sse = native_sse || protocol::is_sse_body(&guard.raw);
                                if response_sse && !terminal_seen {
                                    let tail = &guard.raw[previous.saturating_sub(64)..];
                                    terminal_seen = tail
                                        .windows(b"response.completed".len())
                                        .any(|w| w == b"response.completed");
                                }
                                let json_end = !response_sse
                                    && bytes.iter().rev().find(|b| !b.is_ascii_whitespace())
                                        == Some(&b'}');
                                if !is_claude
                                    && !native_chat
                                    && !saved
                                    && !guard.overflow
                                    && (terminal_seen || json_end)
                                {
                                    let value = serde_json::from_slice::<Value>(&guard.raw)
                                        .ok()
                                        .or_else(|| {
                                            std::str::from_utf8(&guard.raw).ok().and_then(|s| {
                                                protocol::collapse_sse(
                                                    s,
                                                    "responses",
                                                    text(&guard.record["request"], "model"),
                                                )
                                                .ok()
                                            })
                                        })
                                        .map(|mut value| {
                                            if search_tidy {
                                                protocol::restore_search_calls(&mut value);
                                            }
                                            value
                                        });
                                    if let Some(value) = value.filter(|v| {
                                        v["status"] == "completed"
                                            || v["object"] == "response.compaction"
                                    }) {
                                        if let Some(ref body) = body {
                                            if let Err(e) = continuation::save_stream(
                                                &root,
                                                &provider,
                                                &session,
                                                body,
                                                &value,
                                                text(&guard.record["request"], "clientModel"),
                                                &guard.raw,
                                            ) {
                                                guard.record["contextChanges"]["cacheWarning"] =
                                                    json!(e);
                                            }
                                        }
                                        saved = true;
                                        completed = Some(value);
                                    }
                                }
                            }
                        }
                        if let Some(value) = completed {
                            if let Some(guard) = capture.take() {
                                guard.finish(Some(value));
                            }
                        }
                        Some((chunk, (upstream, capture, cancel, saved, terminal_seen)))
                    }
                    None => {
                        if let Some(guard) = capture.take() {
                            guard.finish(None);
                        }
                        None
                    }
                }
            }
        },
    );
    if search_tidy {
        use futures_util::StreamExt;
        let mut tidy = protocol::SearchTidy::new(native_sse);
        let mut stream = Box::pin(stream);
        return output
            .body(Body::from_stream(async_stream::stream! {
                while let Some(chunk) = stream.next().await {
                    match chunk {
                        Ok(bytes) => {
                            let out = tidy.write(&bytes);
                            if !out.is_empty() {
                                yield Ok(axum::body::Bytes::from(out));
                            }
                        }
                        Err(error) => {
                            yield Err(error);
                            return;
                        }
                    }
                }
                let rest = tidy.finish();
                if !rest.is_empty() {
                    yield Ok::<_, std::io::Error>(axum::body::Bytes::from(rest));
                }
            }))
            .unwrap();
    }
    output.body(Body::from_stream(stream)).unwrap()
}

fn gemini_endpoint(base: &str, model: &str, stream: bool, metadata: bool) -> Result<String> {
    let mut root = base.trim_end_matches('/');
    if let Some((prefix, last)) = root.rsplit_once("/models/") {
        if last.ends_with(":generateContent") || last.ends_with(":streamGenerateContent") {
            root = prefix;
        }
    }
    root = root.strip_suffix("/models").unwrap_or(root);
    let parsed = reqwest::Url::parse(root).map_err(|_| "Gemini 地址无效")?;
    if !["http", "https"].contains(&parsed.scheme())
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err("Gemini 地址不能包含登录信息、查询参数或片段".into());
    }
    if metadata {
        return Ok(format!("{root}/models"));
    }
    let model = model.strip_prefix("models/").unwrap_or(model);
    if model.is_empty() || matches!(model, "." | "..") || model.chars().any(char::is_control) {
        return Err("Gemini 模型标识无效".into());
    }
    let encoded = model
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect::<String>();
    Ok(format!(
        "{root}/models/{encoded}:{}{}",
        if stream {
            "streamGenerateContent"
        } else {
            "generateContent"
        },
        if stream { "?alt=sse" } else { "" }
    ))
}

#[cfg(test)]
mod gemini_endpoint_tests {
    use super::*;
    #[test]
    fn gemini_urls_preserve_proxy_prefix_and_encode_model_only_once() {
        assert_eq!(gemini_endpoint("https://api.example.test/proxy/gemini/v1beta", "models/gemini-test", true, false).unwrap(), "https://api.example.test/proxy/gemini/v1beta/models/gemini-test:streamGenerateContent?alt=sse");
        for base in [
            "https://api.example.test/proxy/v1beta/models",
            "https://api.example.test/proxy/v1beta/models/old:generateContent",
        ] {
            assert_eq!(
                gemini_endpoint(base, "new", false, false).unwrap(),
                "https://api.example.test/proxy/v1beta/models/new:generateContent"
            );
        }
        assert!(
            gemini_endpoint("https://api.example.test/v1beta", "a/b?#", false, false)
                .unwrap()
                .contains("a%2Fb%3F%23:generateContent")
        );
        assert_eq!(
            gemini_endpoint("https://api.example.test/v1beta", "", false, true).unwrap(),
            "https://api.example.test/v1beta/models"
        );
        for base in [
            "https://user:secret@api.example.test",
            "https://api.example.test?key=secret",
            "https://api.example.test#fragment",
            "file:///test",
        ] {
            assert!(gemini_endpoint(base, "test", false, false).is_err());
        }
        assert!(gemini_endpoint("https://api.example.test", "..", false, false).is_err());
    }
}

pub(super) fn publishes_codex_catalog(p: &Provider) -> bool {
    p.subscription_account_id.is_empty()
        || !matches!(
            subscription_routing::group(&p.subscription_account_id),
            "chatgpt" | "chatgpt-official"
        )
}

fn disable_response_builtins(p: &Provider, wire: &str) -> bool {
    extension::disable_response_builtins(p, wire) || p.subscription_account_id.starts_with("kiro-")
}

fn resolve_wire(root: &Path, provider: &Provider, model: Option<&str>, incoming: &str) -> String {
    if (provider.adapter == "auto" || extension::automatic_adapter(&provider.adapter))
        && provider.subscription_account_id.is_empty()
    {
        return catalog::wire(root, provider, model, incoming);
    }
    if provider.adapter == "auto" {
        let known: Value = crate::embedded_assets::official_models()
            .ok()
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or(json!([]));
        let cache = root.join(format!(
            "provider-{}-models.json",
            &storage::digest(provider.id.as_bytes())[..24]
        ));
        let entries = read(&cache)
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok());
        let catalog = entries
            .as_ref()
            .filter(|v| v["baseUrl"] == provider.base_url && v["adapter"] == provider.adapter)
            .and_then(|v| v["entries"].as_array())
            .and_then(|a| {
                a.iter()
                    .find(|e| e["id"].as_str() == model && e["protocolsDeclared"] == true)
            });
        if provider.subscription_account_id.starts_with("copilot-") && catalog.is_none() {
            return "chat-completions".into();
        }
        let official = known
            .as_array()
            .and_then(|a| a.iter().find(|e| e["modelId"].as_str() == model));
        let protocols = catalog.or(official).map(|v| &v["protocols"]);
        protocols
            .and_then(|protocols| catalog::preferred_wire(protocols, incoming))
            .unwrap_or(incoming)
            .into()
    } else {
        provider.adapter.clone()
    }
}

// Only an absent/null or explicitly empty list means no review was requested.
// Unknown safeguard shapes must not be silently discarded by conversion.
fn has_requested_safeguards(body: &Value) -> bool {
    !body["safeguards"].is_null() && !body["safeguards"].as_array().is_some_and(Vec::is_empty)
}

fn protocol_error(status: u16, incoming: &str, message: &str) -> Response {
    let error = if incoming == "anthropic-messages" {
        json!({"type":"error","error":{"type":"api_error","message":message}})
    } else {
        json!({"error":{"type":"gateway_protocol_error","message":message}})
    };
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Body::from(error.to_string()))
        .unwrap()
}

#[cfg(test)]
mod gateway_listener_tests {
    use super::*;

    #[test]
    fn safeguard_detection_preserves_empty_requests_and_rejects_unknown_shapes() {
        for body in [
            json!({}),
            json!({"safeguards":null}),
            json!({"safeguards":[]}),
        ] {
            assert!(!has_requested_safeguards(&body));
        }
        for safeguards in [
            json!([{"type":"dangerous_tool_use"}]),
            json!({"future":true}),
            json!(false),
        ] {
            assert!(has_requested_safeguards(&json!({"safeguards":safeguards})));
        }
    }

    #[test]
    fn normal_endpoint_is_fixed_and_acceptance_is_isolated() {
        assert_eq!(
            gateway_listen_port(false),
            crate::edition::config::GATEWAY_PORT
        );
        assert_eq!(gateway_listen_port(true), 0);
    }

    #[tokio::test]
    async fn occupied_endpoint_uses_another_port_without_replacing_its_owner() {
        // Exercise the production binder on an isolated port, never 45233.
        let owner = bind_gateway_listener(0).await.unwrap();
        let port = owner.local_addr().unwrap().port();
        let alternate = bind_gateway_listener(port).await.unwrap();
        assert_ne!(alternate.local_addr().unwrap().port(), port);
        let connection = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let (accepted, _) = owner.accept().await.unwrap();
        drop(connection);
        drop(accepted);
        drop(owner);
        let reopened = bind_gateway_listener(port).await.unwrap();
        assert_eq!(reopened.local_addr().unwrap().port(), port);
    }
}

#[cfg(test)]
mod config_merge_tests {
    use super::*;
    #[test]
    fn restores_only_changed_owned_fields_and_keeps_comments() {
        let before="# initial\nmodel = \"direct\" # old note\nmodel_provider = \"openai\"\n[model_providers.xwx_deck]\nname = \"Original\"\nbase_url = \"https://original.invalid/v1\"\ncustom_header = \"keep\"\n";
        let managed = before
            .replace("\"direct\"", "\"gateway\"")
            .replace(
                "model_provider = \"openai\"",
                "model_provider = \"xwx_deck\"",
            )
            .replace("https://original.invalid/v1", "http://127.0.0.1:59233/v1");
        let current = managed
            .replace("# old note", "# user's newest comment")
            .replace(
                "custom_header = \"keep\"",
                "custom_header = \"external-update\"\nrequest_timeout_ms = 1234",
            );
        let restored = restore_codex_fields(&current, before, &managed, false).unwrap();
        assert!(restored.contains("# user's newest comment"));
        assert!(restored.contains("external-update"));
        assert!(restored.contains("request_timeout_ms = 1234"));
        assert!(restored.contains("https://original.invalid/v1"));
        assert!(!restored.contains("127.0.0.1"));
        assert_eq!(
            restore_codex_fields(&managed, before, &managed, false).unwrap(),
            before
        );
    }
    #[test]
    fn explicit_restore_overwrites_conflicting_owned_fields_and_is_repeatable() {
        let before = "model_provider = 'openai'\n";
        let managed = "model_provider = 'xwx_deck'\n[model_providers.xwx_deck]\nbase_url = 'http://127.0.0.1:59233/v1'\n";
        let external = managed.replace("59233", "59999") + "custom = 'keep'\n";
        let restored = restore_codex_fields(&external, before, managed, false).unwrap();
        assert_eq!(
            doc(&restored).unwrap()["model_provider"].as_str(),
            Some("openai")
        );
        assert!(!restored.contains("59999"));
        assert!(restored.contains("custom = 'keep'"));
        assert_eq!(
            restore_codex_fields(&restored, before, managed, false).unwrap(),
            restored
        );
    }
}

#[cfg(test)]
mod storage_readout_tests {
    use super::format_bytes;

    #[tokio::test]
    async fn codex_feedback_reads_saved_trace_without_exposing_content() {
        use super::*;
        let root = tempfile::tempdir().unwrap();
        let pilot = Pilot::open_with_isolation(root.path().to_path_buf(), true).unwrap();
        let mut bundle = {
            let state = pilot.lock().await;
            let now = millis();
            let row = json!({
                "id":"trace-test","source":"codex-cli","startedAt":storage::iso(now),
                "startedAtMs":now as u64,"completedAt":storage::iso(now),
                "request":{"clientModel":"opus-5.5","model":"fixture","body":{"input":"private-prompt"}},
                "upstream":{"model":"fixture","statusCode":429,"body":{"error":{"code":"usage_limit_reached"}}},
                "response":{"statusCode":429},"usage":{"totalTokens":0}
            });
            {
                let mut store = state.store.lock().unwrap();
                store.usage_only = false;
                store.limit = u64::MAX;
                store.append(row, "private-thread").unwrap();
            }
            state.diagnostic_bundle(json!({"includeCodexDiagnostics":true}))
        };
        crate::edition::enrich_diagnostic_bundle(&pilot, None, &mut bundle, false).await;
        let evidence = &bundle["codexDiagnostics"]["requests"];
        assert_eq!(evidence["rows"][0]["errorCode"], "usage_limit_reached");
        assert_eq!(evidence["rows"][0]["clientModel"], "opus-5.5");
        assert!(!evidence.to_string().contains("private"));
        let state = pilot.lock().await;
        state.store.lock().unwrap().usage_only = true;
        assert!(state.codex_feedback_files().is_none());
    }

    #[test]
    fn storage_uses_readable_units_across_refreshes_and_thresholds() {
        let cases: Vec<(u64, String)> =
            serde_json::from_str(include_str!("../../src/shared/format-bytes-cases.json")).unwrap();
        for (bytes, expected) in cases {
            assert_eq!(format_bytes(bytes), expected);
        }
    }
}

#[cfg(test)]
mod disabled_client_snapshot_tests {
    use super::*;

    #[tokio::test]
    async fn disabled_codex_client_during_active_trace_reads_back_saved_provider_model_and_enables_live(
    ) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "xwx-disabled-codex-snapshot-{}-{stamp}",
            std::process::id()
        ));
        let pilot = Pilot::open_with_isolation(root.clone(), true).unwrap();
        {
            let mut guard = pilot.lock().await;
            let codex_config = root.join("codex").join("config.toml");
            fs::write(
                &codex_config,
                "model = \"gpt-5.4\"\nmodel_provider = \"openai\"\n",
            )
            .unwrap();
            let saved = guard
                .call(
                    "saveProvider",
                    &[json!({
                        "displayName": "Relay Responses",
                        "baseUrl": "https://relay.example.test/v1",
                        "bearerToken": "sk-test-relay",
                        "adapter": "responses"
                    })],
                )
                .await
                .unwrap();
            let provider_id = saved["connections"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["displayName"] == "Relay Responses")
                .unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned();
            // Start with ChatGPT enabled, then turn it OFF on the Trace page before starting Trace.
            if !guard.client_enabled("codex") {
                guard
                    .call("toggleClient", &[json!("codex-cli")])
                    .await
                    .unwrap();
            }
            let state = guard
                .call("toggleClient", &[json!("codex-cli")])
                .await
                .unwrap();
            assert_eq!(
                state["clients"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|c| c["id"] == "codex-cli")
                    .unwrap()["enabled"],
                json!(false)
            );
            let started = guard.call("toggleTracing", &[json!(true)]).await.unwrap();
            assert_eq!(started["tracingEnabled"], json!(true));
            assert_eq!(started["readiness"]["codexConfigReady"], json!(false));

            // Select Relay and pick a model while Trace is active but ChatGPT is disabled.
            let switched = guard
                .call(
                    "switchClientProvider",
                    &[json!({ "client": "codex", "providerId": provider_id })],
                )
                .await
                .unwrap();
            assert_eq!(switched["traceRequired"], json!(true));
            assert_eq!(
                switched["traceRequirementReason"],
                json!("preserve-official-login")
            );

            let updated = guard
                .call(
                    "updateCodexConfig",
                    &[json!({
                        "expectedProviderId": provider_id,
                        "mode": "compatible",
                        "officialModel": "gpt-5.4",
                        "compatibleModel": "gpt-5.6-sol",
                        "compatibleBaseUrl": "https://relay.example.test/v1",
                        "compatibleBearerToken": "sk-test-relay"
                    })],
                )
                .await
                .unwrap();
            assert_eq!(updated["compatible"]["model"], json!("gpt-5.6-sol"));
            assert_eq!(updated["traceRequired"], json!(true));
            assert_eq!(
                updated["traceRequirementReason"],
                json!("preserve-official-login")
            );
            let on_disk_disabled = fs::read_to_string(&codex_config).unwrap();
            assert!(!on_disk_disabled.contains("127.0.0.1"));

            // Enabling ChatGPT live mounts Codex onto the running Gateway with the saved model.
            let enabled = guard
                .call("toggleClient", &[json!("codex-cli")])
                .await
                .unwrap();
            assert_eq!(enabled["readiness"]["codexConfigReady"], json!(true));
            let on_disk_enabled = fs::read_to_string(&codex_config).unwrap();
            assert!(on_disk_enabled.contains("127.0.0.1"));
            assert!(on_disk_enabled.contains("gpt-5.6-sol"));

            let stopped = guard.call("toggleTracing", &[json!(false)]).await.unwrap();
            assert_eq!(stopped["tracingEnabled"], json!(false));
        }
        drop(pilot);
        let _ = fs::remove_dir_all(&root);
    }
}
