//! Kiro subscription browser authorization, multi-account credential storage,
//! dual-region credit failover, and runtime dispatch (CreateResponse & GAR).
//! Never reads tokens from KiroCrew's encrypted vault or external CLI secrets.
use super::*;
use axum::{
    extract::State,
    response::{Html, IntoResponse, Redirect},
    routing::get,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};

const BUILDER_ID_START: &str = "https://view.awsapps.com/start";
const BUILDER_ID_PROFILE: &str =
    "arn:aws:codewhisperer:us-east-1:638616132270:profile/AAAACCCCXXXX";
const PORTAL_URL: &str = "https://app.kiro.dev";
const DESKTOP_UA: &str = "Kiro-Desktop/0.2.13";
const CREDIT_REGIONS: [&str; 2] = ["us-east-1", "eu-central-1"];
const CALLBACK_PORTS: [u16; 10] = [
    3128, 4649, 6588, 8008, 9091, 49153, 50153, 51153, 52153, 53153,
];
const SCOPES: [&str; 5] = [
    "codewhisperer:completions",
    "codewhisperer:analysis",
    "codewhisperer:conversations",
    "codewhisperer:transformations",
    "codewhisperer:taskassist",
];
const SIGN_IN_TIMEOUT_SECS: u64 = 600;
const EARLY_REFRESH_SECS: u64 = 120;
const FEATURE_TTL_MS: u64 = 15 * 60 * 1000;
const FEATURE_RETRY_MS: u64 = 60 * 1000;
const FEATURE_TIMEOUT_SECS: u64 = 5;
const CATALOG_TTL_MS: u64 = 10 * 60 * 1000;
const SPENT_MS: u64 = 60 * 60 * 1000;
const REFUSED_MS: u64 = 60 * 60 * 1000;
const PROBE_MS: u64 = 10 * 60 * 1000;
const PACE_BASE_MS: u64 = 1000;
const PACE_MAX_MS: u64 = 20_000;

fn now_secs() -> u64 {
    (millis() / 1000) as u64
}

fn now_ms() -> u64 {
    millis() as u64
}

fn random_token(size: usize) -> Result<String> {
    let mut b = vec![0u8; size];
    getrandom::fill(&mut b).map_err(|_| "无法生成安全随机数")?;
    Ok(URL_SAFE_NO_PAD.encode(b))
}

fn valid_aws_region(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() < 3 {
        return false;
    }
    let first = parts[0];
    let last = parts[parts.len() - 1];
    if first.len() != 2 || !first.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    if !(1..=2).contains(&last.len()) || !last.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    parts[1..parts.len() - 1]
        .iter()
        .all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_lowercase()))
}

fn valid_https_url(s: &str) -> bool {
    reqwest::Url::parse(s).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str().is_some_and(|h| !h.is_empty())
            && u.username().is_empty()
            && u.password().is_none()
    })
}

fn valid_profile_arn(s: &str) -> bool {
    let s = s.trim();
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() != 6 {
        return false;
    }
    if parts[0] != "arn" || parts[1] != "aws" || parts[2] != "codewhisperer" {
        return false;
    }
    if !valid_aws_region(parts[3]) {
        return false;
    }
    if parts[4].len() != 12 || !parts[4].bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let Some(rest) = parts[5].strip_prefix("profile/") else {
        return false;
    };
    !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn clean_arn(s: &str) -> String {
    let trimmed = s.trim();
    if valid_profile_arn(trimmed) {
        trimmed.to_string()
    } else {
        String::new()
    }
}

fn region_of(profile: &str, signed_in: &str) -> String {
    let parts: Vec<&str> = profile.split(':').collect();
    if parts.len() > 4 && CREDIT_REGIONS.contains(&parts[3]) {
        return parts[3].to_string();
    }
    if signed_in.starts_with("eu-") {
        "eu-central-1".into()
    } else {
        "us-east-1".into()
    }
}

fn is_builder_id(login_provider: &str) -> bool {
    login_provider.eq_ignore_ascii_case("builderid")
}

fn plan_name(title: &str) -> String {
    title
        .split_whitespace()
        .filter(|w| !w.is_empty())
        .map(|w| {
            let lower = w.to_ascii_lowercase();
            if lower == "kiro" {
                "Kiro".to_string()
            } else {
                let mut chars = lower.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                    None => String::new(),
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn html_page(ok: bool, title: &str, body: &str) -> Html<String> {
    let icon = if ok { "✓" } else { "✕" };
    let color = if ok { "#2a9d5c" } else { "#c0392b" };
    Html(format!(
        "<!doctype html><meta charset=\"utf-8\"><title>{}</title>\
<style>body{{font:15px system-ui,sans-serif;display:grid;place-items:center;min-height:90vh;margin:0;color:#222;background:#fafafa}}\
@media (prefers-color-scheme:dark){{body{{color:#eee;background:#161616}}}}\
main{{text-align:center;max-width:28rem;padding:1rem}}.d{{font-size:2rem;color:{color}}}</style>\
<main><div class=\"d\">{icon}</div><h1>{}</h1><p>{}</p></main>",
        escape_html(title),
        escape_html(title),
        escape_html(body)
    ))
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    id: String,
    label: String,
    email: String,
    #[serde(default)]
    login_provider: String,
    #[serde(default)]
    auth_method: String,
    #[serde(default)]
    start_url: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    profile_arn: String,
    #[serde(default)]
    profiles: BTreeMap<String, String>,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    client_secret: String,
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    expires_at: u64,
    #[serde(default)]
    plan: String,
    #[serde(default)]
    signed_out: bool,
}

impl Account {
    fn is_connected(&self) -> bool {
        !self.signed_out && (!self.refresh_token.is_empty() || self.expires_at > now_secs())
    }

    fn two_regions(&self) -> bool {
        self.auth_method == "idc" && !is_builder_id(&self.login_provider)
    }

    fn primary_region(&self) -> String {
        if !self.profile_arn.is_empty() {
            return region_of(&self.profile_arn, &self.region);
        }
        for r in CREDIT_REGIONS {
            if self.profiles.contains_key(r) {
                return r.to_string();
            }
        }
        region_of("", &self.region)
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DetectedSso {
    start_url: String,
    region: String,
}

#[derive(Clone)]
struct AwsFlow {
    region: String,
    start_url: String,
    login_provider: String,
    state: String,
    verifier: String,
    redirect: String,
    client_id: String,
    client_secret: String,
    authorize_url: String,
    portal_key: String,
}

struct Flow {
    id: String,
    url: String,
    status: String,
    error: String,
    account_id: String,
    old_account: Option<Account>,
    portal_state: String,
    portal_verifier: String,
    portal_redirect: String,
    aws_redirect: String,
    stage: String,
    busy: bool,
    aws: Option<AwsFlow>,
    cancel: tokio::sync::watch::Sender<bool>,
}

#[derive(Default)]
struct RegionState {
    probed_at: u64,
    spent: HashMap<String, u64>,
    overage: HashSet<String>,
    refused: HashMap<String, u64>,
    recheck: HashSet<String>,
}

struct FeatureEntry {
    token: String,
    profile: String,
    until_ms: u64,
    create_response: bool,
}

struct NativeCatalogEntry {
    until_ms: u64,
    models: HashMap<String, kiro_protocol::NativeReasoning>,
    context_windows: HashMap<String, u64>,
}

#[derive(Default)]
struct RuntimeState {
    regions: HashMap<String, RegionState>,
    features: HashMap<String, FeatureEntry>,
    natives: HashMap<String, NativeCatalogEntry>,
}

#[derive(Clone)]
struct ActiveAuth {
    account_id: String,
    access_token: String,
    idc: bool,
    two_regions: bool,
    region: String,
    profile_arn: String,
    profiles: BTreeMap<String, String>,
    login_provider: String,
}

#[derive(Clone)]
pub(super) struct KiroAccounts {
    path: PathBuf,
    accounts: Arc<Mutex<Vec<Account>>>,
    flow: Arc<Mutex<Option<Flow>>>,
    refresh_lock: Arc<Mutex<()>>,
    runtime_state: Arc<Mutex<RuntimeState>>,
    detected_sso: Arc<std::sync::Mutex<Option<DetectedSso>>>,
    client: reqwest::Client,
    stream_client: reqwest::Client,
    test_base: String,
    test: bool,
    machine_id: String,
}

fn detect_enterprise_region_from_files(home: &Path) -> Option<String> {
    let dir = home.join(".kiro").join("enterprise-management");
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path().join("entry.json");
        let Ok(raw) = fs::read_to_string(path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let arn = val["profileArn"]
            .as_str()
            .or_else(|| val["profile_arn"].as_str())
            .or_else(|| val["enterprise"]["profileArn"].as_str())
            .unwrap_or("");
        if valid_profile_arn(arn) {
            return Some(region_of(arn, ""));
        }
    }
    None
}

fn detect_sso_from_cache_file(home: &Path) -> Option<DetectedSso> {
    let path = home
        .join(".aws")
        .join("sso")
        .join("cache")
        .join("kiro-auth-token.json");
    let raw = fs::read_to_string(path).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    detect_sso_from_json(&val)
}

fn detect_sso_from_json(val: &Value) -> Option<DetectedSso> {
    let start_url = val["startUrl"]
        .as_str()
        .or_else(|| val["start_url"].as_str())
        .map(str::trim)
        .filter(|s| valid_https_url(s) && *s != BUILDER_ID_START)?;
    let region = val["region"]
        .as_str()
        .or_else(|| val["idcRegion"].as_str())
        .map(str::trim)
        .filter(|s| valid_aws_region(s))
        .unwrap_or("us-east-1");
    Some(DetectedSso {
        start_url: start_url.to_string(),
        region: region.to_string(),
    })
}

fn detect_sso_via_kirocrew(home: &Path) -> Option<DetectedSso> {
    let cmd: Option<std::process::Command> = {
        #[cfg(windows)]
        {
            std::env::var("LOCALAPPDATA")
                .ok()
                .and_then(|local_app_data| {
                    let py = PathBuf::from(local_app_data)
                        .join("Programs")
                        .join("KiroCrew")
                        .join("resources")
                        .join("backend-dist")
                        .join("kirocrew-backend")
                        .join("python.exe");
                    if py.is_file() {
                        let mut c = std::process::Command::new(py);
                        c.args([
                            "-s",
                            "-P",
                            "-m",
                            "kiro_crew",
                            "kas",
                            "whoami",
                            "--format",
                            "json",
                        ]);
                        c.env_remove("PYTHONPATH");
                        c.env_remove("PYTHONHOME");
                        Some(c)
                    } else {
                        None
                    }
                })
        }
        #[cfg(not(windows))]
        {
            None
        }
    };
    let mut command = cmd.unwrap_or_else(|| {
        let mut c = std::process::Command::new("kirocrew");
        c.args(["kas", "whoami", "--format", "json"]);
        c
    });
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().ok()?;
    let deadline = std::time::Instant::now() + Duration::from_secs(4);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(_) => return None,
        }
    };
    if !status.success() {
        return None;
    }
    let mut stdout = String::new();
    use std::io::Read;
    if let Some(mut out) = child.stdout.take() {
        let _ = out.read_to_string(&mut stdout);
    }
    let val: Value = serde_json::from_str(stdout.trim()).ok()?;
    if val["accountType"].as_str() != Some("IamIdentityCenter") {
        return None;
    }
    let start_url = val["startUrl"]
        .as_str()
        .map(str::trim)
        .filter(|s| valid_https_url(s) && *s != BUILDER_ID_START)?;
    let region = val["region"]
        .as_str()
        .map(str::trim)
        .filter(|s| valid_aws_region(s))
        .map(str::to_string)
        .or_else(|| detect_enterprise_region_from_files(home))
        .unwrap_or_else(|| "us-east-1".to_string());
    Some(DetectedSso {
        start_url: start_url.to_string(),
        region,
    })
}

fn detect_local_sso_blocking() -> Option<DetectedSso> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)?;
    detect_sso_via_kirocrew(&home).or_else(|| detect_sso_from_cache_file(&home))
}

impl KiroAccounts {
    pub fn open(root: &Path, isolated: bool, test: bool, base: &str) -> Result<Self> {
        let path = root.join("kiro-accounts.json");
        let accounts = read(&path)?
            .map(|v| {
                serde_json::from_str(&v).map_err(|_| "Kiro 账号文件损坏，原文件已保留".to_string())
            })
            .transpose()?
            .unwrap_or_default();
        let builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none());
        let stream_builder = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(25))
            .redirect(reqwest::redirect::Policy::none());
        let seed = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| root.to_string_lossy().into_owned());
        let detected_sso = Arc::new(std::sync::Mutex::new(None));
        if !isolated && !test {
            let slot = detected_sso.clone();
            let _ = std::thread::Builder::new()
                .name("kiro-sso-detect".into())
                .spawn(move || {
                    if let Some(found) = detect_local_sso_blocking() {
                        if let Ok(mut guard) = slot.lock() {
                            *guard = Some(found);
                        }
                    }
                });
        }
        Ok(Self {
            path,
            accounts: Arc::new(Mutex::new(accounts)),
            flow: Arc::new(Mutex::new(None)),
            refresh_lock: Arc::new(Mutex::new(())),
            runtime_state: Arc::new(Mutex::new(RuntimeState::default())),
            detected_sso,
            client: if test { builder.no_proxy() } else { builder }
                .build()
                .map_err(err)?,
            stream_client: if test {
                stream_builder.no_proxy()
            } else {
                stream_builder
            }
            .build()
            .map_err(err)?,
            test_base: base.trim_end_matches('/').to_string(),
            test,
            machine_id: kiro_protocol::machine_id(&seed),
        })
    }

    fn save(&self, accounts: &[Account]) -> Result<()> {
        write(&self.path, &serde_json::to_string(accounts).map_err(err)?)
    }

    fn ide_ua(&self) -> String {
        format!("KiroIDE-1.1.70-{}", self.machine_id)
    }

    fn assert_trusted_url(&self, raw: &str) -> Result<reqwest::Url> {
        let url = reqwest::Url::parse(raw).map_err(|_| "Kiro 请求地址无效")?;
        let trusted = if self.test {
            url.scheme() == "http" && url.host_str() == Some("127.0.0.1")
        } else {
            url.scheme() == "https"
                && url.host_str().is_some_and(|h| {
                    h == "kiro.dev" || h.ends_with(".kiro.dev") || h.ends_with(".amazonaws.com")
                })
        };
        if !trusted
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err("Kiro 返回了不受信任的请求地址".into());
        }
        Ok(url)
    }

    fn oidc_base(&self, region: &str) -> Result<String> {
        if !valid_aws_region(region) {
            return Err("AWS 区域格式无效".into());
        }
        let base = if self.test {
            format!("{}/oidc/{region}", self.test_base)
        } else {
            format!("https://oidc.{region}.amazonaws.com")
        };
        self.assert_trusted_url(&base)?;
        Ok(base)
    }

    fn management_base(&self, region: &str) -> Result<String> {
        if !valid_aws_region(region) {
            return Err("AWS 区域格式无效".into());
        }
        let base = if self.test {
            format!("{}/management/{region}", self.test_base)
        } else {
            format!("https://management.{region}.kiro.dev")
        };
        self.assert_trusted_url(&base)?;
        Ok(base)
    }

    fn runtime_base(&self, region: &str) -> Result<String> {
        if !valid_aws_region(region) {
            return Err("AWS 区域格式无效".into());
        }
        let base = if self.test {
            format!("{}/runtime/{region}", self.test_base)
        } else {
            format!("https://runtime.{region}.kiro.dev")
        };
        self.assert_trusted_url(&base)?;
        Ok(base)
    }

    fn auth_service_base(&self, region: &str) -> Result<String> {
        if !valid_aws_region(region) {
            return Err("AWS 区域格式无效".into());
        }
        let base = if self.test {
            format!("{}/auth/{region}", self.test_base)
        } else {
            format!("https://prod.{region}.auth.desktop.kiro.dev")
        };
        self.assert_trusted_url(&base)?;
        Ok(base)
    }

    fn portal_base(&self) -> Result<String> {
        let base = if self.test {
            format!("{}/portal", self.test_base)
        } else {
            PORTAL_URL.to_string()
        };
        self.assert_trusted_url(&base)?;
        Ok(base)
    }

    pub async fn endpoint_for(&self, id: &str) -> Result<String> {
        let region = self
            .accounts
            .lock()
            .await
            .iter()
            .find(|a| a.id == id)
            .map(Account::primary_region)
            .unwrap_or_else(|| "us-east-1".to_string());
        self.runtime_base(&region)
    }

    pub async fn snapshot(&self) -> Value {
        let accounts = self.accounts.lock().await;
        let flow = self.flow.lock().await;
        let rows: Vec<_> = accounts
            .iter()
            .map(|a| {
                json!({
                    "id": a.id,
                    "label": a.label,
                    "email": a.email,
                    "platform": "kiro",
                    "loginProvider": a.login_provider,
                    "plan": a.plan,
                    "status": if a.is_connected() { "connected" } else { "signed-out" }
                })
            })
            .collect();
        drop(accounts);
        let detected = self
            .detected_sso
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
            .map(|d| json!(d))
            .unwrap_or(Value::Null);
        json!({
            "accounts": rows,
            "flow": flow.as_ref().map(|f| json!({
                "id": f.id,
                "platform": "kiro",
                "status": f.status,
                "error": f.error,
                "accountId": f.account_id
            })),
            "detectedSso": detected
        })
    }

    pub async fn cancel(&self) {
        if let Some(f) = self
            .flow
            .lock()
            .await
            .as_mut()
            .filter(|f| f.status == "waiting" || f.status == "exchanging")
        {
            f.status = "cancelled".into();
            f.stage = "over".into();
            let _ = f.cancel.send(true);
        }
    }

    pub async fn authorization_url(&self) -> Result<String> {
        self.flow
            .lock()
            .await
            .as_ref()
            .filter(|f| f.status == "waiting")
            .map(|f| f.url.clone())
            .ok_or("没有待完成的 Kiro 登录".into())
    }

    async fn sign_in_post(&self, url: &str, body: &Value) -> Result<Value> {
        let url = self.assert_trusted_url(url)?;
        let res = self
            .client
            .post(url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .header("User-Agent", self.ide_ua())
            .json(body)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    "连接 Kiro 授权服务超时，请检查网络与系统代理".to_string()
                } else {
                    "无法连接 Kiro 授权服务，请检查网络与系统代理".to_string()
                }
            })?;
        let status = res.status().as_u16();
        let bytes = res.bytes().await.map_err(|_| "Kiro 授权响应中断")?;
        if bytes.len() > 2 * 1024 * 1024 {
            return Err("Kiro 授权响应过大".into());
        }
        let parsed = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
        if !(200..300).contains(&status) {
            let reason = parsed["error_description"]
                .as_str()
                .or_else(|| parsed["message"].as_str())
                .or_else(|| parsed["error"].as_str())
                .unwrap_or("");
            return Err(if reason.is_empty() {
                format!("Kiro 登录请求被拒绝（HTTP {status}）")
            } else {
                format!("Kiro 登录请求被拒绝（HTTP {status}）：{reason}")
            });
        }
        if !parsed.is_object() {
            return Err("Kiro 授权服务返回无效响应".into());
        }
        Ok(parsed)
    }

    async fn management_call(
        &self,
        region: &str,
        token: &str,
        method: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> std::result::Result<Value, (u16, String)> {
        let base = self.management_base(region).map_err(|e| (400, e))?;
        let mut url = reqwest::Url::parse(&format!("{base}/{method}"))
            .map_err(|_| (400, "Kiro 管理接口地址无效".to_string()))?;
        if body.is_none() && !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query.iter().copied());
        }
        let req = match body {
            Some(b) => self
                .client
                .post(url)
                .bearer_auth(token)
                .header("Accept", "application/json")
                .header("Content-Type", "application/json")
                .json(b),
            None => self
                .client
                .get(url)
                .bearer_auth(token)
                .header("Accept", "application/json"),
        };
        let res = req
            .send()
            .await
            .map_err(|_| (502, "连接 Kiro 管理服务失败".to_string()))?;
        let status = res.status().as_u16();
        let bytes = res
            .bytes()
            .await
            .map_err(|_| (502, "Kiro 管理响应中断".to_string()))?;
        if bytes.len() > 8 * 1024 * 1024 {
            return Err((502, "Kiro 管理响应过大".into()));
        }
        let text_body = String::from_utf8_lossy(&bytes).into_owned();
        if !(200..300).contains(&status) {
            return Err((status, text_body));
        }
        serde_json::from_slice::<Value>(&bytes)
            .map_err(|_| (502, "Kiro 管理服务返回无效 JSON".into()))
    }

    async fn discover_profiles(
        &self,
        token: &str,
        auth_method: &str,
        builder_id: bool,
    ) -> Result<(BTreeMap<String, String>, bool, HashSet<String>)> {
        let mut answered = HashSet::new();
        if builder_id {
            let mut map = BTreeMap::new();
            map.insert("us-east-1".into(), BUILDER_ID_PROFILE.into());
            return Ok((map, true, answered));
        }
        let mut found = BTreeMap::new();
        let mut last_err = None;
        for region in CREDIT_REGIONS {
            match self
                .management_call(
                    region,
                    token,
                    "List-Available-Profiles",
                    &[],
                    Some(&json!({})),
                )
                .await
            {
                Ok(out) => {
                    if let Some(profiles) = out["profiles"].as_array() {
                        answered.insert(region.to_string());
                        for p in profiles {
                            let arn = clean_arn(p["arn"].as_str().unwrap_or(""));
                            if !arn.is_empty() {
                                let r = region_of(&arn, region);
                                found.entry(r).or_insert(arn);
                            }
                        }
                    }
                }
                Err((status, body)) => {
                    if auth_method == "idc" && status == 403 && body.contains("Builder ID") {
                        let mut map = BTreeMap::new();
                        map.insert("us-east-1".into(), BUILDER_ID_PROFILE.into());
                        return Ok((map, true, answered));
                    }
                    last_err = Some(format!("HTTP {status}: {}", body.trim()));
                }
            }
        }
        if found.is_empty() {
            return Err(last_err
                .map(|e| format!("未查询到 Kiro Profile（{e}）"))
                .unwrap_or_else(|| "当前账号未开通可用的 Kiro Profile".into()));
        }
        Ok((found, false, answered))
    }

    async fn fetch_who(
        &self,
        token: &str,
        auth_method: &str,
        login_provider: &str,
        initial_profile: &str,
        signed_in_region: &str,
    ) -> (String, BTreeMap<String, String>, bool, String, String) {
        let mut builder_id = is_builder_id(login_provider);
        let mut profile = clean_arn(initial_profile);
        let mut profiles = BTreeMap::new();
        if auth_method == "idc" || profile.is_empty() {
            if let Ok((found, detected_builder, _)) =
                self.discover_profiles(token, auth_method, builder_id).await
            {
                builder_id |= detected_builder;
                profiles = found;
            }
        }
        if !profile.is_empty() {
            profiles
                .entry(region_of(&profile, signed_in_region))
                .or_insert_with(|| profile.clone());
        } else {
            for r in CREDIT_REGIONS {
                if let Some(arn) = profiles.get(r) {
                    profile = arn.clone();
                    break;
                }
            }
            if profile.is_empty() {
                if let Some(arn) = profiles.values().next() {
                    profile = arn.clone();
                }
            }
        }
        if profile.is_empty() {
            return (
                String::new(),
                profiles,
                builder_id,
                String::new(),
                String::new(),
            );
        }
        let region = region_of(&profile, signed_in_region);
        let usage = self
            .management_call(
                &region,
                token,
                "Get-Usage-Limits",
                &[
                    ("origin", "KIRO_CLI"),
                    ("profileArn", profile.as_str()),
                    ("resourceType", "CREDIT"),
                    ("isEmailRequired", "true"),
                ],
                None,
            )
            .await;
        let (email, plan) = match usage {
            Ok(data) => (
                data["userInfo"]["email"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                plan_name(
                    data["subscriptionInfo"]["subscriptionTitle"]
                        .as_str()
                        .unwrap_or(""),
                ),
            ),
            Err(_) => (String::new(), String::new()),
        };
        (profile, profiles, builder_id, email, plan)
    }

    async fn register_aws_flow(
        &self,
        login_option: &str,
        issuer: &str,
        region: &str,
        aws_redirect: &str,
        portal_key: String,
    ) -> Result<AwsFlow> {
        let oidc = self.oidc_base(region)?;
        let reg = self
            .sign_in_post(
                &format!("{oidc}/client/register"),
                &json!({
                    "clientName": "Kiro IDE",
                    "clientType": "public",
                    "scopes": SCOPES,
                    "grantTypes": ["authorization_code", "refresh_token"],
                    "redirectUris": ["http://127.0.0.1/oauth/callback"],
                    "issuerUrl": issuer
                }),
            )
            .await?;
        let client_id = reg["clientId"].as_str().unwrap_or("").to_string();
        let client_secret = reg["clientSecret"].as_str().unwrap_or("").to_string();
        if client_id.is_empty() {
            return Err("AWS SSO OIDC 未返回 clientId".into());
        }
        let state = random_token(24)?;
        let verifier = random_token(48)?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let scopes_joined = SCOPES.join(",");
        let mut auth_url = reqwest::Url::parse(&format!("{oidc}/authorize")).map_err(err)?;
        auth_url.query_pairs_mut().extend_pairs([
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", aws_redirect),
            ("scopes", scopes_joined.as_str()),
            ("state", state.as_str()),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
        ]);
        let login_provider = match login_option {
            "builderid" => "BuilderId",
            "internal" => "Internal",
            _ => "Enterprise",
        }
        .to_string();
        Ok(AwsFlow {
            region: region.to_string(),
            start_url: issuer.to_string(),
            login_provider,
            state,
            verifier,
            redirect: aws_redirect.to_string(),
            client_id,
            client_secret,
            authorize_url: auth_url.into(),
            portal_key,
        })
    }

    async fn bind_callback_listener(
        allow_ephemeral: bool,
    ) -> Result<(tokio::net::TcpListener, u16)> {
        for port in CALLBACK_PORTS {
            if let Ok(listener) = tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
                return Ok((listener, port));
            }
        }
        if allow_ephemeral {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .map_err(|_| "无法启动本地 Kiro 登录回调")?;
            let port = listener.local_addr().map_err(err)?.port();
            return Ok((listener, port));
        }
        Err("Kiro 登录回调端口均被占用，请关闭其他 Kiro 登录页面后重试".into())
    }

    pub async fn begin(&self, input: &Value) -> Result<()> {
        let id = text(input, "accountId").trim();
        let old = if id.is_empty() {
            None
        } else {
            let found = self
                .accounts
                .lock()
                .await
                .iter()
                .find(|a| a.id == id)
                .cloned();
            if found.is_none() {
                return Err("Kiro 账号不存在".into());
            }
            found
        };

        let raw_method = text(input, "loginMethod").trim();
        let raw_start = text(input, "startUrl").trim();
        let raw_region = text(input, "region").trim();

        let method = if !raw_method.is_empty() {
            raw_method
        } else if let Some(prev) = &old {
            if prev.auth_method == "idc" {
                if is_builder_id(&prev.login_provider) {
                    "builderid"
                } else {
                    "enterprise"
                }
            } else {
                "portal"
            }
        } else if !raw_start.is_empty() {
            "enterprise"
        } else {
            "portal"
        };

        if !["enterprise", "builderid", "portal"].contains(&method) {
            return Err("不支持的 Kiro 登录方式".into());
        }

        let start_url = match method {
            "enterprise" => {
                if !raw_start.is_empty() {
                    raw_start.to_string()
                } else if let Some(prev) = old.as_ref().filter(|a| !a.start_url.is_empty()) {
                    prev.start_url.clone()
                } else {
                    String::new()
                }
            }
            "builderid" => BUILDER_ID_START.to_string(),
            _ => String::new(),
        };

        let region = if !raw_region.is_empty() {
            raw_region.to_string()
        } else if let Some(prev) = old.as_ref().filter(|a| !a.region.is_empty()) {
            prev.region.clone()
        } else {
            "us-east-1".to_string()
        };

        if method == "enterprise" && !valid_https_url(&start_url) {
            return Err("请输入有效的组织 HTTPS Start URL".into());
        }
        if method != "portal" && !valid_aws_region(&region) {
            return Err("请输入有效的 AWS 区域，例如 us-east-1".into());
        }

        self.cancel().await;
        let (listener, port) = Self::bind_callback_listener(method != "portal").await?;
        let portal_state = random_token(24)?;
        let portal_verifier = random_token(48)?;
        let portal_redirect = format!("http://localhost:{port}");
        let aws_redirect = format!("http://127.0.0.1:{port}/oauth/callback");

        let (initial_url, stage, aws_flow) = if method == "enterprise" || method == "builderid" {
            let opt = if method == "enterprise" {
                "awsidc"
            } else {
                "builderid"
            };
            let aws = self
                .register_aws_flow(opt, &start_url, &region, &aws_redirect, String::new())
                .await?;
            let url = aws.authorize_url.clone();
            (url, "aws".to_string(), Some(aws))
        } else {
            let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(portal_verifier.as_bytes()));
            let portal = self.portal_base()?;
            let mut url = reqwest::Url::parse(&format!("{portal}/signin")).map_err(err)?;
            url.query_pairs_mut().extend_pairs([
                ("state", portal_state.as_str()),
                ("code_challenge", challenge.as_str()),
                ("code_challenge_method", "S256"),
                ("redirect_uri", portal_redirect.as_str()),
                ("redirect_from", "KiroIDE"),
            ]);
            (url.into(), "portal".to_string(), None)
        };

        let flow_id = random_token(18)?;
        let (cancel, mut cancelled) = tokio::sync::watch::channel(false);
        *self.flow.lock().await = Some(Flow {
            id: flow_id.clone(),
            url: initial_url,
            status: "waiting".into(),
            error: String::new(),
            account_id: String::new(),
            old_account: old,
            portal_state,
            portal_verifier,
            portal_redirect,
            aws_redirect,
            stage,
            busy: false,
            aws: aws_flow,
            cancel,
        });

        let engine = self.clone();
        let app = Router::new()
            .route("/oauth/callback", get(kiro_callback))
            .route("/signin/callback", get(kiro_callback))
            .with_state((self.clone(), flow_id.clone()));

        tokio::spawn(async move {
            let shutdown = async move {
                tokio::select! {
                    _ = cancelled.changed() => {}
                    _ = tokio::time::sleep(Duration::from_secs(SIGN_IN_TIMEOUT_SECS)) => {
                        let mut guard = engine.flow.lock().await;
                        if let Some(f) = guard.as_mut().filter(|f| f.id == flow_id && f.status == "waiting") {
                            f.status = "failed".into();
                            f.stage = "over".into();
                            f.error = "Kiro 登录已超时，请重试".into();
                        }
                    }
                }
            };
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(shutdown)
                .await;
        });

        Ok(())
    }

    async fn finish_account(
        &self,
        flow_id: &str,
        old_account: Option<Account>,
        mut candidate: Account,
    ) -> Result<String> {
        let (profile, profiles, detected_builder, email, plan) = self
            .fetch_who(
                &candidate.access_token,
                &candidate.auth_method,
                &candidate.login_provider,
                &candidate.profile_arn,
                &candidate.region,
            )
            .await;
        if detected_builder {
            candidate.login_provider = "BuilderId".into();
        }
        candidate.profile_arn = profile;
        candidate.profiles = profiles;
        candidate.email = email;
        candidate.plan = plan;
        if let Some(old) = &old_account {
            if !old.email.is_empty()
                && !candidate.email.is_empty()
                && !old.email.eq_ignore_ascii_case(&candidate.email)
            {
                return Err("登录的账号与原账号不一致，原登录已保留".into());
            }
        }
        let mut accounts = self.accounts.lock().await;
        let flow_guard = self.flow.lock().await;
        if flow_guard
            .as_ref()
            .is_none_or(|f| f.id != flow_id || f.stage == "over" || f.status == "cancelled")
        {
            return Err("登录已取消".into());
        }
        drop(flow_guard);

        let mut next = accounts.clone();
        if let Some(old) = old_account {
            candidate.id = old.id.clone();
            candidate.label = old.label;
            next.retain(|a| a.id != old.id);
            next.push(candidate.clone());
        } else if let Some(idx) = next.iter().position(|a| {
            !candidate.email.is_empty()
                && a.email.eq_ignore_ascii_case(&candidate.email)
                && a.login_provider
                    .eq_ignore_ascii_case(&candidate.login_provider)
        }) {
            candidate.id = next[idx].id.clone();
            candidate.label = next[idx].label.clone();
            next[idx] = candidate.clone();
        } else {
            candidate.id = format!("kiro-{}", random_token(18)?);
            candidate.label = format!("Kiro-{}", next.len() + 1);
            next.push(candidate.clone());
        }
        self.save(&next)?;
        *accounts = next;
        Ok(candidate.id)
    }

    async fn refresh_token_locked(
        &self,
        account: &Account,
    ) -> std::result::Result<Account, (bool, String)> {
        if account.refresh_token.is_empty() {
            return Err((true, "Kiro 授权已过期，请重新登录".into()));
        }
        let (url, body, ua) = if account.auth_method == "social" {
            let region = if valid_aws_region(&account.region) {
                account.region.as_str()
            } else {
                "us-east-1"
            };
            let base = self.auth_service_base(region).map_err(|e| (false, e))?;
            (
                format!("{base}/refreshToken"),
                json!({"refreshToken": account.refresh_token}),
                DESKTOP_UA.to_string(),
            )
        } else {
            let region = if valid_aws_region(&account.region) {
                account.region.as_str()
            } else {
                "us-east-1"
            };
            let base = self.oidc_base(region).map_err(|e| (false, e))?;
            (
                format!("{base}/token"),
                json!({
                    "clientId": account.client_id,
                    "clientSecret": account.client_secret,
                    "refreshToken": account.refresh_token,
                    "grantType": "refresh_token"
                }),
                self.ide_ua(),
            )
        };
        let url = self.assert_trusted_url(&url).map_err(|e| (false, e))?;
        let res = self
            .client
            .post(url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .header("User-Agent", ua)
            .json(&body)
            .send()
            .await
            .map_err(|_| (false, "刷新 Kiro 授权连接失败，请稍后重试".to_string()))?;
        let status = res.status().as_u16();
        let bytes = res
            .bytes()
            .await
            .map_err(|_| (false, "刷新 Kiro 授权响应中断".to_string()))?;
        if !(200..300).contains(&status) {
            let gone = matches!(status, 400 | 401 | 403);
            let msg = if gone {
                "Kiro 授权已过期或已撤销，请重新登录".into()
            } else {
                format!("刷新 Kiro 授权失败（HTTP {status}）")
            };
            return Err((gone, msg));
        }
        let data: Value = serde_json::from_slice(&bytes)
            .map_err(|_| (false, "刷新 Kiro 授权返回无效数据".to_string()))?;
        let access = data["accessToken"].as_str().unwrap_or("");
        if access.is_empty() {
            return Err((true, "Kiro 授权刷新未返回有效令牌，请重新登录".into()));
        }
        let expires_in = data["expiresIn"]
            .as_u64()
            .filter(|&n| n > 0)
            .unwrap_or(3600);
        let mut updated = account.clone();
        updated.access_token = access.to_string();
        if let Some(refresh) = data["refreshToken"].as_str().filter(|s| !s.is_empty()) {
            updated.refresh_token = refresh.to_string();
        }
        if let Some(arn) = data["profileArn"]
            .as_str()
            .map(clean_arn)
            .filter(|s| !s.is_empty())
        {
            let r = region_of(&arn, &updated.region);
            updated.profile_arn = arn.clone();
            updated.profiles.insert(r, arn);
        }
        updated.expires_at = now_secs() + expires_in;
        updated.signed_out = false;
        Ok(updated)
    }

    async fn ensure_auth(&self, id: &str, force_refresh: bool) -> Result<ActiveAuth> {
        let mut account = self
            .accounts
            .lock()
            .await
            .iter()
            .find(|a| a.id == id)
            .cloned()
            .ok_or("Kiro 账号不存在")?;
        if account.signed_out {
            return Err("Kiro 授权已退出，请重新登录".into());
        }
        let seen_token = account.access_token.clone();
        let needs_refresh = force_refresh
            || account.access_token.is_empty()
            || account.expires_at <= now_secs() + EARLY_REFRESH_SECS;

        if needs_refresh {
            let _guard = self.refresh_lock.lock().await;
            let current = self
                .accounts
                .lock()
                .await
                .iter()
                .find(|a| a.id == id)
                .cloned()
                .ok_or("Kiro 账号不存在")?;
            if current.signed_out {
                return Err("Kiro 授权已退出，请重新登录".into());
            }
            let already_fresh = !current.access_token.is_empty()
                && current.expires_at > now_secs() + EARLY_REFRESH_SECS
                && (!force_refresh || current.access_token != seen_token);
            if already_fresh {
                account = current;
            } else {
                match self.refresh_token_locked(&current).await {
                    Ok(updated) => {
                        let mut list = self.accounts.lock().await;
                        let mut next = list.clone();
                        if let Some(slot) = next.iter_mut().find(|a| a.id == id) {
                            *slot = updated.clone();
                        }
                        self.save(&next)?;
                        *list = next;
                        account = updated;
                    }
                    Err((gone, msg)) => {
                        if gone {
                            let mut list = self.accounts.lock().await;
                            let mut next = list.clone();
                            if let Some(slot) = next.iter_mut().find(|a| a.id == id) {
                                slot.signed_out = true;
                            }
                            let _ = self.save(&next);
                            *list = next;
                        }
                        return Err(msg);
                    }
                }
            }
        }

        // Probe credit regions if missing or marked for recheck.
        let now = now_ms();
        let should_probe = {
            let rt = self.runtime_state.lock().await;
            let st = rt.regions.get(id);
            let missing_region = account.two_regions()
                && CREDIT_REGIONS
                    .iter()
                    .any(|r| !account.profiles.contains_key(*r));
            let has_recheck = st.is_some_and(|s| !s.recheck.is_empty());
            let probed_long_ago = st.is_none_or(|s| now.saturating_sub(s.probed_at) > PROBE_MS);
            (account.profile_arn.is_empty() || missing_region || has_recheck) && probed_long_ago
        };

        if should_probe {
            let mut rt = self.runtime_state.lock().await;
            let st = rt.regions.entry(id.to_string()).or_default();
            st.probed_at = now;
            let recheck: HashSet<String> = std::mem::take(&mut st.recheck);
            drop(rt);
            if let Ok((found, detected_builder, answered)) = self
                .discover_profiles(
                    &account.access_token,
                    &account.auth_method,
                    is_builder_id(&account.login_provider),
                )
                .await
            {
                let mut changed = false;
                if detected_builder && !is_builder_id(&account.login_provider) {
                    account.login_provider = "BuilderId".into();
                    account.profile_arn = BUILDER_ID_PROFILE.into();
                    account.profiles.clear();
                    account
                        .profiles
                        .insert("us-east-1".into(), BUILDER_ID_PROFILE.into());
                    changed = true;
                } else {
                    for r in &recheck {
                        if answered.contains(r)
                            && !found.contains_key(r)
                            && account.profiles.remove(r).is_some()
                        {
                            changed = true;
                        }
                    }
                    for (r, arn) in found {
                        if account.profiles.get(&r) != Some(&arn) {
                            account.profiles.insert(r, arn);
                            changed = true;
                        }
                    }
                    if account.profile_arn.is_empty()
                        || !account.profiles.values().any(|v| v == &account.profile_arn)
                    {
                        let picked = CREDIT_REGIONS
                            .iter()
                            .find_map(|r| account.profiles.get(*r).cloned())
                            .or_else(|| account.profiles.values().next().cloned())
                            .unwrap_or_default();
                        if picked != account.profile_arn {
                            account.profile_arn = picked;
                            changed = true;
                        }
                    }
                }
                if changed {
                    let mut list = self.accounts.lock().await;
                    let mut next = list.clone();
                    if let Some(slot) = next.iter_mut().find(|a| a.id == id) {
                        slot.login_provider = account.login_provider.clone();
                        slot.profile_arn = account.profile_arn.clone();
                        slot.profiles = account.profiles.clone();
                    }
                    let _ = self.save(&next);
                    *list = next;
                }
            }
        }

        let (region, profile_arn) = if account.two_regions() && !account.profiles.is_empty() {
            let rt = self.runtime_state.lock().await;
            let st = rt.regions.get(id);
            let open: Vec<&str> = CREDIT_REGIONS
                .iter()
                .copied()
                .filter(|r| account.profiles.contains_key(*r))
                .collect();
            let taking: Vec<&str> = open
                .iter()
                .copied()
                .filter(|r| st.is_none_or(|s| s.refused.get(*r).copied().unwrap_or(0) <= now))
                .collect();
            let pool = if taking.is_empty() { &open } else { &taking };
            let live: Vec<&str> = pool
                .iter()
                .copied()
                .filter(|r| st.is_none_or(|s| s.spent.get(*r).copied().unwrap_or(0) <= now))
                .collect();
            let picked = live
                .iter()
                .copied()
                .find(|r| st.is_none_or(|s| !s.overage.contains(*r)))
                .or_else(|| live.first().copied())
                .or_else(|| pool.first().copied())
                .unwrap_or("us-east-1");
            let arn = account
                .profiles
                .get(picked)
                .cloned()
                .unwrap_or_else(|| account.profile_arn.clone());
            (picked.to_string(), arn)
        } else {
            (account.primary_region(), account.profile_arn.clone())
        };

        let idc = account.auth_method == "idc";
        let two_regions = account.two_regions();
        Ok(ActiveAuth {
            account_id: account.id,
            access_token: account.access_token,
            idc,
            two_regions,
            region,
            profile_arn,
            profiles: account.profiles,
            login_provider: account.login_provider,
        })
    }

    pub async fn credential(&self, id: &str) -> Result<String> {
        Ok(self.ensure_auth(id, false).await?.access_token)
    }

    pub async fn provider(&self, id: &str) -> Result<Provider> {
        let a = self
            .accounts
            .lock()
            .await
            .iter()
            .find(|a| a.id == id)
            .cloned()
            .ok_or("Kiro 账号不存在")?;
        let base_url = self.runtime_base(&a.primary_region())?;
        Ok(Provider {
            other: Default::default(),
            id: format!("subscription-{id}"),
            display_name: a.label,
            subscription_account_id: id.into(),
            account_label: a.email,
            codex_provider_id: "xwx_deck".into(),
            base_url,
            adapter: "anthropic-messages".into(),
            codex_api_format: "anthropic-messages".into(),
            provider_preset: "auto".into(),
            claude_models: json!({"fable":"","opus":"","sonnet":"","haiku":""}),
            ..Default::default()
        })
    }

    pub async fn rename(&self, id: &str, label: &str) -> Result<()> {
        let mut a = self.accounts.lock().await;
        let mut next = a.clone();
        next.iter_mut()
            .find(|a| a.id == id)
            .ok_or("Kiro 账号不存在")?
            .label = label.into();
        self.save(&next)?;
        *a = next;
        Ok(())
    }

    pub async fn sign_out(&self, id: &str) -> Result<Value> {
        let mut a = self.accounts.lock().await;
        let mut next = a.clone();
        let account = next
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or("Kiro 账号不存在")?;
        account.access_token.clear();
        account.refresh_token.clear();
        account.expires_at = 0;
        account.signed_out = true;
        self.save(&next)?;
        *a = next;
        let mut rt = self.runtime_state.lock().await;
        rt.features.remove(id);
        rt.natives.remove(id);
        rt.regions.remove(id);
        Ok(json!({
            "revoked": false,
            "warning": "已清除本机的此账号登录；远端授权未撤销。"
        }))
    }

    fn sdk_headers(
        &self,
        auth: &ActiveAuth,
        attempt: usize,
        max_tries: usize,
        invocation: &str,
    ) -> Vec<(&'static str, String)> {
        let app = kiro_protocol::ide_app_ua(&self.machine_id);
        let sdk = kiro_protocol::ide_sdk_ua(&self.machine_id);
        let mut h = vec![
            ("authorization", format!("Bearer {}", auth.access_token)),
            ("amz-sdk-invocation-id", invocation.to_string()),
            (
                "amz-sdk-request",
                format!("attempt={attempt}; max={max_tries}"),
            ),
            ("x-amz-user-agent", format!("aws-sdk-js/1.0.0 {app}")),
            ("user-agent", sdk),
            ("x-amzn-kiro-client-attribution", "kiro-ide".to_string()),
        ];
        if auth.idc {
            h.push(("tokentype", "SSO_OIDC".to_string()));
        }
        h
    }

    async fn fetch_models_raw(
        &self,
        auth: &ActiveAuth,
    ) -> std::result::Result<Value, (u16, String)> {
        let mut query = vec![("origin", "KIRO_CLI")];
        if !auth.profile_arn.is_empty() {
            query.push(("profileArn", auth.profile_arn.as_str()));
        }
        self.management_call(
            &auth.region,
            &auth.access_token,
            "List-Available-Models",
            &query,
            None,
        )
        .await
    }

    async fn record_natives(&self, account_id: &str, body: &Value) {
        let mut models = HashMap::new();
        let mut context_windows = HashMap::new();
        let mut record_model = |m: &Value| {
            let Some(id) = m["modelId"].as_str().filter(|s| !s.is_empty()) else {
                return;
            };
            if let Some(native) = kiro_protocol::native_of(&m["additionalModelRequestFieldsSchema"])
            {
                models.insert(id.to_string(), native);
            }
            if let Some(max_in) = m["tokenLimits"]["maxInputTokens"]
                .as_u64()
                .filter(|&n| n > 0)
            {
                context_windows.insert(id.to_string(), max_in);
            }
        };
        for m in body["models"].as_array().into_iter().flatten() {
            record_model(m);
        }
        if body["defaultModel"].is_object() {
            record_model(&body["defaultModel"]);
        }
        let mut rt = self.runtime_state.lock().await;
        rt.natives.insert(
            account_id.to_string(),
            NativeCatalogEntry {
                until_ms: now_ms() + CATALOG_TTL_MS,
                models,
                context_windows,
            },
        );
    }

    async fn mark_region_refused(&self, account_id: &str, region: &str) {
        let mut rt = self.runtime_state.lock().await;
        let st = rt.regions.entry(account_id.to_string()).or_default();
        st.refused.insert(region.to_string(), now_ms() + REFUSED_MS);
        st.recheck.insert(region.to_string());
        st.probed_at = 0;
    }

    async fn mark_region_spent(&self, account_id: &str, region: &str, until_ms: u64) {
        let mut rt = self.runtime_state.lock().await;
        let st = rt.regions.entry(account_id.to_string()).or_default();
        if until_ms == 0 {
            st.spent.remove(region);
        } else {
            let now = now_ms();
            let target = if until_ms > now {
                until_ms
            } else {
                now + SPENT_MS
            };
            st.spent.insert(region.to_string(), target);
        }
    }

    async fn mark_region_overage(&self, account_id: &str, region: &str, on: bool) {
        let mut rt = self.runtime_state.lock().await;
        let st = rt.regions.entry(account_id.to_string()).or_default();
        if on {
            st.overage.insert(region.to_string());
        } else {
            st.overage.remove(region);
        }
    }

    pub async fn catalog(&self, id: &str) -> Result<Value> {
        let mut auth = self.ensure_auth(id, false).await?;
        let first = self.fetch_models_raw(&auth).await;
        let data = match first {
            Ok(v) => v,
            Err((401 | 403, _)) => {
                auth = self.ensure_auth(id, true).await?;
                match self.fetch_models_raw(&auth).await {
                    Ok(v) => v,
                    Err((403, err_body)) if auth.two_regions => {
                        self.mark_region_refused(id, &auth.region).await;
                        let next = self.ensure_auth(id, false).await?;
                        if next.region == auth.region {
                            return Err(format!(
                                "读取 Kiro 模型目录失败（HTTP 403）：{}",
                                err_body.trim()
                            ));
                        }
                        self.fetch_models_raw(&next).await.map_err(|(s, e)| {
                            format!("读取 Kiro 模型目录失败（HTTP {s}）：{}", e.trim())
                        })?
                    }
                    Err((s, e)) => {
                        return Err(format!("读取 Kiro 模型目录失败（HTTP {s}）：{}", e.trim()));
                    }
                }
            }
            Err((s, e)) => {
                return Err(format!("读取 Kiro 模型目录失败（HTTP {s}）：{}", e.trim()));
            }
        };
        if data["models"].as_array().is_none_or(Vec::is_empty) {
            return Err("Kiro 未返回可用模型列表".into());
        }
        self.record_natives(id, &data).await;
        Ok(data)
    }

    pub async fn model_response(&self, id: &str) -> Result<reqwest::Response> {
        let catalog = self.catalog(id).await?;
        let rows = catalog["models"].as_array().ok_or("Kiro 模型目录无效")?;
        let default_id = catalog["defaultModel"]["modelId"].as_str().unwrap_or("");
        let mut models: Vec<Value> = Vec::new();
        for m in rows {
            let Some(model_id) = m["modelId"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let display = m["modelName"]
                .as_str()
                .filter(|s| !s.is_empty() && *s != model_id)
                .unwrap_or(if model_id == "auto" { "Auto" } else { model_id });
            let item = json!({
                "id": model_id,
                "object": "model",
                "owned_by": "kiro",
                "display_name": display
            });
            if model_id == default_id {
                models.insert(0, item);
            } else {
                models.push(item);
            }
        }
        Ok(reqwest::Response::from(
            axum::http::Response::builder()
                .status(200)
                .header("content-type", "application/json")
                .body(json!({"object":"list","data":models}).to_string())
                .map_err(err)?,
        ))
    }

    pub async fn usage(&self, id: &str) -> Result<(f64, u64, Value)> {
        let mut auth = self.ensure_auth(id, false).await?;
        let targets: Vec<(String, String)> = if auth.two_regions && !auth.profiles.is_empty() {
            CREDIT_REGIONS
                .iter()
                .filter_map(|r| {
                    auth.profiles
                        .get(*r)
                        .map(|arn| ((*r).to_string(), arn.clone()))
                })
                .collect()
        } else {
            vec![(auth.region.clone(), auth.profile_arn.clone())]
        };

        let mut reads: Vec<(String, Value)> = Vec::new();
        let mut refreshed = false;
        let mut last_err = None;
        for (region, profile_arn) in targets {
            let mut res = self
                .management_call(
                    &region,
                    &auth.access_token,
                    "Get-Usage-Limits",
                    &[
                        ("origin", "KIRO_CLI"),
                        ("profileArn", profile_arn.as_str()),
                        ("resourceType", "CREDIT"),
                        ("isEmailRequired", "true"),
                    ],
                    None,
                )
                .await;
            if let Err((401 | 403, _)) = &res {
                if !refreshed {
                    refreshed = true;
                    match self.ensure_auth(id, true).await {
                        Ok(next) => {
                            auth = next;
                            res = self
                                .management_call(
                                    &region,
                                    &auth.access_token,
                                    "Get-Usage-Limits",
                                    &[
                                        ("origin", "KIRO_CLI"),
                                        ("profileArn", profile_arn.as_str()),
                                        ("resourceType", "CREDIT"),
                                        ("isEmailRequired", "true"),
                                    ],
                                    None,
                                )
                                .await;
                        }
                        Err(refresh_err) => {
                            return Err(refresh_err);
                        }
                    }
                }
            }
            match res {
                Ok(data) => reads.push((region, data)),
                Err((s, e)) => {
                    if s == 403 && auth.two_regions {
                        self.mark_region_refused(id, &region).await;
                    }
                    last_err = Some(format!("读取 Kiro 额度失败（HTTP {s}）：{}", e.trim()));
                }
            }
        }
        if reads.is_empty() {
            return Err(last_err.unwrap_or_else(|| "读取 Kiro 额度失败".into()));
        }

        // Update cached email / plan if Kiro returned newer values.
        if let Some((_, first)) = reads.first() {
            let email = first["userInfo"]["email"].as_str().unwrap_or("").trim();
            let plan = plan_name(
                first["subscriptionInfo"]["subscriptionTitle"]
                    .as_str()
                    .unwrap_or(""),
            );
            if !email.is_empty() || !plan.is_empty() {
                let mut list = self.accounts.lock().await;
                let mut next = list.clone();
                if let Some(slot) = next.iter_mut().find(|a| a.id == id) {
                    let mut dirty = false;
                    if !email.is_empty() && slot.email != email {
                        slot.email = email.to_string();
                        dirty = true;
                    }
                    if !plan.is_empty() && slot.plan != plan {
                        slot.plan = plan;
                        dirty = true;
                    }
                    if dirty {
                        let _ = self.save(&next);
                        *list = next;
                    }
                }
            }
        }

        let summary = parse_usage_summary(&reads, now_secs());
        for region_info in &summary.region_states {
            if region_info.full {
                self.mark_region_spent(id, &region_info.region, region_info.resets_at * 1000)
                    .await;
            } else {
                self.mark_region_spent(id, &region_info.region, 0).await;
            }
            self.mark_region_overage(id, &region_info.region, region_info.in_overage)
                .await;
        }
        let Some(remaining) = summary.remaining_percent else {
            return Err("官方返回中没有可确认的 Kiro 额度信息".into());
        };
        Ok((remaining, summary.resets_at, summary.details))
    }

    async fn is_create_response(&self, auth: &ActiveAuth) -> bool {
        let now = now_ms();
        {
            let rt = self.runtime_state.lock().await;
            if let Some(entry) = rt.features.get(&auth.account_id) {
                if entry.token == auth.access_token
                    && entry.profile == auth.profile_arn
                    && now < entry.until_ms
                {
                    return entry.create_response;
                }
            }
        }
        let fetched = async {
            let base = self.runtime_base(&auth.region)?;
            let mut url =
                reqwest::Url::parse(&format!("{base}/featureConfiguration")).map_err(err)?;
            url.query_pairs_mut().extend_pairs([
                ("origin", "AI_EDITOR"),
                ("version", kiro_protocol::IDE_VERSION),
            ]);
            let inv = kiro_protocol::uuid()?;
            let mut req = self
                .client
                .get(url)
                .header("Accept", "application/json")
                .timeout(Duration::from_secs(FEATURE_TIMEOUT_SECS));
            for (k, v) in self.sdk_headers(auth, 1, 1, &inv) {
                req = req.header(k, v);
            }
            if !auth.profile_arn.is_empty() {
                req = req.header("x-amzn-kiro-profile-arn", &auth.profile_arn);
            }
            let res = req.send().await.map_err(err)?;
            if !res.status().is_success() {
                return Err(format!(
                    "featureConfiguration HTTP {}",
                    res.status().as_u16()
                ));
            }
            let val: Value = res.json().await.map_err(err)?;
            let key = kiro_protocol::feature_key("create_response_api");
            Ok::<bool, String>(val["configuration"][key].as_str() == Some("create_response"))
        }
        .await;

        let mut rt = self.runtime_state.lock().await;
        match fetched {
            Ok(cr) => {
                rt.features.insert(
                    auth.account_id.clone(),
                    FeatureEntry {
                        token: auth.access_token.clone(),
                        profile: auth.profile_arn.clone(),
                        until_ms: now + FEATURE_TTL_MS,
                        create_response: cr,
                    },
                );
                cr
            }
            Err(_) => {
                let prev = rt
                    .features
                    .get(&auth.account_id)
                    .filter(|e| e.token == auth.access_token && e.profile == auth.profile_arn)
                    .map(|e| e.create_response)
                    .unwrap_or(false);
                rt.features.insert(
                    auth.account_id.clone(),
                    FeatureEntry {
                        token: auth.access_token.clone(),
                        profile: auth.profile_arn.clone(),
                        until_ms: now + FEATURE_RETRY_MS,
                        create_response: prev,
                    },
                );
                prev
            }
        }
    }

    async fn model_meta_for(
        &self,
        id: &str,
        model: &str,
    ) -> (Option<kiro_protocol::NativeReasoning>, Option<u64>) {
        let now = now_ms();
        let cached = {
            let rt = self.runtime_state.lock().await;
            rt.natives.get(id).filter(|e| e.until_ms > now).map(|e| {
                (
                    e.models.get(model).cloned(),
                    e.context_windows.get(model).copied(),
                )
            })
        };
        if let Some(found) = cached {
            return found;
        }
        let _ = self.catalog(id).await;
        let rt = self.runtime_state.lock().await;
        rt.natives
            .get(id)
            .map(|e| {
                (
                    e.models.get(model).cloned(),
                    e.context_windows.get(model).copied(),
                )
            })
            .unwrap_or((None, None))
    }

    fn reasoning_scope(auth: &ActiveAuth, model: &str) -> String {
        let input = json!([
            auth.account_id,
            auth.login_provider.to_ascii_lowercase(),
            auth.profile_arn,
            auth.region,
            model
        ])
        .to_string();
        kiro_protocol::sha256_hex(input.as_bytes())[..32].to_string()
    }

    async fn send_once(
        &self,
        auth: &ActiveAuth,
        gar: &Value,
        cr: bool,
        attempt: usize,
        invocation: &str,
        cancel: &mut tokio::sync::watch::Receiver<bool>,
    ) -> Result<(reqwest::Response, kiro_protocol::KiroWire)> {
        let base = self.runtime_base(&auth.region)?;
        let (url, body_val, transport, req) = if cr {
            let payload = kiro_protocol::build_responses_request(gar);
            let url = format!("{base}/v1/responses");
            let mut req = self
                .stream_client
                .post(&url)
                .header("Content-Type", "application/json")
                .header("Authorization", format!("Bearer {}", auth.access_token))
                .header("x-amzn-kiro-origin", "AI_EDITOR")
                .header("x-amzn-codewhisperer-optout", "true")
                .header("User-Agent", kiro_protocol::ide_app_ua(&self.machine_id))
                .header(
                    "x-amzn-kiro-attempt",
                    format!("{attempt};max={}", kiro_protocol::TRIES),
                )
                .body(payload.to_string());
            if !auth.profile_arn.is_empty() {
                req = req.header("x-amzn-kiro-profile", &auth.profile_arn);
            }
            if auth.idc {
                req = req.header("TokenType", "SSO_OIDC");
            }
            (url, payload, "kiro-create-response", req)
        } else {
            let url = format!("{base}/generateAssistantResponse");
            let mut req = self
                .stream_client
                .post(&url)
                .header("Content-Type", "application/json")
                .header("Accept", "application/vnd.amazon.eventstream")
                .header(
                    "x-amzn-kiro-attempt",
                    format!("{attempt};max={}", kiro_protocol::TRIES),
                )
                .header("x-amzn-codewhisperer-optout", "true")
                .header("x-amzn-kiro-agent-mode", "vibe")
                .body(gar.to_string());
            for (k, v) in self.sdk_headers(auth, attempt, kiro_protocol::TRIES, invocation) {
                req = req.header(k, v);
            }
            (url, gar.clone(), "kiro-event-stream", req)
        };
        let wire = kiro_protocol::KiroWire {
            url,
            base,
            transport,
            request: body_val,
        };
        let res = tokio::select! {
            biased;
            _ = cancel.changed() => return Err("请求已取消".into()),
            sent = req.send() => sent.map_err(|e| format!("Kiro 连接失败：{e}"))?,
        };
        Ok((res, wire))
    }

    async fn paced_send(
        &self,
        auth: &ActiveAuth,
        gar: &Value,
        cr: bool,
        cancel: &mut tokio::sync::watch::Receiver<bool>,
    ) -> Result<(
        std::result::Result<reqwest::Response, (u16, String, Option<u64>)>,
        kiro_protocol::KiroWire,
    )> {
        let invocation = kiro_protocol::uuid()?;
        for attempt in 1..=kiro_protocol::TRIES {
            let (res, wire) = self
                .send_once(auth, gar, cr, attempt, &invocation, cancel)
                .await?;
            let status = res.status().as_u16();
            if (200..300).contains(&status) {
                return Ok((Ok(res), wire));
            }
            let headers = res.headers().clone();
            let raw_bytes = res.bytes().await.unwrap_or_default();
            let raw_str = String::from_utf8_lossy(&raw_bytes[..raw_bytes.len().min(1024 * 1024)])
                .into_owned();
            let body = if cr {
                kiro_protocol::normalize_cr_error(status, &raw_str)
            } else {
                raw_str
            };
            let wait = kiro_protocol::retry_after_ms(&headers, &body);
            if status == 429 && attempt < kiro_protocol::TRIES && kiro_protocol::is_throttle(&body)
            {
                if wait.is_some_and(|ms| ms > PACE_MAX_MS) {
                    return Ok((Err((status, body, wait)), wire));
                }
                let delay = if self.test {
                    20
                } else {
                    wait.unwrap_or_else(|| {
                        (PACE_BASE_MS * (1u64 << (attempt - 1))).min(PACE_MAX_MS)
                    })
                };
                tokio::select! {
                    biased;
                    _ = cancel.changed() => return Err("请求已取消".into()),
                    _ = tokio::time::sleep(Duration::from_millis(delay)) => {}
                }
                continue;
            }
            return Ok((Err((status, body, wait)), wire));
        }
        Err("Kiro 请求重试次数已用尽".into())
    }

    async fn dispatch_attempt(
        &self,
        auth: &ActiveAuth,
        body: &Value,
        model: &str,
        native: Option<&kiro_protocol::NativeReasoning>,
        session: Option<&str>,
        cancel: &mut tokio::sync::watch::Receiver<bool>,
    ) -> Result<(
        std::result::Result<reqwest::Response, (u16, String, Option<u64>)>,
        kiro_protocol::KiroWire,
        bool,
        String,
    )> {
        let scope = Self::reasoning_scope(auth, model);
        let gar = kiro_protocol::build_gar_request(
            body,
            model,
            &auth.profile_arn,
            &scope,
            native,
            session,
        )?;
        let cr = self.is_create_response(auth).await;
        let (outcome, wire) = self.paced_send(auth, &gar, cr, cancel).await?;
        Ok((outcome, wire, cr, scope))
    }

    pub async fn response(
        &self,
        id: &str,
        body: &Value,
        session: &str,
        mut cancel: tokio::sync::watch::Receiver<bool>,
    ) -> Result<reqwest::Response> {
        let mut auth = self.ensure_auth(id, false).await?;
        let model = body["model"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("auto")
            .to_string();
        let budget = kiro_protocol::thinking_budget(body, &model);
        let names = kiro_protocol::tool_name_map(body);
        let (native, context_window) = self.model_meta_for(id, &model).await;
        let session_opt = (!session.is_empty()).then_some(session);

        let (mut outcome, mut wire, mut cr, mut scope) = self
            .dispatch_attempt(
                &auth,
                body,
                &model,
                native.as_ref(),
                session_opt,
                &mut cancel,
            )
            .await?;

        // 403 → refresh once and retry.
        if matches!(&outcome, Err((403, _, _))) {
            auth = self.ensure_auth(id, true).await?;
            let retry = self
                .dispatch_attempt(
                    &auth,
                    body,
                    &model,
                    native.as_ref(),
                    session_opt,
                    &mut cancel,
                )
                .await?;
            outcome = retry.0;
            wire = retry.1;
            cr = retry.2;
            scope = retry.3;
        }

        // Still 403 in an IdC dual-region account → refuse this region and try the other.
        if matches!(&outcome, Err((403, _, _))) && auth.two_regions {
            let prev_region = auth.region.clone();
            self.mark_region_refused(id, &prev_region).await;
            if let Ok(next) = self.ensure_auth(id, false).await {
                if next.region != prev_region {
                    auth = next;
                    let retry = self
                        .dispatch_attempt(
                            &auth,
                            body,
                            &model,
                            native.as_ref(),
                            session_opt,
                            &mut cancel,
                        )
                        .await?;
                    outcome = retry.0;
                    wire = retry.1;
                    cr = retry.2;
                    scope = retry.3;
                }
            }
        }

        // Usage limit reached → fail over across enabled IdC credit regions.
        let mut tried_regions = HashSet::new();
        while let Err((status, ref err_body, _)) = outcome {
            if !auth.two_regions || !kiro_protocol::is_used_up(err_body) {
                break;
            }
            let _ = status;
            tried_regions.insert(auth.region.clone());
            self.mark_region_spent(id, &auth.region, now_ms() + SPENT_MS)
                .await;
            let Ok(next) = self.ensure_auth(id, false).await else {
                break;
            };
            if tried_regions.contains(&next.region) {
                break;
            }
            auth = next;
            let retry = self
                .dispatch_attempt(
                    &auth,
                    body,
                    &model,
                    native.as_ref(),
                    session_opt,
                    &mut cancel,
                )
                .await?;
            outcome = retry.0;
            wire = retry.1;
            cr = retry.2;
            scope = retry.3;
        }

        match outcome {
            Ok(upstream) => {
                kiro_protocol::translate_stream(
                    upstream,
                    kiro_protocol::TranslateContext {
                        is_create_response: cr,
                        model,
                        context_window,
                        budget,
                        scope,
                        names,
                        wire,
                    },
                    cancel,
                )
                .await
            }
            Err((status, err_body, wait_ms)) => {
                let (mapped_status, mapped_msg, extra_wait) =
                    kiro_protocol::map_error(status, &err_body);
                let mut resp = kiro_protocol::error_response(
                    mapped_status,
                    &mapped_msg,
                    wait_ms.or(extra_wait),
                )?;
                resp.extensions_mut().insert(wire);
                Ok(resp)
            }
        }
    }
}

struct RegionUsageState {
    region: String,
    full: bool,
    in_overage: bool,
    resets_at: u64,
}

struct UsageSummary {
    remaining_percent: Option<f64>,
    resets_at: u64,
    details: Value,
    region_states: Vec<RegionUsageState>,
}

fn num(v: &Value) -> f64 {
    v.as_f64().filter(|n| n.is_finite()).unwrap_or(0.0)
}

fn parse_reset_secs(v: &Value) -> u64 {
    v.as_u64()
        .or_else(|| v.as_f64().filter(|n| *n > 0.0).map(|n| n.trunc() as u64))
        .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
        .or_else(|| {
            v.as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|t| t.timestamp().max(0) as u64)
        })
        .unwrap_or(0)
}

fn overage_enabled(data: &Value) -> bool {
    data["overageConfiguration"]["overageStatus"]
        .as_str()
        .is_some_and(|s| s.eq_ignore_ascii_case("ENABLED"))
        || data["overageConfiguration"]["overageEnabled"].as_bool() == Some(true)
}

fn parse_usage_summary(reads: &[(String, Value)], now_secs: u64) -> UsageSummary {
    let mut windows: Vec<Value> = Vec::new();
    let mut region_states: Vec<RegionUsageState> = Vec::new();
    let mut total_stop_used = 0.0f64;
    let mut total_stop_limit = 0.0f64;
    let mut total_plan_used = 0.0f64;
    let mut total_plan_limit = 0.0f64;
    let mut any_overage = false;
    let mut all_overage = true;
    let mut total_over_used = 0.0f64;
    let mut total_over_limit = 0.0f64;
    let mut bonus_left = 0.0f64;
    let mut bonus_limit = 0.0f64;
    let mut earliest_reset = 0u64;
    let mut plan_title = String::new();

    for (region, data) in reads {
        if plan_title.is_empty() {
            plan_title = plan_name(
                data["subscriptionInfo"]["subscriptionTitle"]
                    .as_str()
                    .unwrap_or(""),
            );
        }
        let overage = overage_enabled(data);
        let mut reg_stop_used = 0.0;
        let mut reg_stop_limit = 0.0;
        let mut reg_plan_used = 0.0;
        let mut reg_plan_limit = 0.0;
        let mut reg_has_overage = false;
        let mut reg_reset = parse_reset_secs(&data["nextDateReset"]);

        for u in data["usageBreakdownList"].as_array().into_iter().flatten() {
            let item_reset = parse_reset_secs(&u["nextDateReset"]).max(reg_reset);
            if item_reset > 0 {
                reg_reset = item_reset;
            }
            if let Some(trial) = u.get("freeTrialInfo").filter(|t| {
                t["freeTrialStatus"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("ACTIVE"))
            }) {
                let t_limit = num(&trial["usageLimitWithPrecision"]);
                if t_limit > 0.0 {
                    let t_used = num(&trial["currentUsageWithPrecision"]);
                    let rem = ((1.0 - t_used / t_limit).clamp(0.0, 1.0)) * 100.0;
                    let reset = parse_reset_secs(&trial["freeTrialExpiry"]);
                    windows.push(json!({
                        "limitId": format!("kiro-trial-{region}"),
                        "limitName": format!("Free Trial ({region})"),
                        "window": "trial",
                        "region": region,
                        "used": t_used,
                        "limit": t_limit,
                        "usedPercent": 100.0 - rem,
                        "remainingPercent": rem,
                        "resetsAt": if reset > 0 { json!(reset) } else { Value::Null },
                        "windowSeconds": Value::Null
                    }));
                }
            }
            for b in u["bonuses"].as_array().into_iter().flatten() {
                let status = b["status"].as_str().unwrap_or("").to_ascii_uppercase();
                let limit = num(&b["usageLimit"]);
                let used = num(&b["currentUsage"]);
                let expires = parse_reset_secs(&b["expiresAt"]);
                if status.is_empty()
                    || matches!(
                        status.as_str(),
                        "EXPIRED" | "REVOKED" | "CANCELLED" | "CANCELED"
                    )
                    || limit <= 0.0
                    || (expires > 0 && expires <= now_secs)
                {
                    continue;
                }
                let left = (limit - used).max(0.0);
                if status == "ACTIVE" && left > 0.0 {
                    bonus_left += left;
                    bonus_limit += limit;
                }
                let rem = ((left / limit).clamp(0.0, 1.0)) * 100.0;
                windows.push(json!({
                    "limitId": format!("kiro-bonus-{region}"),
                    "limitName": b["displayName"].as_str().unwrap_or("Bonus Credits"),
                    "window": "bonus",
                    "region": region,
                    "used": used,
                    "limit": limit,
                    "usedPercent": 100.0 - rem,
                    "remainingPercent": rem,
                    "resetsAt": if expires > 0 { json!(expires) } else { Value::Null },
                    "windowSeconds": Value::Null
                }));
            }

            let used = num(&u["currentUsageWithPrecision"]);
            let limit = num(&u["usageLimitWithPrecision"]);
            let cap = if overage {
                let c = num(&u["overageCapWithPrecision"]);
                if c > 0.0 {
                    c
                } else {
                    num(&u["overageCap"])
                }
            } else {
                0.0
            };
            let reset_val = if item_reset > 0 {
                json!(item_reset)
            } else {
                Value::Null
            };
            let multi = reads.len() > 1;
            if cap > 0.0 {
                reg_has_overage = true;
                let over_used = u["currentOveragesWithPrecision"]
                    .as_f64()
                    .or_else(|| u["currentOverages"].as_f64())
                    .filter(|n| n.is_finite())
                    .unwrap_or_else(|| (used - limit).max(0.0));
                let in_plan = used.min(limit);
                reg_plan_used += in_plan;
                reg_plan_limit += limit;
                reg_stop_used += over_used;
                reg_stop_limit += cap;
                let plan_rem = if limit > 0.0 {
                    ((1.0 - in_plan / limit).clamp(0.0, 1.0)) * 100.0
                } else {
                    0.0
                };
                let over_rem = ((1.0 - over_used / cap).clamp(0.0, 1.0)) * 100.0;
                let base_name = u["displayNamePlural"]
                    .as_str()
                    .or_else(|| u["displayName"].as_str())
                    .unwrap_or("Credits");
                windows.push(json!({
                    "limitId": format!("kiro-plan-{region}"),
                    "limitName": if multi { format!("{base_name} ({region})") } else { base_name.to_string() },
                    "window": "monthly",
                    "region": region,
                    "used": in_plan,
                    "limit": limit,
                    "usedPercent": 100.0 - plan_rem,
                    "remainingPercent": plan_rem,
                    "resetsAt": reset_val,
                    "windowSeconds": 30 * 86400
                }));
                windows.push(json!({
                    "limitId": format!("kiro-overage-{region}"),
                    "limitName": if multi { format!("Overage ({region})") } else { "Overage".to_string() },
                    "window": "overage",
                    "region": region,
                    "used": over_used,
                    "limit": cap,
                    "usedPercent": 100.0 - over_rem,
                    "remainingPercent": over_rem,
                    "resetsAt": reset_val,
                    "windowSeconds": 30 * 86400
                }));
            } else if limit > 0.0 {
                reg_plan_used += used;
                reg_plan_limit += limit;
                reg_stop_used += used;
                reg_stop_limit += limit;
                let rem = ((1.0 - used / limit).clamp(0.0, 1.0)) * 100.0;
                let base_name = u["displayNamePlural"]
                    .as_str()
                    .or_else(|| u["displayName"].as_str())
                    .unwrap_or("Credits");
                windows.push(json!({
                    "limitId": format!("kiro-plan-{region}"),
                    "limitName": if multi { format!("{base_name} ({region})") } else { base_name.to_string() },
                    "window": if multi { "monthly" } else { "summary" },
                    "region": region,
                    "used": used,
                    "limit": limit,
                    "usedPercent": 100.0 - rem,
                    "remainingPercent": rem,
                    "resetsAt": reset_val,
                    "windowSeconds": if multi { json!(30 * 86400) } else { Value::Null }
                }));
            }
        }

        if reg_stop_limit > 0.0 {
            any_overage |= reg_has_overage;
            all_overage &= reg_has_overage;
            total_plan_used += reg_plan_used;
            total_plan_limit += reg_plan_limit;
            total_stop_used += reg_stop_used;
            total_stop_limit += reg_stop_limit;
            if reg_has_overage {
                total_over_used += reg_stop_used;
                total_over_limit += reg_stop_limit;
            }
            if reg_reset > 0 && (earliest_reset == 0 || reg_reset < earliest_reset) {
                earliest_reset = reg_reset;
            }
            region_states.push(RegionUsageState {
                region: region.clone(),
                full: reg_stop_used >= reg_stop_limit,
                in_overage: reg_has_overage
                    && reg_plan_limit > 0.0
                    && reg_plan_used >= reg_plan_limit,
                resets_at: reg_reset,
            });
        }
    }

    let (eff_used, eff_limit) = if any_overage && !all_overage {
        (
            total_plan_used + total_over_used,
            total_plan_limit + total_over_limit,
        )
    } else {
        (total_stop_used, total_stop_limit)
    };

    let remaining_percent = if eff_limit > 0.0 {
        let base_left = ((1.0 - eff_used / eff_limit).clamp(0.0, 1.0)) * 100.0;
        if base_left <= 0.0 && bonus_left > 0.0 && bonus_limit > 0.0 {
            Some(((bonus_left / bonus_limit).clamp(0.0, 1.0)) * 100.0)
        } else {
            Some(base_left)
        }
    } else if bonus_limit > 0.0 {
        Some(((bonus_left / bonus_limit).clamp(0.0, 1.0)) * 100.0)
    } else {
        None
    };

    UsageSummary {
        remaining_percent,
        resets_at: earliest_reset,
        details: json!({
            "source": "kiro-usage-limits",
            "httpStatus": 200,
            "plan": plan_title,
            "planType": plan_title,
            "windows": windows
        }),
        region_states,
    }
}

async fn kiro_callback(
    State((engine, flow_id)): State<(KiroAccounts, String)>,
    request: Request,
) -> axum::response::Response {
    let pathname = request.uri().path().to_string();
    let query = request.uri().query().unwrap_or("");
    if query.len() > 16384 {
        return (
            StatusCode::BAD_REQUEST,
            html_page(false, "登录回调过长", "请回到 XwX Deck 重试。"),
        )
            .into_response();
    }
    let Ok(parsed_url) = reqwest::Url::parse(&format!("http://127.0.0.1/?{query}")) else {
        return (
            StatusCode::BAD_REQUEST,
            html_page(false, "无效登录回调", "请回到 XwX Deck 重试。"),
        )
            .into_response();
    };
    let mut q: HashMap<String, String> = HashMap::new();
    for (k, v) in parsed_url.query_pairs() {
        q.insert(k.into_owned(), v.into_owned());
    }
    let got_state = q.get("state").map(String::as_str).unwrap_or("");

    enum Action {
        Reject(StatusCode, &'static str, &'static str),
        RedirectTo(String),
        Fail(String),
        ExchangeAws(AwsFlow, String, Option<Account>),
        ExchangeSocial {
            opt: String,
            code: String,
            verifier: String,
            redirect_uri: String,
            old_account: Option<Account>,
        },
        StartAws {
            opt: String,
            issuer: String,
            region: String,
            aws_redirect: String,
            portal_key: String,
        },
    }

    let action = {
        let mut guard = engine.flow.lock().await;
        let Some(f) = guard.as_mut().filter(|f| f.id == flow_id) else {
            return (
                StatusCode::NOT_FOUND,
                html_page(false, "登录已结束", "请回到 XwX Deck 重新发起登录。"),
            )
                .into_response();
        };
        if f.stage == "over"
            || f.status == "cancelled"
            || f.status == "complete"
            || f.status == "failed"
        {
            Action::Reject(
                StatusCode::NOT_FOUND,
                "登录已结束",
                "请回到 XwX Deck 重新发起登录。",
            )
        } else {
            let from_portal = !f.portal_state.is_empty() && got_state == f.portal_state;
            let from_aws = f.stage == "aws" && f.aws.as_ref().is_some_and(|a| a.state == got_state);
            if !from_portal && !from_aws {
                Action::Reject(
                    StatusCode::NOT_FOUND,
                    "登录回调不匹配",
                    "此链接不属于当前登录流程，请回到 XwX Deck 重试。",
                )
            } else if f.busy {
                Action::Reject(
                    StatusCode::CONFLICT,
                    "正在完成登录",
                    "当前登录已在处理中，请稍候返回 XwX Deck。",
                )
            } else if let Some(err_code) = q.get("error").filter(|s| !s.is_empty()) {
                let desc = q
                    .get("error_description")
                    .filter(|s| !s.is_empty())
                    .unwrap_or(err_code)
                    .clone();
                f.stage = "over".into();
                f.status = "failed".into();
                f.error = desc.clone();
                let _ = f.cancel.send(true);
                Action::Fail(desc)
            } else if from_aws {
                if pathname != "/oauth/callback" {
                    Action::Reject(
                        StatusCode::NOT_FOUND,
                        "回调路径无效",
                        "请回到 XwX Deck 重试。",
                    )
                } else if let Some(code) = q.get("code").filter(|s| !s.is_empty()).cloned() {
                    f.busy = true;
                    f.status = "exchanging".into();
                    Action::ExchangeAws(f.aws.clone().unwrap(), code, f.old_account.clone())
                } else {
                    f.stage = "over".into();
                    f.status = "failed".into();
                    f.error = "AWS 登录回调缺少授权码".into();
                    let _ = f.cancel.send(true);
                    Action::Fail(f.error.clone())
                }
            } else {
                let opt = q.get("login_option").map(String::as_str).unwrap_or("");
                let issuer = q.get("issuer_url").map(String::as_str).unwrap_or("");
                let idc_region = q.get("idc_region").map(String::as_str).unwrap_or("");
                let portal_key = format!("{opt}|{issuer}|{idc_region}");
                if f.stage == "aws" {
                    if let Some(aws) = f.aws.as_ref().filter(|a| a.portal_key == portal_key) {
                        Action::RedirectTo(aws.authorize_url.clone())
                    } else if [
                        "google",
                        "github",
                        "builderid",
                        "awsidc",
                        "internal",
                        "external_idp",
                    ]
                    .contains(&opt)
                    {
                        f.stage = "portal".into();
                        f.aws = None;
                        Action::Reject(StatusCode::BAD_REQUEST, "登录方式已变更", "请刷新后重试。")
                    } else {
                        Action::Reject(
                            StatusCode::NOT_FOUND,
                            "登录回调不匹配",
                            "请回到 XwX Deck 重试。",
                        )
                    }
                } else if opt == "google" || opt == "github" {
                    if let Some(code) = q.get("code").filter(|s| !s.is_empty()).cloned() {
                        f.busy = true;
                        f.status = "exchanging".into();
                        Action::ExchangeSocial {
                            opt: opt.to_string(),
                            code,
                            verifier: f.portal_verifier.clone(),
                            redirect_uri: format!(
                                "{}{pathname}?login_option={opt}",
                                f.portal_redirect
                            ),
                            old_account: f.old_account.clone(),
                        }
                    } else {
                        f.stage = "over".into();
                        f.status = "failed".into();
                        f.error = "Kiro 登录回调缺少授权码".into();
                        let _ = f.cancel.send(true);
                        Action::Fail(f.error.clone())
                    }
                } else if matches!(opt, "builderid" | "awsidc" | "internal") {
                    if !valid_https_url(issuer) || !valid_aws_region(idc_region) {
                        f.stage = "over".into();
                        f.status = "failed".into();
                        f.error = "Kiro 返回了无效的 AWS 登录地址或区域".into();
                        let _ = f.cancel.send(true);
                        Action::Fail(f.error.clone())
                    } else {
                        f.busy = true;
                        Action::StartAws {
                            opt: opt.to_string(),
                            issuer: issuer.to_string(),
                            region: idc_region.to_string(),
                            aws_redirect: f.aws_redirect.clone(),
                            portal_key,
                        }
                    }
                } else {
                    f.stage = "over".into();
                    f.status = "failed".into();
                    f.error = format!("暂不支持此 Kiro 登录方式（{opt}）");
                    let _ = f.cancel.send(true);
                    Action::Fail(f.error.clone())
                }
            }
        }
    };

    match action {
        Action::Reject(status, title, body) => {
            (status, html_page(false, title, body)).into_response()
        }
        Action::RedirectTo(target) => Redirect::temporary(&target).into_response(),
        Action::Fail(msg) => (StatusCode::OK, html_page(false, "登录未完成", &msg)).into_response(),
        Action::StartAws {
            opt,
            issuer,
            region,
            aws_redirect,
            portal_key,
        } => match engine
            .register_aws_flow(&opt, &issuer, &region, &aws_redirect, portal_key)
            .await
        {
            Ok(aws) => {
                let target = aws.authorize_url.clone();
                let mut guard = engine.flow.lock().await;
                if let Some(f) = guard
                    .as_mut()
                    .filter(|f| f.id == flow_id && f.stage != "over")
                {
                    f.aws = Some(aws);
                    f.stage = "aws".into();
                    f.busy = false;
                } else {
                    return (
                        StatusCode::NOT_FOUND,
                        html_page(false, "登录已取消", "请回到 XwX Deck 重新发起登录。"),
                    )
                        .into_response();
                }
                Redirect::temporary(&target).into_response()
            }
            Err(e) => {
                let mut guard = engine.flow.lock().await;
                if let Some(f) = guard.as_mut().filter(|f| f.id == flow_id) {
                    f.stage = "over".into();
                    f.status = "failed".into();
                    f.busy = false;
                    f.error = e.clone();
                    let _ = f.cancel.send(true);
                }
                (StatusCode::OK, html_page(false, "登录未完成", &e)).into_response()
            }
        },
        Action::ExchangeAws(aws, code, old_account) => {
            let result = async {
                let oidc = engine.oidc_base(&aws.region)?;
                let t = engine
                    .sign_in_post(
                        &format!("{oidc}/token"),
                        &json!({
                            "clientId": aws.client_id,
                            "clientSecret": aws.client_secret,
                            "grantType": "authorization_code",
                            "redirectUri": aws.redirect,
                            "code": code,
                            "codeVerifier": aws.verifier
                        }),
                    )
                    .await?;
                let access = t["accessToken"].as_str().unwrap_or("");
                if access.is_empty() {
                    return Err("AWS 未返回访问令牌".into());
                }
                let expires_in = t["expiresIn"].as_u64().filter(|&n| n > 0).unwrap_or(3600);
                let candidate = Account {
                    id: String::new(),
                    label: String::new(),
                    email: String::new(),
                    login_provider: aws.login_provider,
                    auth_method: "idc".into(),
                    start_url: aws.start_url,
                    region: aws.region,
                    profile_arn: String::new(),
                    profiles: BTreeMap::new(),
                    client_id: aws.client_id,
                    client_secret: aws.client_secret,
                    access_token: access.to_string(),
                    refresh_token: t["refreshToken"].as_str().unwrap_or("").to_string(),
                    expires_at: now_secs() + expires_in,
                    plan: String::new(),
                    signed_out: false,
                };
                engine
                    .finish_account(&flow_id, old_account, candidate)
                    .await
            }
            .await;
            finalize_callback(&engine, &flow_id, result).await
        }
        Action::ExchangeSocial {
            opt,
            code,
            verifier,
            redirect_uri,
            old_account,
        } => {
            let result = async {
                let auth_base = engine.auth_service_base("us-east-1")?;
                let t = engine
                    .sign_in_post(
                        &format!("{auth_base}/oauth/token"),
                        &json!({
                            "code": code,
                            "code_verifier": verifier,
                            "redirect_uri": redirect_uri
                        }),
                    )
                    .await?;
                let access = t["accessToken"].as_str().unwrap_or("");
                if access.is_empty() {
                    return Err("Kiro 未返回访问令牌".into());
                }
                let expires_in = t["expiresIn"].as_u64().filter(|&n| n > 0).unwrap_or(3600);
                let candidate = Account {
                    id: String::new(),
                    label: String::new(),
                    email: String::new(),
                    login_provider: if opt == "google" { "Google" } else { "Github" }.into(),
                    auth_method: "social".into(),
                    start_url: String::new(),
                    region: "us-east-1".into(),
                    profile_arn: clean_arn(t["profileArn"].as_str().unwrap_or("")),
                    profiles: BTreeMap::new(),
                    client_id: String::new(),
                    client_secret: String::new(),
                    access_token: access.to_string(),
                    refresh_token: t["refreshToken"].as_str().unwrap_or("").to_string(),
                    expires_at: now_secs() + expires_in,
                    plan: String::new(),
                    signed_out: false,
                };
                engine
                    .finish_account(&flow_id, old_account, candidate)
                    .await
            }
            .await;
            finalize_callback(&engine, &flow_id, result).await
        }
    }
}

async fn finalize_callback(
    engine: &KiroAccounts,
    flow_id: &str,
    result: Result<String>,
) -> axum::response::Response {
    let mut guard = engine.flow.lock().await;
    let Some(f) = guard
        .as_mut()
        .filter(|f| f.id == flow_id && f.stage != "over")
    else {
        return (
            StatusCode::BAD_REQUEST,
            html_page(false, "登录已取消", "请回到 XwX Deck 重新发起登录。"),
        )
            .into_response();
    };
    f.stage = "over".into();
    f.busy = false;
    let response = match result {
        Ok(account_id) => {
            f.status = "complete".into();
            f.account_id = account_id;
            (
                StatusCode::OK,
                html_page(
                    true,
                    "账号已添加",
                    "Kiro 账号已登录，请回到 XwX Deck。可以关闭此页面。",
                ),
            )
                .into_response()
        }
        Err(e) => {
            f.status = "failed".into();
            f.error = e.clone();
            (StatusCode::BAD_REQUEST, html_page(false, "登录未完成", &e)).into_response()
        }
    };
    let _ = f.cancel.send(true);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_aws_regions_and_profile_arns() {
        assert!(valid_aws_region("us-east-1"));
        assert!(valid_aws_region("eu-central-1"));
        assert!(valid_aws_region("ap-southeast-2"));
        assert!(!valid_aws_region("us-east-1.evil.com"));
        assert!(!valid_aws_region("us_east_1"));
        assert!(!valid_aws_region(""));

        assert!(valid_profile_arn(BUILDER_ID_PROFILE));
        assert!(valid_profile_arn(
            "arn:aws:codewhisperer:eu-central-1:123456789012:profile/ABC123DEF456"
        ));
        assert!(!valid_profile_arn(
            "arn:aws:codewhisperer:bad:123456789012:profile/abc"
        ));
        assert!(!valid_profile_arn("not-an-arn"));
        assert_eq!(region_of(BUILDER_ID_PROFILE, "eu-west-1"), "us-east-1");
        assert_eq!(region_of("", "eu-west-1"), "eu-central-1");
    }

    #[test]
    fn parses_usage_summary_across_regions_and_overage() {
        let us = json!({
            "nextDateReset": 1800000000,
            "subscriptionInfo": { "subscriptionTitle": "KIRO ENTERPRISE" },
            "overageConfiguration": { "overageStatus": "DISABLED" },
            "usageBreakdownList": [{
                "displayNamePlural": "Credits",
                "currentUsageWithPrecision": 250.0,
                "usageLimitWithPrecision": 1000.0
            }]
        });
        let eu = json!({
            "nextDateReset": 1800000500,
            "subscriptionInfo": { "subscriptionTitle": "KIRO ENTERPRISE" },
            "overageConfiguration": { "overageStatus": "DISABLED" },
            "usageBreakdownList": [{
                "displayNamePlural": "Credits",
                "currentUsageWithPrecision": 750.0,
                "usageLimitWithPrecision": 1000.0
            }]
        });
        let summary = parse_usage_summary(
            &[("us-east-1".into(), us), ("eu-central-1".into(), eu)],
            1700000000,
        );
        assert_eq!(summary.remaining_percent, Some(50.0));
        assert_eq!(summary.resets_at, 1800000000);
        assert_eq!(summary.details["plan"], "Kiro Enterprise");
        assert_eq!(summary.region_states.len(), 2);
        assert!(!summary.region_states[0].full);

        // Overage enabled uses overage cap as stopping window.
        let over = json!({
            "nextDateReset": 1800000000,
            "overageConfiguration": { "overageStatus": "ENABLED" },
            "usageBreakdownList": [{
                "displayNamePlural": "Credits",
                "currentUsageWithPrecision": 1200.0,
                "usageLimitWithPrecision": 1000.0,
                "currentOveragesWithPrecision": 200.0,
                "overageCapWithPrecision": 1000.0
            }]
        });
        let over_summary = parse_usage_summary(&[("us-east-1".into(), over)], 1700000000);
        assert_eq!(over_summary.remaining_percent, Some(80.0));
        assert!(over_summary.region_states[0].in_overage);
    }

    #[test]
    fn detects_sso_metadata_without_reading_builder_id() {
        let builder = json!({"startUrl": BUILDER_ID_START, "region": "us-east-1"});
        assert!(detect_sso_from_json(&builder).is_none());

        let ent =
            json!({"startUrl": "https://d-example.awsapps.com/start", "region": "eu-central-1"});
        let found = detect_sso_from_json(&ent).unwrap();
        assert_eq!(found.start_url, "https://d-example.awsapps.com/start");
        assert_eq!(found.region, "eu-central-1");
    }
}
