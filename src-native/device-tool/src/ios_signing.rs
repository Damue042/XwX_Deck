//! Automatic iOS device UDID registration and XwX Phone IPA re-signing.
//!
//! Credentials (App Store Connect `.p8` API key, `.p12`, or team signer bearer token)
//! are loaded solely from the user's local `~/.xwxdeck/ios-signing.json` or environment
//! variables and are never embedded in the repository or distributed binaries.

use axum::{
    body::Bytes,
    extract::{ConnectInfo, State},
    http::{header, HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Router,
};
use base64::{
    engine::general_purpose::{STANDARD as B64_STD, URL_SAFE_NO_PAD as B64_URL},
    Engine,
};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use p256::{
    ecdsa::{signature::Signer, Signature, SigningKey},
    pkcs8::DecodePrivateKey,
};
use quick_xml::{events::Event, Reader};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::sync::Mutex;

pub(crate) const DEFAULT_BUNDLE_ID: &str = "app.xwxdeck.device.xctrunner";
const DEFAULT_ASC_BASE_URL: &str = "https://api.appstoreconnect.apple.com";
const DEFAULT_PROFILE_NAME: &str = "XwX Phone Auto Dev";
const BUNDLED_SIGNER_JSON: &str = include_str!("ios-signer.json");

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BundledSignerDefaults {
    #[serde(default)]
    bundle_id: Option<String>,
    #[serde(default)]
    signer_url: Option<String>,
}

static SIGN_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppleApiConfig {
    #[serde(default)]
    pub key_id: String,
    #[serde(default)]
    pub issuer_id: String,
    #[serde(default)]
    pub private_key_path: String,
    #[serde(default)]
    pub api_base_url: Option<String>,
    #[serde(default)]
    pub profile_name: Option<String>,
    #[serde(default)]
    pub certificate_id: Option<String>,
    #[serde(default)]
    pub signing_identity: Option<String>,
    #[serde(default)]
    pub p12_path: Option<String>,
    #[serde(default)]
    pub p12_password: Option<String>,
    #[serde(default)]
    pub zsign_path: Option<String>,
}

impl AppleApiConfig {
    pub fn is_complete(&self) -> bool {
        !self.key_id.trim().is_empty()
            && !self.issuer_id.trim().is_empty()
            && !self.private_key_path.trim().is_empty()
    }

    fn base_url(&self) -> &str {
        self.api_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_ASC_BASE_URL)
            .trim_end_matches('/')
    }

    fn profile_name(&self) -> &str {
        self.profile_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_PROFILE_NAME)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IosSigningConfig {
    #[serde(default)]
    pub bundle_id: Option<String>,
    #[serde(default)]
    pub base_ipa_path: Option<String>,
    #[serde(default)]
    pub signer_url: Option<String>,
    #[serde(default)]
    pub signer_token: Option<String>,
    #[serde(default)]
    pub apple_api: Option<AppleApiConfig>,
}

impl IosSigningConfig {
    pub fn bundle_id(&self) -> &str {
        self.bundle_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_BUNDLE_ID)
    }

    pub fn mode(&self) -> &'static str {
        if self
            .apple_api
            .as_ref()
            .is_some_and(AppleApiConfig::is_complete)
        {
            "local_api"
        } else if self
            .signer_url
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
        {
            "remote_signer"
        } else {
            "unconfigured"
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProvisionSummary {
    pub uuid: String,
    pub name: String,
    pub team_id: String,
    pub app_id_prefix: String,
    pub app_id_pattern: String,
    pub get_task_allow: bool,
    pub provisions_all_devices: bool,
    pub provisioned_devices: Vec<String>,
    pub expiration_date: Option<String>,
}

impl ProvisionSummary {
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        let Some(raw) = self.expiration_date.as_deref() else {
            return false;
        };
        let Ok(exp) = DateTime::parse_from_rfc3339(raw) else {
            return false;
        };
        exp.with_timezone(&Utc) <= now + ChronoDuration::minutes(5)
    }

    pub fn covers_device(&self, udid: &str, now: DateTime<Utc>) -> bool {
        if self.is_expired(now) {
            return false;
        }
        if self.provisions_all_devices {
            return true;
        }
        self.provisioned_devices
            .iter()
            .any(|item| item.eq_ignore_ascii_case(udid))
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PreparedHelper {
    pub path: PathBuf,
    pub udid: String,
    pub auto_signed: bool,
    pub mode: String,
    pub provision: Option<ProvisionSummary>,
}

pub(crate) fn config_path() -> Result<PathBuf, String> {
    if let Some(custom) = std::env::var_os("XWX_IOS_SIGNING_CONFIG") {
        let p = PathBuf::from(custom);
        if !p.as_os_str().is_empty() {
            return Ok(p);
        }
    }
    #[cfg(windows)]
    {
        if let Some(home) = std::env::var_os("USERPROFILE") {
            return Ok(PathBuf::from(home)
                .join(".xwxdeck")
                .join("ios-signing.json"));
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return Ok(PathBuf::from(appdata)
                .join("XwX Deck")
                .join("ios-signing.json"));
        }
        Err("找不到用户配置目录".into())
    }
    #[cfg(not(windows))]
    {
        let home = std::env::var_os("HOME").ok_or("找不到用户目录")?;
        Ok(PathBuf::from(home)
            .join(".xwxdeck")
            .join("ios-signing.json"))
    }
}

pub(crate) fn load_config() -> Result<IosSigningConfig, String> {
    let defaults =
        serde_json::from_str::<BundledSignerDefaults>(BUNDLED_SIGNER_JSON).unwrap_or_default();
    let path = config_path()?;
    let mut cfg = if path.is_file() {
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| format!("读取 iOS 签名配置失败（{}）：{e}", path.display()))?;
        serde_json::from_str::<IosSigningConfig>(&raw)
            .map_err(|e| format!("解析 iOS 签名配置失败（{}）：{e}", path.display()))?
    } else {
        IosSigningConfig::default()
    };

    if cfg.bundle_id.is_none() {
        cfg.bundle_id = std::env::var("XWX_IOS_HOT_BUNDLE_ID")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .or(defaults.bundle_id);
    }
    if cfg.signer_url.is_none() {
        cfg.signer_url = std::env::var("XWX_IOS_HOT_SIGNER_URL")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .or(defaults.signer_url);
    }

    if let Ok(url) = std::env::var("XWX_IOS_SIGNER_URL") {
        let trimmed = url.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("off") {
            cfg.signer_url = None;
        } else {
            cfg.signer_url = Some(trimmed.to_owned());
        }
    }
    if let Ok(token) = std::env::var("XWX_IOS_SIGNER_TOKEN") {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            cfg.signer_token = None;
        } else {
            cfg.signer_token = Some(trimmed.to_owned());
        }
    }
    if let Ok(base) = std::env::var("XWX_IOS_BASE_IPA") {
        if !base.trim().is_empty() {
            cfg.base_ipa_path = Some(base.trim().to_owned());
        }
    }
    if let Ok(bundle) = std::env::var("XWX_IOS_BUNDLE_ID") {
        if !bundle.trim().is_empty() {
            cfg.bundle_id = Some(bundle.trim().to_owned());
        }
    }
    Ok(cfg)
}

pub(crate) fn status_json() -> Value {
    let path = config_path().ok();
    match load_config() {
        Ok(cfg) => {
            let api = cfg.apple_api.as_ref();
            json!({
                "mode": cfg.mode(),
                "configPath": path.as_ref().map(|p| p.display().to_string()),
                "bundleId": cfg.bundle_id(),
                "baseIpaPath": cfg.base_ipa_path,
                "signerUrl": cfg.signer_url,
                "hasSignerToken": cfg.signer_token.as_deref().is_some_and(|s| !s.trim().is_empty()),
                "appleApiConfigured": api.is_some_and(AppleApiConfig::is_complete),
                "appleKeyId": api.map(|a| a.key_id.as_str()).filter(|s| !s.is_empty()),
                "profileName": api.map(AppleApiConfig::profile_name),
            })
        }
        Err(error) => json!({
            "mode": "error",
            "configPath": path.as_ref().map(|p| p.display().to_string()),
            "error": error,
        }),
    }
}

pub(crate) fn save_config(update: &Value) -> Result<Value, String> {
    let path = config_path()?;
    let mut cfg = if path.is_file() {
        let raw = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        serde_json::from_str::<IosSigningConfig>(&raw).unwrap_or_default()
    } else {
        IosSigningConfig::default()
    };

    let opt_str = |obj: &Value, key: &str| -> Option<Option<String>> {
        let val = obj.get(key)?;
        if val.is_null() {
            Some(None)
        } else {
            val.as_str().map(|s| {
                let trimmed = s.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_owned())
            })
        }
    };

    if let Some(v) = opt_str(update, "bundleId") {
        cfg.bundle_id = v;
    }
    if let Some(v) = opt_str(update, "baseIpaPath") {
        cfg.base_ipa_path = v;
    }
    if let Some(v) = opt_str(update, "signerUrl") {
        cfg.signer_url = v;
    }
    if let Some(v) = opt_str(update, "signerToken") {
        cfg.signer_token = v;
    }
    if let Some(api_val) = update.get("appleApi") {
        if api_val.is_null() {
            cfg.apple_api = None;
        } else if api_val.is_object() {
            let mut api = cfg.apple_api.unwrap_or_default();
            if let Some(v) = api_val.get("keyId").and_then(Value::as_str) {
                api.key_id = v.trim().to_owned();
            }
            if let Some(v) = api_val.get("issuerId").and_then(Value::as_str) {
                api.issuer_id = v.trim().to_owned();
            }
            if let Some(v) = api_val.get("privateKeyPath").and_then(Value::as_str) {
                api.private_key_path = v.trim().to_owned();
            }
            if let Some(v) = opt_str(api_val, "apiBaseUrl") {
                api.api_base_url = v;
            }
            if let Some(v) = opt_str(api_val, "profileName") {
                api.profile_name = v;
            }
            if let Some(v) = opt_str(api_val, "certificateId") {
                api.certificate_id = v;
            }
            if let Some(v) = opt_str(api_val, "signingIdentity") {
                api.signing_identity = v;
            }
            if let Some(v) = opt_str(api_val, "p12Path") {
                api.p12_path = v;
            }
            if let Some(v) = opt_str(api_val, "p12Password") {
                api.p12_password = v;
            }
            if let Some(v) = opt_str(api_val, "zsignPath") {
                api.zsign_path = v;
            }
            cfg.apple_api = Some(api);
        }
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败：{e}"))?;
    }
    let body = serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().ok_or("无效配置路径")?)
        .map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(temp.path(), std::fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
    }
    std::io::Write::write_all(&mut temp, body.as_bytes()).map_err(|e| e.to_string())?;
    temp.persist(&path).map_err(|e| e.to_string())?;
    Ok(status_json())
}

pub(crate) fn validate_udid(udid: &str) -> Result<String, String> {
    let trimmed = udid.trim();
    if trimmed.len() < 8
        || trimmed.len() > 64
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(format!("无效设备 UDID：{udid}"));
    }
    Ok(trimmed.to_owned())
}

pub(crate) fn validate_bundle_id(bundle_id: &str) -> Result<String, String> {
    let trimmed = bundle_id.trim();
    if trimmed.is_empty()
        || trimmed.len() > 160
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err(format!("无效 Bundle ID：{bundle_id}"));
    }
    Ok(trimmed.to_owned())
}

pub(crate) fn wildcard_matches(value: &str, pattern: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix('*') {
        value.starts_with(prefix)
    } else {
        value == pattern
    }
}

/// Extract and parse the embedded XML plist from a CMS-signed `.mobileprovision` blob.
pub(crate) fn parse_mobileprovision_bytes(raw: &[u8]) -> Result<ProvisionSummary, String> {
    let start = find_subslice(raw, b"<?xml")
        .or_else(|| find_subslice(raw, b"<plist"))
        .ok_or("描述文件中未找到 plist 内容")?;
    let end_rel = find_subslice(&raw[start..], b"</plist>").ok_or("描述文件 plist 内容不完整")?;
    let xml = std::str::from_utf8(&raw[start..start + end_rel + b"</plist>".len()])
        .map_err(|e| format!("描述文件编码无效：{e}"))?;

    let mut summary = ProvisionSummary {
        uuid: String::new(),
        name: String::new(),
        team_id: String::new(),
        app_id_prefix: String::new(),
        app_id_pattern: String::new(),
        get_task_allow: false,
        provisions_all_devices: false,
        provisioned_devices: Vec::new(),
        expiration_date: None,
    };

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Top,
        Entitlements,
        OtherDict,
    }
    let mut dict_stack: Vec<Section> = Vec::new();
    let mut current_key = String::new();
    let mut array_key: Option<String> = None;
    let mut array_depth: usize = 0;
    let mut text_tag: Option<String> = None;
    let mut text_buf = String::new();

    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                match tag.as_str() {
                    "dict" => {
                        let section = if dict_stack.is_empty() {
                            Section::Top
                        } else if dict_stack.last() == Some(&Section::Top)
                            && current_key == "Entitlements"
                        {
                            Section::Entitlements
                        } else {
                            Section::OtherDict
                        };
                        dict_stack.push(section);
                        current_key.clear();
                    }
                    "array" => {
                        if array_depth == 0 && dict_stack.last() == Some(&Section::Top) {
                            array_key = Some(current_key.clone());
                        }
                        array_depth += 1;
                    }
                    "key" | "string" | "date" => {
                        text_tag = Some(tag);
                        text_buf.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if tag == "true" || tag == "false" {
                    let flag = tag == "true";
                    match dict_stack.last() {
                        Some(Section::Top) if current_key == "ProvisionsAllDevices" => {
                            summary.provisions_all_devices = flag;
                        }
                        Some(Section::Entitlements) if current_key == "get-task-allow" => {
                            summary.get_task_allow = flag;
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Text(e)) => {
                if text_tag.is_some() {
                    if let Ok(decoded) = e.decode() {
                        if let Ok(unescaped) = quick_xml::escape::unescape(&decoded) {
                            text_buf.push_str(&unescaped);
                        } else {
                            text_buf.push_str(&decoded);
                        }
                    }
                }
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                match tag.as_str() {
                    "dict" => {
                        dict_stack.pop();
                        current_key.clear();
                    }
                    "array" => {
                        array_depth = array_depth.saturating_sub(1);
                        if array_depth == 0 {
                            array_key = None;
                        }
                    }
                    "key" => {
                        if text_tag.as_deref() == Some("key") {
                            current_key = text_buf.trim().to_owned();
                        }
                        text_tag = None;
                    }
                    "string" => {
                        if text_tag.as_deref() == Some("string") {
                            let val = text_buf.trim().to_owned();
                            if array_depth == 1 {
                                match array_key.as_deref() {
                                    Some("ProvisionedDevices") if !val.is_empty() => {
                                        summary.provisioned_devices.push(val);
                                    }
                                    Some("TeamIdentifier") if summary.team_id.is_empty() => {
                                        summary.team_id = val;
                                    }
                                    Some("ApplicationIdentifierPrefix")
                                        if summary.app_id_prefix.is_empty() =>
                                    {
                                        summary.app_id_prefix = val;
                                    }
                                    _ => {}
                                }
                            } else if array_depth == 0 {
                                match dict_stack.last() {
                                    Some(Section::Top) if current_key == "UUID" => {
                                        summary.uuid = val;
                                    }
                                    Some(Section::Top) if current_key == "Name" => {
                                        summary.name = val;
                                    }
                                    Some(Section::Entitlements)
                                        if current_key == "application-identifier" =>
                                    {
                                        summary.app_id_pattern = val;
                                    }
                                    _ => {}
                                }
                            }
                        }
                        text_tag = None;
                    }
                    "date" => {
                        if text_tag.as_deref() == Some("date")
                            && array_depth == 0
                            && dict_stack.last() == Some(&Section::Top)
                            && current_key == "ExpirationDate"
                        {
                            summary.expiration_date = Some(text_buf.trim().to_owned());
                        }
                        text_tag = None;
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("解析描述文件 XML 失败：{e}")),
            _ => {}
        }
        buf.clear();
    }

    if summary.app_id_prefix.is_empty() {
        summary.app_id_prefix = summary.team_id.clone();
    }
    Ok(summary)
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

pub(crate) fn inspect_ipa_provision(ipa_path: &Path) -> Result<Option<ProvisionSummary>, String> {
    let file = std::fs::File::open(ipa_path)
        .map_err(|e| format!("无法打开 IPA（{}）：{e}", ipa_path.display()))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| format!("IPA 压缩包格式无效（{}）：{e}", ipa_path.display()))?;
    for idx in 0..archive.len() {
        let mut entry = archive.by_index(idx).map_err(|e| e.to_string())?;
        let name = entry.name().to_owned();
        let parts: Vec<&str> = name.split('/').collect();
        if parts.len() == 3
            && parts[0] == "Payload"
            && parts[1].ends_with(".app")
            && parts[2] == "embedded.mobileprovision"
        {
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            return parse_mobileprovision_bytes(&bytes).map(Some);
        }
    }
    Ok(None)
}

/// Build an Apple App Store Connect API ES256 JWT from a `.p8` PEM private key.
pub(crate) fn build_asc_jwt(
    key_id: &str,
    issuer_id: &str,
    private_key_pem: &str,
    now_secs: i64,
) -> Result<String, String> {
    let signing_key = SigningKey::from_pkcs8_pem(private_key_pem)
        .or_else(|_| p256::SecretKey::from_sec1_pem(private_key_pem).map(SigningKey::from))
        .map_err(|e| format!("无法解析 Apple App Store Connect 私钥（.p8）：{e}"))?;
    let header_json = json!({
        "alg": "ES256",
        "kid": key_id,
        "typ": "JWT",
    });
    let claims_json = json!({
        "iss": issuer_id,
        "iat": now_secs,
        "exp": now_secs + 600,
        "aud": "appstoreconnect-v1",
    });
    let header_b64 = B64_URL.encode(serde_json::to_vec(&header_json).map_err(|e| e.to_string())?);
    let claims_b64 = B64_URL.encode(serde_json::to_vec(&claims_json).map_err(|e| e.to_string())?);
    let signing_input = format!("{header_b64}.{claims_b64}");
    let signature: Signature = signing_key.sign(signing_input.as_bytes());
    let sig_b64 = B64_URL.encode(signature.to_bytes());
    Ok(format!("{signing_input}.{sig_b64}"))
}

fn is_local_or_lan_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.eq_ignore_ascii_case("localhost") || bare.ends_with(".local") {
        return true;
    }
    match bare.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback(),
        Err(_) => false,
    }
}

fn asc_http_client(base_url: &str) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60));
    if is_local_or_lan_url(base_url) {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|e| format!("初始化网络客户端失败：{e}"))
}

fn format_asc_error(status: reqwest::StatusCode, body: &str) -> String {
    if let Ok(parsed) = serde_json::from_str::<Value>(body) {
        if let Some(first) = parsed["errors"].as_array().and_then(|arr| arr.first()) {
            let title = first["title"].as_str().unwrap_or("");
            let detail = first["detail"].as_str().unwrap_or("");
            let combined = [title, detail]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("：");
            if !combined.is_empty() {
                return format!("Apple 开发者接口拒绝（{status}）：{combined}");
            }
        }
    }
    let brief = body.trim();
    if brief.is_empty() {
        format!("Apple 开发者接口返回错误状态 {status}")
    } else {
        format!("Apple 开发者接口返回错误（{status}）：{brief}")
    }
}

async fn asc_request(
    client: &reqwest::Client,
    token: &str,
    method: reqwest::Method,
    url: &str,
    body: Option<&Value>,
) -> Result<Value, String> {
    let mut req = client.request(method, url).bearer_auth(token);
    if let Some(payload) = body {
        req = req.json(payload);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("请求 Apple 开发者接口失败：{e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format_asc_error(status, &text));
    }
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|e| format!("Apple 开发者接口返回无效 JSON：{e}"))
}

fn sha1_hex_upper(bytes: &[u8]) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, bytes);
    let mut out = String::with_capacity(digest.as_ref().len() * 2);
    for byte in digest.as_ref() {
        out.push_str(&format!("{byte:02X}"));
    }
    out
}

/// Registers `udid` (if needed) and creates a refreshed 1-year `IOS_APP_DEVELOPMENT`
/// provisioning profile covering all enabled iOS devices on the developer account.
pub(crate) async fn register_and_fetch_profile(
    api: &AppleApiConfig,
    bundle_id: &str,
    udid: &str,
    device_name: Option<&str>,
) -> Result<(Vec<u8>, ProvisionSummary), String> {
    let udid = validate_udid(udid)?;
    let bundle_id = validate_bundle_id(bundle_id)?;
    let pem = std::fs::read_to_string(&api.private_key_path).map_err(|e| {
        format!(
            "读取 Apple API 私钥文件失败（{}）：{e}",
            api.private_key_path
        )
    })?;
    let jwt = build_asc_jwt(&api.key_id, &api.issuer_id, &pem, Utc::now().timestamp())?;
    let base = api.base_url();
    let client = asc_http_client(base)?;

    // 1. Ensure this device UDID is registered and enabled.
    let lookup_url = format!("{base}/v1/devices?filter[udid]={udid}&limit=10");
    let existing = asc_request(&client, &jwt, reqwest::Method::GET, &lookup_url, None).await?;
    let existing_device = existing["data"]
        .as_array()
        .and_then(|arr| arr.first())
        .cloned();
    let target_device_id = if let Some(dev) = existing_device {
        let id = dev["id"]
            .as_str()
            .ok_or("Apple 返回的设备记录缺少 id")?
            .to_owned();
        if dev["attributes"]["status"].as_str() != Some("ENABLED") {
            let patch_url = format!("{base}/v1/devices/{id}");
            let payload = json!({
                "data": {
                    "id": id,
                    "type": "devices",
                    "attributes": { "status": "ENABLED" }
                }
            });
            asc_request(
                &client,
                &jwt,
                reqwest::Method::PATCH,
                &patch_url,
                Some(&payload),
            )
            .await?;
        }
        id
    } else {
        let label = device_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("XwX-iOS-{}", &udid[udid.len().saturating_sub(6)..]));
        let create_url = format!("{base}/v1/devices");
        let payload = json!({
            "data": {
                "type": "devices",
                "attributes": {
                    "name": label,
                    "platform": "IOS",
                    "udid": udid
                }
            }
        });
        let created = asc_request(
            &client,
            &jwt,
            reqwest::Method::POST,
            &create_url,
            Some(&payload),
        )
        .await?;
        created["data"]["id"]
            .as_str()
            .ok_or("Apple 登记设备后未返回设备 ID")?
            .to_owned()
    };

    // 2. Gather all enabled iOS devices (so previously registered devices stay working).
    let mut device_ids: Vec<String> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut next_url = Some(format!(
        "{base}/v1/devices?filter[status]=ENABLED&filter[platform]=IOS&limit=200"
    ));
    let mut pages = 0u32;
    while let Some(url) = next_url.take() {
        pages += 1;
        if pages > 10 {
            break;
        }
        let page = asc_request(&client, &jwt, reqwest::Method::GET, &url, None).await?;
        if let Some(items) = page["data"].as_array() {
            for item in items {
                if let Some(id) = item["id"].as_str() {
                    if seen_ids.insert(id.to_owned()) {
                        device_ids.push(id.to_owned());
                    }
                }
            }
        }
        next_url = page["links"]["next"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
    }
    if seen_ids.insert(target_device_id.clone()) {
        device_ids.push(target_device_id);
    }

    // 3. Resolve or create matching Bundle ID resource (wildcard IDs often have platform=UNIVERSAL).
    let bundle_res = asc_request(
        &client,
        &jwt,
        reqwest::Method::GET,
        &format!("{base}/v1/bundleIds?filter[platform]=IOS,UNIVERSAL&limit=200"),
        None,
    )
    .await?;
    let mut matched_bundle_id: Option<String> = None;
    let mut wildcard_bundle_id: Option<String> = None;
    if let Some(items) = bundle_res["data"].as_array() {
        for item in items {
            let Some(ident) = item["attributes"]["identifier"].as_str() else {
                continue;
            };
            let Some(id) = item["id"].as_str() else {
                continue;
            };
            if ident == bundle_id {
                matched_bundle_id = Some(id.to_owned());
                break;
            }
            if wildcard_matches(&bundle_id, ident) && wildcard_bundle_id.is_none() {
                wildcard_bundle_id = Some(id.to_owned());
            }
        }
    }
    let bundle_resource_id = match matched_bundle_id.or(wildcard_bundle_id) {
        Some(id) => id,
        None => {
            let created = asc_request(
                &client,
                &jwt,
                reqwest::Method::POST,
                &format!("{base}/v1/bundleIds"),
                Some(&json!({
                    "data": {
                        "type": "bundleIds",
                        "attributes": {
                            "identifier": bundle_id,
                            "name": "XwX Phone",
                            "platform": "IOS"
                        }
                    }
                })),
            )
            .await?;
            created["data"]["id"]
                .as_str()
                .ok_or("Apple 注册 Bundle ID 后未返回 ID")?
                .to_owned()
        }
    };

    // 4. Resolve active Development certificate (prefer SHA-1 match against local signingIdentity).
    let cert_id = if let Some(explicit) = api
        .certificate_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        explicit.to_owned()
    } else {
        let certs = asc_request(
            &client,
            &jwt,
            reqwest::Method::GET,
            &format!("{base}/v1/certificates?filter[certificateType]=IOS_DEVELOPMENT,DEVELOPMENT&limit=50"),
            None,
        )
        .await?;
        let now = Utc::now();
        let wanted_sha1 = api
            .signing_identity
            .as_deref()
            .map(str::trim)
            .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_ascii_uppercase);
        let mut fallback: Option<(DateTime<Utc>, String)> = None;
        let mut exact: Option<String> = None;
        if let Some(items) = certs["data"].as_array() {
            for item in items {
                let Some(id) = item["id"].as_str() else {
                    continue;
                };
                let exp = item["attributes"]["expirationDate"]
                    .as_str()
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .map(|dt| dt.with_timezone(&Utc));
                if exp.is_some_and(|dt| dt <= now) {
                    continue;
                }
                if let Some(ref want) = wanted_sha1 {
                    if let Some(content_b64) = item["attributes"]["certificateContent"].as_str() {
                        if let Ok(der) = B64_STD.decode(content_b64.trim()) {
                            if sha1_hex_upper(&der) == *want {
                                exact = Some(id.to_owned());
                                break;
                            }
                        }
                    }
                }
                let sort_key = exp.unwrap_or(now);
                if fallback.as_ref().is_none_or(|(best, _)| sort_key > *best) {
                    fallback = Some((sort_key, id.to_owned()));
                }
            }
        }
        exact
            .or_else(|| fallback.map(|(_, id)| id))
            .ok_or("Apple 开发者账号中未找到有效的 Development 证书")?
    };

    // 5. Replace any stale profile with the same name and generate a fresh 1-year profile.
    let profile_name = api.profile_name();
    let profiles = asc_request(
        &client,
        &jwt,
        reqwest::Method::GET,
        &format!("{base}/v1/profiles?filter[profileType]=IOS_APP_DEVELOPMENT&limit=200"),
        None,
    )
    .await?;
    if let Some(items) = profiles["data"].as_array() {
        for item in items {
            if item["attributes"]["name"].as_str() == Some(profile_name) {
                if let Some(old_id) = item["id"].as_str() {
                    let _ = asc_request(
                        &client,
                        &jwt,
                        reqwest::Method::DELETE,
                        &format!("{base}/v1/profiles/{old_id}"),
                        None,
                    )
                    .await;
                }
            }
        }
    }

    let device_refs: Vec<Value> = device_ids
        .iter()
        .map(|id| json!({ "id": id, "type": "devices" }))
        .collect();
    let created_profile = asc_request(
        &client,
        &jwt,
        reqwest::Method::POST,
        &format!("{base}/v1/profiles"),
        Some(&json!({
            "data": {
                "type": "profiles",
                "attributes": {
                    "name": profile_name,
                    "profileType": "IOS_APP_DEVELOPMENT"
                },
                "relationships": {
                    "bundleId": { "data": { "id": bundle_resource_id, "type": "bundleIds" } },
                    "certificates": { "data": [{ "id": cert_id, "type": "certificates" }] },
                    "devices": { "data": device_refs }
                }
            }
        })),
    )
    .await?;
    let content_b64 = created_profile["data"]["attributes"]["profileContent"]
        .as_str()
        .ok_or("Apple 创建描述文件后未返回 profileContent")?;
    let profile_bytes = B64_STD
        .decode(content_b64.trim())
        .map_err(|e| format!("解码 Apple 描述文件失败：{e}"))?;
    let summary = parse_mobileprovision_bytes(&profile_bytes)?;
    Ok((profile_bytes, summary))
}

#[cfg(target_os = "macos")]
fn collect_nested_sign_targets(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|e| e.to_string())?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path == root {
                continue;
            }
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(ext, "framework" | "xctest" | "dylib") {
                out.push(path.clone());
            }
            if path.is_dir() && !path.is_symlink() {
                stack.push(path);
            }
        }
    }
    out.sort_by(|a, b| {
        b.components()
            .count()
            .cmp(&a.components().count())
            .then_with(|| a.cmp(b))
    });
    Ok(out)
}

#[cfg(target_os = "macos")]
fn remove_existing_signatures(root: &Path) -> Result<(), String> {
    let mut dirs_to_remove = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|e| e.to_string())?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.file_name().and_then(|s| s.to_str()) == Some("_CodeSignature") && path.is_dir()
            {
                dirs_to_remove.push(path);
            } else if path.is_dir() && !path.is_symlink() {
                stack.push(path);
            }
        }
    }
    for dir in dirs_to_remove {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    let prov = root.join("embedded.mobileprovision");
    if prov.exists() {
        std::fs::remove_file(&prov).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(target_os = "macos")]
fn default_macos_signing_identity() -> Result<String, String> {
    let out = std::process::Command::new("/usr/bin/security")
        .args(["find-identity", "-v", "-p", "codesigning"])
        .output()
        .map_err(|e| format!("查询本机钥匙串证书失败：{e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    for line in stdout.lines() {
        if line.contains("Apple Development:") || line.contains("iPhone Developer:") {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if let Some(sha1) = parts
                .get(1)
                .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Ok((*sha1).to_owned());
            }
        }
    }
    Err("本机钥匙串中未找到 Apple Development 签名证书".into())
}

#[cfg(target_os = "macos")]
fn run_tool(program: &str, args: &[&std::ffi::OsStr]) -> Result<(), String> {
    let out = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("执行 {program} 失败：{e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(format!("{program} 执行失败：{detail}"));
    }
    Ok(())
}

/// Re-sign `base_ipa` with `profile_bytes` and write the verified signed IPA to `output_ipa`.
pub(crate) fn resign_ipa_with_profile(
    base_ipa: &Path,
    profile_bytes: &[u8],
    profile: &ProvisionSummary,
    bundle_id: &str,
    api: &AppleApiConfig,
    output_ipa: &Path,
) -> Result<(), String> {
    let bundle_id = validate_bundle_id(bundle_id)?;
    let app_id = format!("{}.{}", profile.app_id_prefix, bundle_id);
    if !profile.app_id_pattern.is_empty() && !wildcard_matches(&app_id, &profile.app_id_pattern) {
        return Err(format!(
            "描述文件标识（{}）不包含目标应用标识 {}",
            profile.app_id_pattern, app_id
        ));
    }

    if let Some(zsign) = api
        .zsign_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let p12 = api
            .p12_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("使用 zsign 重签时必须配置 appleApi.p12Path")?;
        let staging = tempfile::tempdir().map_err(|e| e.to_string())?;
        let prov_file = staging.path().join("embedded.mobileprovision");
        std::fs::write(&prov_file, profile_bytes).map_err(|e| e.to_string())?;
        let out_tmp = staging.path().join("resigned.ipa");
        let mut cmd = std::process::Command::new(zsign);
        cmd.arg("-k")
            .arg(p12)
            .arg("-m")
            .arg(&prov_file)
            .arg("-b")
            .arg(&bundle_id);
        if let Some(pwd) = api.p12_password.as_deref().filter(|s| !s.is_empty()) {
            cmd.arg("-p").arg(pwd);
        }
        cmd.arg("-o").arg(&out_tmp).arg(base_ipa);
        let out = cmd.output().map_err(|e| format!("启动 zsign 失败：{e}"))?;
        if !out.status.success() {
            return Err(format!(
                "zsign 重签失败：{}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        return persist_ipa(&out_tmp, output_ipa);
    }

    #[cfg(target_os = "macos")]
    {
        use std::ffi::OsStr;
        let identity = match api
            .signing_identity
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(id) => id.to_owned(),
            None => default_macos_signing_identity()?,
        };
        let staging = tempfile::tempdir().map_err(|e| e.to_string())?;
        run_tool(
            "/usr/bin/ditto",
            &[
                OsStr::new("-x"),
                OsStr::new("-k"),
                base_ipa.as_os_str(),
                staging.path().as_os_str(),
            ],
        )?;
        let payload = staging.path().join("Payload");
        let app = std::fs::read_dir(&payload)
            .map_err(|e| format!("IPA 中缺少 Payload 目录：{e}"))?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().and_then(|s| s.to_str()) == Some("app"))
            .ok_or("IPA 的 Payload 目录中未找到 .app")?;

        remove_existing_signatures(&app)?;
        std::fs::write(app.join("embedded.mobileprovision"), profile_bytes)
            .map_err(|e| format!("写入描述文件失败：{e}"))?;

        let info_plist = app.join("Info.plist");
        run_tool(
            "/usr/bin/plutil",
            &[
                OsStr::new("-replace"),
                OsStr::new("CFBundleIdentifier"),
                OsStr::new("-string"),
                OsStr::new(&bundle_id),
                info_plist.as_os_str(),
            ],
        )?;

        for nested in collect_nested_sign_targets(&app)? {
            run_tool(
                "/usr/bin/codesign",
                &[
                    OsStr::new("--force"),
                    OsStr::new("--sign"),
                    OsStr::new(&identity),
                    nested.as_os_str(),
                ],
            )?;
        }

        let ent_path = staging.path().join("entitlements.plist");
        let get_task = if profile.get_task_allow {
            "<true/>"
        } else {
            "<false/>"
        };
        let ent_xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>application-identifier</key>\n  <string>{}</string>\n  <key>com.apple.developer.team-identifier</key>\n  <string>{}</string>\n  <key>get-task-allow</key>\n  {}\n  <key>keychain-access-groups</key>\n  <array>\n    <string>{}</string>\n  </array>\n</dict>\n</plist>\n",
            xml_escape(&app_id),
            xml_escape(&profile.team_id),
            get_task,
            xml_escape(&app_id),
        );
        std::fs::write(&ent_path, ent_xml).map_err(|e| e.to_string())?;

        run_tool(
            "/usr/bin/codesign",
            &[
                OsStr::new("--force"),
                OsStr::new("--sign"),
                OsStr::new(&identity),
                OsStr::new("--entitlements"),
                ent_path.as_os_str(),
                OsStr::new("--generate-entitlement-der"),
                app.as_os_str(),
            ],
        )?;
        run_tool(
            "/usr/bin/codesign",
            &[
                OsStr::new("--verify"),
                OsStr::new("--deep"),
                OsStr::new("--strict"),
                app.as_os_str(),
            ],
        )?;

        let packed = staging.path().join("resigned.ipa");
        run_tool(
            "/usr/bin/ditto",
            &[
                OsStr::new("-c"),
                OsStr::new("-k"),
                OsStr::new("--norsrc"),
                OsStr::new("--keepParent"),
                payload.as_os_str(),
                packed.as_os_str(),
            ],
        )?;
        persist_ipa(&packed, output_ipa)
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = (base_ipa, profile_bytes, output_ipa);
        Err("当前系统本地重签需要配置 appleApi.zsignPath 与 appleApi.p12Path，或配置自定义远程签名服务（signerUrl）。".into())
    }
}

fn persist_ipa(src: &Path, dest: &Path) -> Result<(), String> {
    let parent = dest.parent().ok_or("无效 IPA 输出路径")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("创建签名缓存目录失败：{e}"))?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    let mut reader = std::fs::File::open(src).map_err(|e| e.to_string())?;
    std::io::copy(&mut reader, &mut temp).map_err(|e| e.to_string())?;
    temp.persist(dest).map_err(|e| e.to_string())?;
    Ok(())
}

fn signed_cache_root() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("XWX_DECK_IOS_SIGNED_CACHE").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(local)
                .join("XwX Deck")
                .join("tools")
                .join("cache"));
        }
        Err("找不到 LOCALAPPDATA 目录".into())
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME").ok_or("找不到用户目录")?;
        Ok(PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("XwX Deck")
            .join("tools")
            .join("cache"))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let home = std::env::var_os("HOME").ok_or("找不到用户目录")?;
        Ok(PathBuf::from(home)
            .join(".cache")
            .join("xwx-deck")
            .join("tools"))
    }
}

fn signed_cache_path(base_ipa: &Path, bundle_id: &str) -> Result<PathBuf, String> {
    let mut hasher = Sha256::new();
    hasher.update(base_ipa.to_string_lossy().as_bytes());
    if let Ok(meta) = std::fs::metadata(base_ipa) {
        hasher.update(meta.len().to_le_bytes());
    }
    hasher.update(bundle_id.as_bytes());
    let key = format!("{:x}", hasher.finalize());
    Ok(signed_cache_root()?
        .join("ios-signed")
        .join(format!("XwX-Phone-auto-{}.ipa", &key[..16])))
}

async fn request_remote_signed_ipa(
    signer_url: &str,
    signer_token: Option<&str>,
    udid: &str,
    device_name: Option<&str>,
    bundle_id: &str,
    output_ipa: &Path,
) -> Result<ProvisionSummary, String> {
    let endpoint = format!("{}/v1/ios/sign", signer_url.trim().trim_end_matches('/'));
    let client = asc_http_client(&endpoint)?;
    let mut req = client.post(&endpoint).json(&json!({
        "udid": udid,
        "name": device_name,
        "bundleId": bundle_id,
    }));
    if let Some(token) = signer_token.map(str::trim).filter(|s| !s.is_empty()) {
        req = req.bearer_auth(token);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("连接远程签名服务失败（{endpoint}）：{e}"))?;
    let status = resp.status();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("读取远程签名服务响应失败：{e}"))?;
    if !status.is_success() {
        let msg = String::from_utf8_lossy(&bytes).trim().to_owned();
        return Err(format!("远程签名服务返回错误（{status}）：{msg}"));
    }
    let staging = tempfile::tempdir().map_err(|e| e.to_string())?;
    let tmp = staging.path().join("remote-signed.ipa");
    std::fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
    let summary = inspect_ipa_provision(&tmp)?
        .ok_or("远程签名服务返回的 IPA 缺少 embedded.mobileprovision")?;
    if !summary.covers_device(udid, Utc::now()) {
        return Err(format!("远程签名服务返回的包仍未包含设备 UDID：{udid}"));
    }
    persist_ipa(&tmp, output_ipa)?;
    Ok(summary)
}

/// Prepare a signed helper `.ipa` covering `udid`.
///
/// 1. If `base_ipa` (or cached auto-signed IPA) already has an unexpired profile covering `udid`, reuse it immediately.
/// 2. Otherwise, auto-register `udid` and re-sign using either local Apple App Store Connect API or a custom remote signer.
/// 3. If neither is configured, fail fast with the exact device UDID so the user can sign or register it cleanly.
pub(crate) async fn prepare_ipa_for_device(
    udid: &str,
    device_name: Option<&str>,
    fallback_base_ipa: Option<&Path>,
) -> Result<PreparedHelper, String> {
    let udid = validate_udid(udid)?;
    let cfg = load_config()?;
    let bundle_id = validate_bundle_id(cfg.bundle_id())?;
    let base_ipa = fallback_base_ipa
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| {
            cfg.base_ipa_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        });

    let now = Utc::now();
    let mut base_provision: Option<ProvisionSummary> = None;
    if let Some(ref base) = base_ipa {
        if base.is_file() {
            if let Ok(Some(summary)) = inspect_ipa_provision(base) {
                if summary.covers_device(&udid, now) {
                    return Ok(PreparedHelper {
                        path: base.clone(),
                        udid,
                        auto_signed: false,
                        mode: "base_ipa".into(),
                        provision: Some(summary),
                    });
                }
                base_provision = Some(summary);
            }
        }
    }

    let cache_key_path = base_ipa
        .as_deref()
        .unwrap_or_else(|| Path::new("remote-signer"));
    let cached_ipa = signed_cache_path(cache_key_path, &bundle_id)?;

    let _guard = SIGN_LOCK.lock().await;
    if cached_ipa.is_file() {
        if let Ok(Some(summary)) = inspect_ipa_provision(&cached_ipa) {
            if summary.covers_device(&udid, Utc::now()) {
                return Ok(PreparedHelper {
                    path: cached_ipa,
                    udid,
                    auto_signed: false,
                    mode: "cached_signed".into(),
                    provision: Some(summary),
                });
            }
        }
    }

    if let Some(api) = cfg.apple_api.as_ref().filter(|a| a.is_complete()) {
        let base = base_ipa
            .as_deref()
            .ok_or("未找到用于重签的基础 XwX-Phone.ipa")?;
        if !base.is_file() {
            return Err(format!("找不到基础 IPA：{}", base.display()));
        }
        let (profile_bytes, summary) =
            register_and_fetch_profile(api, &bundle_id, &udid, device_name).await?;
        let base_owned = base.to_path_buf();
        let out_owned = cached_ipa.clone();
        let api_owned = api.clone();
        let bundle_owned = bundle_id.clone();
        let summary_clone = summary.clone();
        tokio::task::spawn_blocking(move || {
            resign_ipa_with_profile(
                &base_owned,
                &profile_bytes,
                &summary_clone,
                &bundle_owned,
                &api_owned,
                &out_owned,
            )
        })
        .await
        .map_err(|e| format!("重签任务异常：{e}"))??;
        return Ok(PreparedHelper {
            path: cached_ipa,
            udid,
            auto_signed: true,
            mode: "local_api".into(),
            provision: Some(summary),
        });
    }

    if let Some(url) = cfg
        .signer_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let summary = request_remote_signed_ipa(
            url,
            cfg.signer_token.as_deref(),
            &udid,
            device_name,
            &bundle_id,
            &cached_ipa,
        )
        .await?;
        return Ok(PreparedHelper {
            path: cached_ipa,
            udid,
            auto_signed: true,
            mode: "remote_signer".into(),
            provision: Some(summary),
        });
    }

    let cfg_file = config_path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "~/.xwxdeck/ios-signing.json".into());
    if let Some(ref base) = base_ipa {
        if base.is_file() {
            let file_name = base
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("所选 IPA");
            if let Some(summary) = base_provision {
                if summary.is_expired(Utc::now()) {
                    return Err(format!(
                        "所选安装包（{file_name}）的签名描述文件已过期，请用你的 Apple 账号重新签名后再试。"
                    ));
                }
                return Err(format!(
                    "所选安装包（{file_name}）的签名描述文件未包含这台设备（UDID：{udid}）。请将该 UDID 登记到你的 Apple 开发者账号并重新签名，或在 {cfg_file} 中配置个人 Apple 开发者 API 自动登记与重签。"
                ));
            }
            return Err(format!(
                "所选安装包（{file_name}）缺少签名描述文件（embedded.mobileprovision），请使用 Xcode 或签名工具为这台设备（UDID：{udid}）签名后再选择。"
            ));
        }
    }
    Err(format!(
        "尚未提供已签名的手机助手安装包（设备 UDID：{udid}）。请选择已为此设备签名的 .ipa 文件，或在 {cfg_file} 中配置个人 Apple 开发者 API（appleApi）自动登记与重签。"
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SignRequest {
    udid: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    bundle_id: Option<String>,
}

struct ServerState {
    expected_token: Option<String>,
    base_ipa: PathBuf,
    bundle_id: String,
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn json_response(status: StatusCode, value: &Value) -> axum::response::Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec()),
    )
        .into_response()
}

fn authorize_bearer(headers: &HeaderMap, expected: Option<&str>) -> bool {
    let Some(expected) = expected.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let Some(actual) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return false;
    };
    constant_time_eq(actual.as_bytes(), expected.as_bytes())
}

fn is_private_client_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        std::net::IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                mapped.is_loopback() || mapped.is_private() || mapped.is_link_local()
            } else {
                v6.is_loopback() || ((v6.segments()[0] & 0xfe00) == 0xfc00)
            }
        }
    }
}

/// Run the built-in authenticated LAN signer server (`--ios-signer-server <ADDR>`).
pub(crate) async fn serve_signer_server(
    bind_addr: &str,
    fallback_base_ipa: Option<PathBuf>,
) -> Result<(), String> {
    let cfg = load_config()?;
    if cfg.mode() != "local_api" {
        return Err(
            "启动签名服务前需在 ~/.xwxdeck/ios-signing.json 中配置 appleApi（keyId、issuerId、privateKeyPath）。".into(),
        );
    }
    let base_ipa = cfg
        .base_ipa_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or(fallback_base_ipa)
        .ok_or("未找到基础 IPA（请在配置中设置 baseIpaPath 或 XWX_IOS_BASE_IPA）")?;
    if !base_ipa.is_file() {
        return Err(format!("找不到基础 IPA：{}", base_ipa.display()));
    }
    let state = Arc::new(ServerState {
        expected_token: cfg.signer_token.clone(),
        base_ipa,
        bundle_id: cfg.bundle_id().to_owned(),
    });

    let app = Router::new()
        .route(
            "/v1/health",
            get(|| async { json_response(StatusCode::OK, &status_json()) }),
        )
        .route(
            "/v1/ios/sign",
            post(
                |ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
                 State(st): State<Arc<ServerState>>,
                 headers: HeaderMap,
                 body: Bytes| async move {
                    if !is_private_client_ip(peer.ip()) {
                        return (StatusCode::FORBIDDEN, "仅允许局域网或本机访问签名服务")
                            .into_response();
                    }
                    if !authorize_bearer(&headers, st.expected_token.as_deref()) {
                        return (StatusCode::UNAUTHORIZED, "签名服务令牌无效").into_response();
                    }
                    let req: SignRequest = match serde_json::from_slice(&body) {
                        Ok(parsed) => parsed,
                        Err(e) => {
                            return (StatusCode::BAD_REQUEST, format!("请求 JSON 无效：{e}"))
                                .into_response();
                        }
                    };
                    let bundle_override = req
                        .bundle_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    if let Some(bundle) = bundle_override {
                        if bundle != st.bundle_id {
                            return (
                                StatusCode::BAD_REQUEST,
                                format!("仅允许签发配置的 Bundle ID：{}", st.bundle_id),
                            )
                                .into_response();
                        }
                    }
                    match prepare_ipa_for_device(
                        &req.udid,
                        req.name.as_deref(),
                        Some(st.base_ipa.as_path()),
                    )
                    .await
                    {
                        Ok(prepared) => match tokio::fs::read(&prepared.path).await {
                            Ok(bytes) => {
                                let mut resp_headers = HeaderMap::new();
                                resp_headers.insert(
                                    header::CONTENT_TYPE,
                                    "application/octet-stream".parse().unwrap(),
                                );
                                if let Some(prov) = prepared.provision {
                                    if let Ok(v) = prov.uuid.parse() {
                                        resp_headers.insert("x-xwx-profile-uuid", v);
                                    }
                                    if let Ok(v) = prov.team_id.parse() {
                                        resp_headers.insert("x-xwx-team-id", v);
                                    }
                                }
                                (StatusCode::OK, resp_headers, bytes).into_response()
                            }
                            Err(e) => (
                                StatusCode::INTERNAL_SERVER_ERROR,
                                format!("读取签名产物失败：{e}"),
                            )
                                .into_response(),
                        },
                        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
                    }
                },
            ),
        )
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(bind_addr)
        .await
        .map_err(|e| format!("监听签名服务地址 {bind_addr} 失败：{e}"))?;
    eprintln!("XwX iOS 自动签名服务已启动：http://{bind_addr}");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await
    .map_err(|e| format!("签名服务运行失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Path as AxumPath;
    use p256::{
        ecdsa::{signature::Verifier, VerifyingKey},
        pkcs8::{EncodePrivateKey, LineEnding},
    };
    use std::io::Write;
    use std::sync::Mutex as StdMutex;
    use zip::write::SimpleFileOptions;

    fn sample_mobileprovision(devices: &[&str], expires: &str, all_devices: bool) -> Vec<u8> {
        let dev_xml: String = devices
            .iter()
            .map(|d| format!("    <string>{d}</string>\n"))
            .collect();
        let all_xml = if all_devices {
            "  <key>ProvisionsAllDevices</key>\n  <true/>\n"
        } else {
            ""
        };
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n  <key>AppIDName</key>\n  <string>XwX Phone</string>\n  <key>ApplicationIdentifierPrefix</key>\n  <array>\n    <string>H4Y7S9CQT7</string>\n  </array>\n  <key>Entitlements</key>\n  <dict>\n    <key>application-identifier</key>\n    <string>H4Y7S9CQT7.*</string>\n    <key>get-task-allow</key>\n    <true/>\n  </dict>\n  <key>ExpirationDate</key>\n  <date>{expires}</date>\n  <key>Name</key>\n  <string>XwX Phone Auto Dev</string>\n  <key>ProvisionedDevices</key>\n  <array>\n{dev_xml}  </array>\n{all_xml}  <key>TeamIdentifier</key>\n  <array>\n    <string>H4Y7S9CQT7</string>\n  </array>\n  <key>UUID</key>\n  <string>11111111-2222-3333-4444-555555555555</string>\n</dict>\n</plist>\n"
        );
        let mut cms = vec![0x30, 0x82, 0x01, 0x00];
        cms.extend_from_slice(plist.as_bytes());
        cms.extend_from_slice(&[0x00, 0x01, 0x02, 0x03]);
        cms
    }

    fn build_fake_ipa(path: &Path, provision: Option<&[u8]>) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts = SimpleFileOptions::default();
        zip.start_file("Payload/XwXDevice.app/Info.plist", opts)
            .unwrap();
        zip.write_all(b"<plist><dict/></plist>").unwrap();
        if let Some(prov) = provision {
            zip.start_file("Payload/XwXDevice.app/embedded.mobileprovision", opts)
                .unwrap();
            zip.write_all(prov).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn parses_mobileprovision_and_checks_device_and_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let ipa = dir.path().join("helper.ipa");
        let prov = sample_mobileprovision(
            &["00008140-00024C3E348B001C", "00008101-0011223344556677"],
            "2099-11-20T07:16:57Z",
            false,
        );
        build_fake_ipa(&ipa, Some(&prov));
        let summary = inspect_ipa_provision(&ipa).unwrap().unwrap();
        assert_eq!(summary.team_id, "H4Y7S9CQT7");
        assert_eq!(summary.app_id_prefix, "H4Y7S9CQT7");
        assert_eq!(summary.app_id_pattern, "H4Y7S9CQT7.*");
        assert!(summary.get_task_allow);
        assert!(!summary.provisions_all_devices);
        assert_eq!(summary.provisioned_devices.len(), 2);

        let now = Utc::now();
        assert!(summary.covers_device("00008101-0011223344556677", now));
        assert!(summary.covers_device("00008101-0011223344556677".to_lowercase().as_str(), now));
        assert!(!summary.covers_device("00008020-9999999999999999", now));

        let expired = sample_mobileprovision(
            &["00008101-0011223344556677"],
            "2020-01-01T00:00:00Z",
            false,
        );
        let expired_summary = parse_mobileprovision_bytes(&expired).unwrap();
        assert!(!expired_summary.covers_device("00008101-0011223344556677", now));

        let enterprise = sample_mobileprovision(&[], "2099-11-20T07:16:57Z", true);
        let ent_summary = parse_mobileprovision_bytes(&enterprise).unwrap();
        assert!(ent_summary.covers_device("ANY-NEW-UDID-1234", now));
    }

    #[test]
    fn builds_and_verifies_es256_jwt_from_pkcs8_p8_key() {
        // Generate an authentic P-256 PKCS#8 PEM key (same format as Apple AuthKey_*.p8).
        let secret = p256::SecretKey::from_slice(&[7u8; 32]).unwrap();
        let pem = secret.to_pkcs8_pem(LineEnding::LF).unwrap();
        let token = build_asc_jwt(
            "ABC123DEF4",
            "11111111-2222-3333-4444-555555555555",
            &pem,
            1_700_000_000,
        )
        .unwrap();
        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        let header: Value = serde_json::from_slice(&B64_URL.decode(parts[0]).unwrap()).unwrap();
        let claims: Value = serde_json::from_slice(&B64_URL.decode(parts[1]).unwrap()).unwrap();
        assert_eq!(header["alg"], "ES256");
        assert_eq!(header["kid"], "ABC123DEF4");
        assert_eq!(claims["iss"], "11111111-2222-3333-4444-555555555555");
        assert_eq!(claims["aud"], "appstoreconnect-v1");
        assert_eq!(claims["exp"], 1_700_000_600);

        let sig_bytes = B64_URL.decode(parts[2]).unwrap();
        let sig = Signature::from_slice(&sig_bytes).unwrap();
        let vk = VerifyingKey::from(&SigningKey::from(&secret));
        let signing_input = format!("{}.{}", parts[0], parts[1]);
        vk.verify(signing_input.as_bytes(), &sig).unwrap();
    }

    #[tokio::test]
    async fn registers_new_udid_and_refreshes_profile_against_mock_asc_api() {
        #[derive(Default)]
        struct MockAsc {
            devices: Vec<(String, String)>, // (id, udid)
            deleted_profiles: Vec<String>,
            created_profile_devices: Vec<String>,
        }
        let state = Arc::new(StdMutex::new(MockAsc {
            devices: vec![("DEV_OLD".into(), "00008140-00024C3E348B001C".into())],
            deleted_profiles: Vec::new(),
            created_profile_devices: Vec::new(),
        }));
        let st_get_dev = state.clone();
        let st_post_dev = state.clone();
        let st_del_prof = state.clone();
        let st_post_prof = state.clone();

        let router = Router::new()
            .route(
                "/v1/devices",
                get(move |uri: axum::http::Uri| {
                    let st = st_get_dev.clone();
                    async move {
                        let guard = st.lock().unwrap();
                        let filter_udid = uri.query().and_then(|q| {
                            q.split('&').find_map(|pair| {
                                let (k, v) = pair.split_once('=')?;
                                (k == "filter[udid]" || k == "filter%5Budid%5D")
                                    .then(|| v.to_owned())
                            })
                        });
                        let data: Vec<Value> = guard
                            .devices
                            .iter()
                            .filter(|(_, u)| filter_udid.as_deref().is_none_or(|want| want.eq_ignore_ascii_case(u)))
                            .map(|(id, u)| json!({"id": id, "type": "devices", "attributes": {"udid": u, "status": "ENABLED"}}))
                            .collect();
                        json_response(StatusCode::OK, &json!({"data": data}))
                    }
                })
                .post(move |body: Bytes| {
                    let st = st_post_dev.clone();
                    async move {
                        let body: Value = serde_json::from_slice(&body).unwrap();
                        let udid = body["data"]["attributes"]["udid"].as_str().unwrap().to_owned();
                        let mut guard = st.lock().unwrap();
                        guard.devices.push(("DEV_NEW_1541".into(), udid.clone()));
                        json_response(
                            StatusCode::OK,
                            &json!({"data": {"id": "DEV_NEW_1541", "type": "devices", "attributes": {"udid": udid, "status": "ENABLED"}}}),
                        )
                    }
                }),
            )
            .route(
                "/v1/bundleIds",
                get(|| async {
                    json_response(
                        StatusCode::OK,
                        &json!({
                            "data": [{
                                "id": "BID_WILD",
                                "type": "bundleIds",
                                "attributes": {"identifier": "*", "platform": "IOS"}
                            }]
                        }),
                    )
                }),
            )
            .route(
                "/v1/certificates",
                get(|| async {
                    json_response(
                        StatusCode::OK,
                        &json!({
                            "data": [{
                                "id": "CERT_1",
                                "type": "certificates",
                                "attributes": {
                                    "certificateType": "DEVELOPMENT",
                                    "expirationDate": "2099-11-20T07:16:57Z",
                                    "certificateContent": B64_STD.encode(b"fake-der-cert")
                                }
                            }]
                        }),
                    )
                }),
            )
            .route(
                "/v1/profiles",
                get(|| async {
                    json_response(
                        StatusCode::OK,
                        &json!({
                            "data": [{
                                "id": "PROF_OLD",
                                "type": "profiles",
                                "attributes": {"name": "XwX Phone Auto Dev"}
                            }]
                        }),
                    )
                })
                .post(move |body: Bytes| {
                    let st = st_post_prof.clone();
                    async move {
                        let body: Value = serde_json::from_slice(&body).unwrap();
                        let mut guard = st.lock().unwrap();
                        guard.created_profile_devices = body["data"]["relationships"]["devices"]["data"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter_map(|d| d["id"].as_str().map(str::to_owned))
                            .collect();
                        let udids: Vec<&str> = guard.devices.iter().map(|(_, u)| u.as_str()).collect();
                        let content = sample_mobileprovision(&udids, "2099-11-20T07:16:57Z", false);
                        json_response(
                            StatusCode::OK,
                            &json!({
                                "data": {
                                    "id": "PROF_NEW",
                                    "type": "profiles",
                                    "attributes": {
                                        "name": "XwX Phone Auto Dev",
                                        "profileContent": B64_STD.encode(content)
                                    }
                                }
                            }),
                        )
                    }
                }),
            )
            .route(
                "/v1/profiles/{id}",
                axum::routing::delete(move |AxumPath(id): AxumPath<String>| {
                    let st = st_del_prof.clone();
                    async move {
                        st.lock().unwrap().deleted_profiles.push(id);
                        StatusCode::NO_CONTENT
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });

        let dir = tempfile::tempdir().unwrap();
        let p8_path = dir.path().join("AuthKey_TEST.p8");
        let secret = p256::SecretKey::from_slice(&[9u8; 32]).unwrap();
        std::fs::write(
            &p8_path,
            secret.to_pkcs8_pem(LineEnding::LF).unwrap().as_str(),
        )
        .unwrap();

        let api = AppleApiConfig {
            key_id: "TESTKEY123".into(),
            issuer_id: "11111111-2222-3333-4444-555555555555".into(),
            private_key_path: p8_path.display().to_string(),
            api_base_url: Some(format!("http://{addr}")),
            profile_name: Some("XwX Phone Auto Dev".into()),
            certificate_id: None,
            signing_identity: None,
            p12_path: None,
            p12_password: None,
            zsign_path: None,
        };

        let new_udid = "00008020-0011223344551541";
        let (_, summary) =
            register_and_fetch_profile(&api, DEFAULT_BUNDLE_ID, new_udid, Some("iPhone-15.4.1"))
                .await
                .unwrap();

        assert!(summary.covers_device(new_udid, Utc::now()));
        assert!(summary.covers_device("00008140-00024C3E348B001C", Utc::now()));
        let guard = state.lock().unwrap();
        assert_eq!(guard.deleted_profiles, vec!["PROF_OLD"]);
        assert!(guard
            .created_profile_devices
            .contains(&"DEV_OLD".to_owned()));
        assert!(guard
            .created_profile_devices
            .contains(&"DEV_NEW_1541".to_owned()));
        server.abort();
    }

    #[tokio::test]
    async fn remote_signer_client_fetches_and_validates_signed_ipa() {
        let new_udid = "00008020-0011223344559999";
        let dir = tempfile::tempdir().unwrap();
        let fake_signed = dir.path().join("server-out.ipa");
        let prov = sample_mobileprovision(&[new_udid], "2099-11-20T07:16:57Z", false);
        build_fake_ipa(&fake_signed, Some(&prov));
        let signed_bytes = std::fs::read(&fake_signed).unwrap();

        let router = Router::new().route(
            "/v1/ios/sign",
            post(move |headers: HeaderMap, body: Bytes| {
                let bytes = signed_bytes.clone();
                async move {
                    if !authorize_bearer(&headers, Some("secret-token")) {
                        return (StatusCode::UNAUTHORIZED, "bad token").into_response();
                    }
                    let req: SignRequest = serde_json::from_slice(&body).unwrap();
                    assert_eq!(req.udid, new_udid);
                    (StatusCode::OK, bytes).into_response()
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });

        let out_ipa = dir.path().join("client-cached.ipa");
        let err = request_remote_signed_ipa(
            &format!("http://{addr}"),
            Some("wrong-token"),
            new_udid,
            Some("TestPhone"),
            DEFAULT_BUNDLE_ID,
            &out_ipa,
        )
        .await
        .unwrap_err();
        assert!(err.contains("401"));

        let summary = request_remote_signed_ipa(
            &format!("http://{addr}"),
            Some("secret-token"),
            new_udid,
            Some("TestPhone"),
            DEFAULT_BUNDLE_ID,
            &out_ipa,
        )
        .await
        .unwrap();
        assert!(summary.covers_device(new_udid, Utc::now()));
        assert!(out_ipa.is_file());
        server.abort();
    }

    #[tokio::test]
    async fn prepare_reuses_covered_base_ipa_and_reports_udid_when_unconfigured() {
        static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _guard = ENV_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let cfg_file = dir.path().join("ios-signing.json");
        let prev_cfg = std::env::var_os("XWX_IOS_SIGNING_CONFIG");
        let prev_url = std::env::var_os("XWX_IOS_SIGNER_URL");
        std::env::set_var("XWX_IOS_SIGNING_CONFIG", &cfg_file);
        std::env::set_var("XWX_IOS_SIGNER_URL", "off");

        let covered_udid = "00008140-00024C3E348B001C";
        let unknown_udid = "00008020-0000000015410000";
        let base_ipa = dir.path().join("base.ipa");
        let prov = sample_mobileprovision(&[covered_udid], "2099-11-20T07:16:57Z", false);
        build_fake_ipa(&base_ipa, Some(&prov));

        let reused = prepare_ipa_for_device(covered_udid, Some("iPhone 16"), Some(&base_ipa))
            .await
            .unwrap();
        assert!(!reused.auto_signed);
        assert_eq!(reused.mode, "base_ipa");
        assert_eq!(reused.path, base_ipa);

        let err = prepare_ipa_for_device(unknown_udid, Some("iPhone 15.4"), Some(&base_ipa))
            .await
            .unwrap_err();
        assert!(
            err.contains(unknown_udid),
            "error should include UDID: {err}"
        );

        let status = save_config(&json!({
            "signerUrl": "http://127.0.0.1:18990",
            "signerToken": "super-secret-token",
            "appleApi": {
                "keyId": "KEY1234567",
                "issuerId": "11111111-2222-3333-4444-555555555555",
                "privateKeyPath": "/tmp/nonexistent.p8",
                "p12Password": "super-secret-p12-pass"
            }
        }))
        .unwrap();
        let rendered = status.to_string();
        assert!(!rendered.contains("super-secret-token"));
        assert!(!rendered.contains("super-secret-p12-pass"));
        assert_eq!(status["mode"], "local_api");
        assert_eq!(status["hasSignerToken"], true);

        match prev_cfg {
            Some(v) => std::env::set_var("XWX_IOS_SIGNING_CONFIG", v),
            None => std::env::remove_var("XWX_IOS_SIGNING_CONFIG"),
        }
        match prev_url {
            Some(v) => std::env::set_var("XWX_IOS_SIGNER_URL", v),
            None => std::env::remove_var("XWX_IOS_SIGNER_URL"),
        }
    }
}
