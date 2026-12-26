//! Official Codex accounts. The existing client login is read-only until explicit sign-out; new logins
//! use a private app-server home and Deck-owned private credential files.
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use std::process::Stdio;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

pub(super) fn is_official(id: &str) -> bool {
    id == "official-chatgpt" || id.starts_with("official-chatgpt-")
}
fn identity(auth: &Value) -> Value {
    auth["tokens"]["id_token"]
        .as_str()
        .and_then(|s| s.split('.').nth(1))
        .and_then(|s| URL_SAFE_NO_PAD.decode(s).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null)
}
fn account_id(auth: &Value) -> &str {
    auth["tokens"]["account_id"]
        .as_str()
        .or_else(|| auth["account_id"].as_str())
        .unwrap_or("")
}
pub(super) fn account_key(auth: &Value) -> String {
    let claims = identity(auth);
    storage::digest(
        format!(
            "{}\0{}\0{}",
            account_id(auth),
            text(&claims, "sub"),
            text(&claims, "email")
        )
        .as_bytes(),
    )
}
pub(super) fn metadata(id: &str, auth: &Value) -> Value {
    metadata_with_status(id, auth, false)
}
fn metadata_with_status(id: &str, auth: &Value, needs_login: bool) -> Value {
    let claims = identity(auth);
    let email = text(&claims, "email");
    let label = claims["name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(if email.is_empty() { "ChatGPT" } else { email });
    json!({"id":id,"platform":"chatgpt","authKind":"official","accountKey":account_key(auth),"externalLogin":id=="official-chatgpt","label":label,"email":email,
        "status":if needs_login || text(&auth["tokens"],"access_token").is_empty(){"signed-out"}else{"connected"}})
}
pub(super) fn merge_chatgpt_auth(existing: Option<&Value>, source: &Value) -> Value {
    let mut doc = existing
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    doc.remove("OPENAI_API_KEY");
    doc.insert("auth_mode".into(), json!("chatgpt"));
    doc.insert("tokens".into(), source["tokens"].clone());
    if let Some(last_refresh) = source.get("last_refresh").filter(|v| !v.is_null()) {
        doc.insert("last_refresh".into(), last_refresh.clone());
    } else {
        doc.remove("last_refresh");
    }
    if let Some(acct_id) = source.get("account_id").filter(|v| !v.is_null()) {
        doc.insert("account_id".into(), acct_id.clone());
    } else {
        doc.remove("account_id");
    }
    Value::Object(doc)
}
#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    id: String,
    auth: Value,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    synced_to_client: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    needs_login: bool,
}
#[derive(Default)]
struct State {
    entries: Vec<Entry>,
    expected_disk: Option<String>,
    flow: Value,
    url: String,
    cancel: Option<tokio::sync::watch::Sender<bool>>,
    finished: Option<tokio::sync::oneshot::Receiver<()>>,
}
#[derive(Clone)]
pub(super) struct OfficialAccounts {
    root: PathBuf,
    home: PathBuf,
    path: PathBuf,
    state: Arc<Mutex<State>>,
    synced_identities: Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
    operations: Arc<Mutex<()>>,
    test: bool,
    isolated: bool,
    usage_url: String,
    diagnostics: app_diagnostics::Log,
}
struct Server {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    stderr: Arc<std::sync::Mutex<Vec<u8>>>,
    stderr_task: Option<tokio::task::JoinHandle<()>>,
    home: credentials::CliHome,
    serial: u64,
    last_rpc_error: Option<Value>,
    last_rpc_auth_failed: bool,
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        if let Some(task) = self.stderr_task.take() {
            task.abort();
        }
    }
}
struct CandidateAttemptError {
    stage: &'static str,
    io_kind: Option<String>,
    os_code: Option<i32>,
    message: String,
    stderr_tail: String,
}
struct DiagnosedStartError {
    code: &'static str,
    message: String,
    event_id: String,
}
fn classify_attempt(source: &str, failure: &CandidateAttemptError) -> (&'static str, String) {
    if failure.stage == "spawn" {
        let missing_message = || {
            if source == "manual" {
                "找不到指定的登录组件文件".into()
            } else {
                "找不到官方登录组件文件".into()
            }
        };
        #[cfg(windows)]
        {
            if source == "windowsapps-msix"
                && (matches!(failure.os_code, Some(5 | 1920))
                    || failure.io_kind.as_deref() == Some("PermissionDenied"))
            {
                return (
                    "msix_permission",
                    "微软商店版 ChatGPT 目录受系统权限保护，无法直接调用".into(),
                );
            }
            match failure.os_code {
                Some(1920) => {
                    return (
                        "msix_permission",
                        "微软商店版 ChatGPT 目录受系统权限保护，无法直接调用".into(),
                    );
                }
                Some(225) => {
                    return ("security_blocked", "系统安全软件拦截了登录组件启动".into());
                }
                Some(740) => {
                    return (
                        "elevation_required",
                        "登录组件需要管理员权限，无法直接启动".into(),
                    );
                }
                Some(193) => {
                    return ("invalid_binary", "所选登录组件与当前系统不兼容".into());
                }
                Some(2 | 3) => return ("invalid_binary", missing_message()),
                Some(5) => {
                    return (
                        "permission_denied",
                        "登录组件所在目录权限受限，无法启动".into(),
                    );
                }
                _ => {}
            }
        }
        #[cfg(unix)]
        {
            match failure.os_code {
                Some(libc::EPERM) => {
                    return ("security_blocked", "系统安全策略拦截了登录组件启动".into());
                }
                Some(libc::EACCES) => {
                    return (
                        "permission_denied",
                        "登录组件所在目录权限受限，无法启动".into(),
                    );
                }
                Some(libc::ENOEXEC) => {
                    return ("invalid_binary", "所选登录组件与当前系统不兼容".into());
                }
                #[cfg(target_os = "macos")]
                Some(86) => {
                    return ("invalid_binary", "所选登录组件架构与当前 Mac 不兼容".into());
                }
                Some(libc::ENOENT) | Some(libc::ENOTDIR) => {
                    return ("invalid_binary", missing_message());
                }
                _ => {}
            }
        }
        return match failure.io_kind.as_deref() {
            Some("NotFound") => ("invalid_binary", missing_message()),
            Some("PermissionDenied") => (
                "permission_denied",
                "登录组件所在目录权限受限，无法启动".into(),
            ),
            _ if source == "manual" => ("invalid_binary", failure.message.clone()),
            _ => ("process_failed", failure.message.clone()),
        };
    }
    if matches!(failure.stage, "initialize" | "initialized") {
        let lower = failure.stderr_tail.to_ascii_lowercase();
        if lower.contains("unrecognized subcommand")
            || lower.contains("unknown command")
            || lower.contains("incompatible")
        {
            return (
                "outdated_cli",
                "当前 Codex 组件版本过旧，不支持官方登录服务".into(),
            );
        }
        return ("process_failed", "登录组件启动后异常退出".into());
    }
    ("process_failed", failure.message.clone())
}
fn diagnosis_priority(code: &str) -> u8 {
    match code {
        "msix_permission" => 6,
        "security_blocked" => 5,
        "elevation_required" => 4,
        "permission_denied" => 3,
        "outdated_cli" => 2,
        "invalid_binary" => 1,
        _ => 0,
    }
}
fn spawn_stderr_collector(
    stderr: Option<tokio::process::ChildStderr>,
) -> (
    Arc<std::sync::Mutex<Vec<u8>>>,
    Option<tokio::task::JoinHandle<()>>,
) {
    let buffer = Arc::new(std::sync::Mutex::new(Vec::new()));
    let Some(mut pipe) = stderr else {
        return (buffer, None);
    };
    let shared = buffer.clone();
    let task = tokio::spawn(async move {
        let mut chunk = [0u8; 1024];
        loop {
            match pipe.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Ok(mut guard) = shared.lock() {
                        guard.extend_from_slice(&chunk[..n]);
                        if guard.len() > 4096 {
                            let drop_len = guard.len() - 4096;
                            guard.drain(..drop_len);
                        }
                    }
                }
            }
        }
    });
    (buffer, Some(task))
}
fn classify_rpc_error_detailed(error: &Value) -> (String, Value, bool) {
    let code = error["code"].as_i64().unwrap_or(-1);
    let raw_message = error["message"].as_str().unwrap_or("").trim();
    let raw_data = match &error["data"] {
        Value::String(s) => s.trim().to_owned(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    let combined = if raw_data.is_empty() {
        raw_message.to_owned()
    } else if raw_message.is_empty() {
        raw_data.clone()
    } else {
        format!("{raw_message} ({raw_data})")
    };
    let lower = combined.to_ascii_lowercase();
    let has_any = |needles: &[&str]| needles.iter().any(|n| lower.contains(n));

    let mut auth_failed = false;
    let user_message = if code == -32601
        || has_any(&[
            "method not found",
            "unknown method",
            "unsupported method",
            "unrecognized method",
        ]) {
        "当前官方客户端版本不支持该操作，请更新官方客户端后重试".to_owned()
    } else if has_any(&[
        "401",
        "403",
        "unauthorized",
        "forbidden",
        "invalid_token",
        "token expired",
        "token_expired",
        "invalid_grant",
        "refresh_token",
        "not logged in",
        "unauthenticated",
        "sign in",
        "login required",
        "account_deactivated",
        "revoked",
        "auth required",
    ]) {
        auth_failed = true;
        "官方账号登录已失效，请重新登录后重试".to_owned()
    } else if has_any(&["429", "too many requests", "rate limit", "rate_limit"]) {
        "官方接口请求过于频繁，请稍后重试".to_owned()
    } else if has_any(&[
        "timed out",
        "timeout",
        "connect",
        "dns",
        "lookup",
        "network",
        "proxy",
        "tls",
        "ssl",
        "certificate",
        "handshake",
        "unexpected eof",
        "broken pipe",
        "connection reset",
        "connection refused",
        "error sending request",
        "hyper",
        "reqwest",
        "unreachable",
        "offline",
        "502",
        "503",
        "504",
        "bad gateway",
        "service unavailable",
    ]) {
        "无法连接 ChatGPT 官方服务，请检查网络或代理设置后重试".to_owned()
    } else if has_any(&["500", "internal server error", "overloaded"]) {
        "ChatGPT 官方服务暂时异常，请稍后重试".to_owned()
    } else {
        format!("官方账号操作未完成（{code}），请检查网络或重新登录后重试")
    };

    let redacted_msg = app_diagnostics::redact_text(&combined);
    let truncated_msg: String = redacted_msg.chars().take(400).collect();
    let diag = json!({
        "code": code,
        "message": truncated_msg,
    });
    (user_message, diag, auth_failed)
}
#[cfg(test)]
fn classify_rpc_error(error: &Value) -> (String, Value) {
    let (message, diag, _) = classify_rpc_error_detailed(error);
    (message, diag)
}

impl Server {
    async fn start_one(
        root: &Path,
        executable: &Path,
        auth: Option<&Value>,
    ) -> std::result::Result<Self, CandidateAttemptError> {
        let mut home =
            credentials::CliHome::create(root).map_err(|message| CandidateAttemptError {
                stage: "prepare-home",
                io_kind: None,
                os_code: None,
                message,
                stderr_tail: String::new(),
            })?;
        if let Some(auth) = auth {
            home.put("auth.json", &auth.to_string())
                .map_err(|message| CandidateAttemptError {
                    stage: "prepare-auth",
                    io_kind: None,
                    os_code: None,
                    message,
                    stderr_tail: String::new(),
                })?;
        }
        let mut command = Command::new(executable);
        command
            .arg("app-server")
            .arg("-c")
            .arg("cli_auth_credentials_store=\"file\"")
            .env("CODEX_HOME", &home.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child =
            home.spawn_detailed(&mut command)
                .map_err(|failure| CandidateAttemptError {
                    stage: "spawn",
                    io_kind: Some(format!("{:?}", failure.kind)),
                    os_code: failure.os_code,
                    message: failure.message,
                    stderr_tail: String::new(),
                })?;
        let input = child.stdin.take().ok_or_else(|| CandidateAttemptError {
            stage: "pipes",
            io_kind: None,
            os_code: None,
            message: "官方登录通道不可用".into(),
            stderr_tail: String::new(),
        })?;
        let output = BufReader::new(child.stdout.take().ok_or_else(|| CandidateAttemptError {
            stage: "pipes",
            io_kind: None,
            os_code: None,
            message: "官方登录响应通道不可用".into(),
            stderr_tail: String::new(),
        })?);
        let (stderr, stderr_task) = spawn_stderr_collector(child.stderr.take());
        let mut server = Self {
            child,
            input,
            output,
            stderr,
            stderr_task,
            home,
            serial: 0,
            last_rpc_error: None,
            last_rpc_auth_failed: false,
        };
        let init = server
            .call(
                "initialize",
                json!({"clientInfo":{"name":"xwx_deck","title":"XwX Deck","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}),
            )
            .await;
        if let Err(message) = init {
            server.stop().await;
            let stderr_tail = server.stderr_tail().await;
            return Err(CandidateAttemptError {
                stage: "initialize",
                io_kind: None,
                os_code: None,
                message,
                stderr_tail,
            });
        }
        if let Err(message) = server
            .send(json!({"method":"initialized","params":{}}))
            .await
        {
            server.stop().await;
            let stderr_tail = server.stderr_tail().await;
            return Err(CandidateAttemptError {
                stage: "initialized",
                io_kind: None,
                os_code: None,
                message,
                stderr_tail,
            });
        }
        Ok(server)
    }
    async fn start_any(
        root: &Path,
        candidates: &[client_installations::CodexCandidate],
        auth: Option<&Value>,
        diagnostics: &app_diagnostics::Log,
        operation: &str,
    ) -> std::result::Result<Self, DiagnosedStartError> {
        let mut attempts = vec![];
        let mut best: Option<(&'static str, String)> = None;
        for candidate in candidates {
            match Self::start_one(root, &candidate.path, auth).await {
                Ok(server) => {
                    if !attempts.is_empty() {
                        diagnostics.record(
                            "official-auth",
                            "fallback_candidate_succeeded",
                            "info",
                            &format!("官方账号服务通过备用候选启动成功（{}）", candidate.source),
                            json!({
                                "operation": operation,
                                "selectedSource": candidate.source,
                                "selectedPath": app_diagnostics::redact_path(&candidate.path),
                                "failedAttempts": attempts,
                            }),
                        );
                    }
                    return Ok(server);
                }
                Err(failure) => {
                    let (code, summary) = classify_attempt(candidate.source, &failure);
                    let should_replace = best.as_ref().is_none_or(|(current_code, _)| {
                        diagnosis_priority(code) > diagnosis_priority(current_code)
                    });
                    if should_replace {
                        best = Some((code, summary.clone()));
                    }
                    attempts.push(json!({
                        "source": candidate.source,
                        "path": app_diagnostics::redact_path(&candidate.path),
                        "stage": failure.stage,
                        "ioKind": failure.io_kind,
                        "osCode": failure.os_code,
                        "errorCode": code,
                        "error": failure.message,
                        "stderrTail": failure.stderr_tail,
                    }));
                }
            }
        }
        let (code, summary) = best.unwrap_or(("process_failed", "无法启动官方账号服务".into()));
        let event_id = diagnostics.record(
            "official-auth",
            "start_failed",
            "error",
            &summary,
            json!({
                "operation": operation,
                "errorCode": code,
                "candidateCount": candidates.len(),
                "attempts": attempts,
            }),
        );
        Err(DiagnosedStartError {
            code,
            message: summary,
            event_id,
        })
    }
    async fn stderr_tail(&mut self) -> String {
        if let Some(task) = self.stderr_task.take() {
            let _ = tokio::time::timeout(Duration::from_millis(80), task).await;
        }
        let raw = self
            .stderr
            .lock()
            .map(|guard| String::from_utf8_lossy(&guard).into_owned())
            .unwrap_or_default();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            String::new()
        } else {
            app_diagnostics::redact_text(trimmed)
        }
    }
    async fn send(&mut self, value: Value) -> Result<()> {
        self.input
            .write_all(format!("{value}\n").as_bytes())
            .await
            .map_err(|_| "官方登录通道已关闭")?;
        self.input
            .flush()
            .await
            .map_err(|_| "官方登录通道已关闭".into())
    }
    async fn next(&mut self) -> Result<Value> {
        // Bound individual records; account APIs do not produce large streams.
        let mut bytes = Vec::new();
        let n = tokio::io::AsyncBufReadExt::read_until(
            &mut (&mut self.output).take(1024 * 1024 + 1),
            b'\n',
            &mut bytes,
        )
        .await
        .map_err(|_| "官方登录响应中断")?;
        if n == 0 || bytes.len() > 1024 * 1024 {
            return Err("官方登录响应无法读取".into());
        }
        serde_json::from_slice(&bytes).map_err(|_| "官方登录响应无法识别".into())
    }
    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.serial += 1;
        self.last_rpc_error = None;
        self.last_rpc_auth_failed = false;
        let id = self.serial;
        self.send(json!({"id":id,"method":method,"params":params}))
            .await?;
        let outcome = tokio::time::timeout(Duration::from_secs(25), async {
            loop {
                let value = self.next().await?;
                if value["id"] == id {
                    if !value["error"].is_null() {
                        let (message, diag, auth_failed) =
                            classify_rpc_error_detailed(&value["error"]);
                        self.last_rpc_error = Some(diag);
                        self.last_rpc_auth_failed = auth_failed;
                        return Err(message);
                    }
                    return Ok(value["result"].clone());
                }
                if value.get("id").is_some() && value.get("method").is_some() {
                    self.send(json!({"id":value["id"],"error":{"code":-32000,"message":"Refresh credentials in the official client, then retry"}})).await?;
                }
            }
        })
        .await;
        match outcome {
            Ok(result) => result,
            Err(_) => {
                self.last_rpc_error = Some(json!({"code": -32001, "message": "rpc timeout (25s)"}));
                Err("连接 ChatGPT 官方服务超时，请检查网络或代理设置后重试".into())
            }
        }
    }
    async fn stop(&mut self) {
        let _ = self.child.kill().await;
        if self.child.wait().await.is_ok() {
            self.home.exited();
        }
    }
    fn auth(&self) -> Result<Value> {
        read(&self.home.path.join("auth.json"))?
            .map(|s| serde_json::from_str(&s).map_err(|_| "官方登录文件无法识别".to_string()))
            .transpose()?
            .ok_or("官方登录尚未保存，请重新登录".into())
    }
}
impl OfficialAccounts {
    pub fn open(
        root: &Path,
        isolated: bool,
        test: bool,
        usage_url: String,
        diagnostics: app_diagnostics::Log,
    ) -> Result<Self> {
        let home = if isolated {
            root.join("codex")
        } else {
            std::env::var("CODEX_HOME")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| Pilot::home().join(".codex"))
        };
        let path = root.join("official-chatgpt-accounts.json");
        let expected_disk = read(&path)?;
        let entries: Vec<Entry> = expected_disk
            .as_ref()
            .map(|s| serde_json::from_str(s).map_err(|_| "官方账号库无法读取，原文件已保留"))
            .transpose()?
            .unwrap_or_default();
        let synced_identities = Arc::new(std::sync::Mutex::new(Self::synced_map(&entries)));
        Ok(Self {
            root: root.into(),
            home,
            path,
            state: Arc::new(Mutex::new(State {
                entries,
                expected_disk,
                ..Default::default()
            })),
            synced_identities,
            operations: Arc::new(Mutex::new(())),
            test,
            isolated,
            usage_url,
            diagnostics,
        })
    }
    fn synced_map(entries: &[Entry]) -> std::collections::HashMap<String, String> {
        entries
            .iter()
            .filter(|entry| entry.synced_to_client)
            .map(|entry| (entry.id.clone(), account_key(&entry.auth)))
            .collect()
    }
    pub(super) fn matches_synced_local(&self, id: &str, local_account_key: &str) -> bool {
        !local_account_key.is_empty()
            && self
                .synced_identities
                .lock()
                .ok()
                .and_then(|map| map.get(id).cloned())
                .is_some_and(|key| key == local_account_key)
    }
    fn save_entries(&self, state: &mut State, entries: Vec<Entry>) -> Result<()> {
        let disk = read(&self.path)?;
        let merged = if disk != state.expected_disk {
            match disk.as_deref() {
                Some(raw) => match serde_json::from_str::<Vec<Entry>>(raw) {
                    Ok(external) => {
                        // Preserve unrelated external additions while applying this write's additions/removals.
                        let old_ids: std::collections::HashSet<&str> =
                            state.entries.iter().map(|e| e.id.as_str()).collect();
                        let next_ids: std::collections::HashSet<String> =
                            entries.iter().map(|e| e.id.clone()).collect();
                        let mut combined = entries;
                        for entry in external {
                            if !old_ids.contains(entry.id.as_str())
                                && !next_ids.contains(entry.id.as_str())
                            {
                                combined.push(entry);
                            }
                        }
                        combined
                    }
                    Err(_) => {
                        let backup = self
                            .path
                            .with_extension(format!("before-repair-{}.json", millis()));
                        let _ = write(&backup, raw);
                        entries
                    }
                },
                None => entries,
            }
        } else {
            entries
        };
        let serialized = serde_json::to_string(&merged).map_err(err)?;
        write(&self.path, &serialized)?;
        state.expected_disk = Some(serialized);
        if let Ok(mut map) = self.synced_identities.lock() {
            *map = Self::synced_map(&merged);
        }
        state.entries = merged;
        Ok(())
    }
    pub(super) fn executables(&self) -> Vec<client_installations::CodexCandidate> {
        if self.test {
            let args: Vec<_> = std::env::args().collect();
            let mut explicit = vec![];
            for pair in args.windows(2) {
                if pair[0] == "--official-chatgpt-test-cli" {
                    explicit.push(client_installations::CodexCandidate {
                        path: PathBuf::from(&pair[1]),
                        source: "test-cli",
                    });
                }
            }
            if !explicit.is_empty() {
                return explicit;
            }
        }
        let discovery = if self.isolated {
            client_installations::Discovery::for_home(&self.root.join("installations"))
        } else {
            client_installations::Discovery::system()
        };
        let settings = read(&self.root.join("settings.json"))
            .ok()
            .flatten()
            .and_then(|source| serde_json::from_str::<Value>(&source).ok())
            .unwrap_or(json!({}));
        let locations = settings
            .as_object()
            .map(|settings| {
                client_installations::manual_locations(
                    settings,
                    self.isolated.then_some(self.root.as_path()),
                )
            })
            .unwrap_or_default();
        discovery
            .with_manual_locations(locations)
            .codex_executables()
    }
    pub(super) fn candidate_diagnostics(&self) -> Vec<Value> {
        self.executables()
            .into_iter()
            .map(|item| {
                let size = fs::metadata(&item.path).ok().map(|meta| meta.len());
                json!({
                    "source": item.source,
                    "path": app_diagnostics::redact_path(&item.path),
                    "size": size,
                })
            })
            .collect()
    }
    fn local(&self) -> Result<Value> {
        read(&self.home.join("auth.json"))?
            .map(|s| serde_json::from_str(&s).map_err(|_| "官方登录文件无法识别".to_string()))
            .transpose()
            .map(|v| v.unwrap_or(Value::Null))
    }
    // A detected client login is not consent to join Deck's account pool.
    // Preserve older explicit provider/routing selections of the shared login.
    fn local_selected(&self) -> bool {
        let document = |name: &str| -> Value {
            read(&self.root.join(name))
                .ok()
                .flatten()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or(Value::Null)
        };
        let settings = document("settings.json");
        let routing = document("subscription-routing.json");
        settings["connections"].as_array().is_some_and(|rows| {
            rows.iter()
                .any(|row| row["subscriptionAccountId"] == "official-chatgpt")
        }) || routing.as_object().is_some_and(|groups| {
            groups.values().any(|policy| {
                policy["fixedAccountId"] == "official-chatgpt"
                    || ["accountOrder", "excludedAccountIds"].iter().any(|key| {
                        policy[key]
                            .as_array()
                            .is_some_and(|ids| ids.iter().any(|id| id == "official-chatgpt"))
                    })
            })
        })
    }
    pub async fn snapshot(&self) -> Value {
        let state = self.state.lock().await;
        let mut accounts = vec![];
        if let Ok(auth) = self.local() {
            if self.local_selected() && !text(&auth["tokens"], "access_token").is_empty() {
                accounts.push(metadata("official-chatgpt", &auth));
            }
        }
        accounts.extend(
            state
                .entries
                .iter()
                .map(|a| metadata_with_status(&a.id, &a.auth, a.needs_login)),
        );
        for account in imported_subscriptions::registrations(&self.root)
            .unwrap_or_default()
            .into_iter()
            .filter(|a| a.kind == "official")
        {
            if !accounts
                .iter()
                .any(|old| old["accountKey"] == account.identity)
            {
                accounts.push(account.metadata(&self.root, self.isolated));
            }
        }
        for account in &mut accounts {
            official_usage_cache::apply(&self.root, account);
        }
        let local_login_available = !self.local_selected()
            && self.local().ok().is_some_and(|auth| {
                !text(&auth["tokens"], "access_token").is_empty()
                    && !accounts
                        .iter()
                        .any(|existing| existing["accountKey"] == account_key(&auth))
            });
        json!({
            "accounts": accounts,
            "flow": state.flow,
            "installed": !self.executables().is_empty(),
            "localLoginAvailable": local_login_available,
        })
    }
    pub(super) async fn has_registration(&self, id: &str) -> bool {
        if id == "official-chatgpt" {
            // Read errors leave the source unknown. A missing login can be
            // distinguished from an unreadable login file.
            return self
                .local()
                .map(|auth| !text(&auth["tokens"], "access_token").is_empty())
                .unwrap_or(true);
        }
        if imported_subscriptions::is_imported(id) {
            return imported_subscriptions::registrations(&self.root)
                .map(|rows| rows.iter().any(|row| row.id == id))
                .unwrap_or(true);
        }
        self.state.lock().await.entries.iter().any(|a| a.id == id)
    }
    fn local_matches_entry(&self, entry: &Entry) -> Option<Value> {
        if !entry.synced_to_client {
            return None;
        }
        let local = self.local().ok()?;
        (clients::codex_auth_mode(&local) == "chatgpt"
            && account_key(&local) == account_key(&entry.auth))
        .then_some(local)
    }
    async fn follows_local(&self, id: &str) -> bool {
        if id == "official-chatgpt" || imported_subscriptions::is_imported(id) {
            return true;
        }
        let entry = self
            .state
            .lock()
            .await
            .entries
            .iter()
            .find(|a| a.id == id)
            .cloned();
        entry.is_some_and(|entry| self.local_matches_entry(&entry).is_some())
    }
    async fn auth_for(&self, id: &str) -> Result<Value> {
        if imported_subscriptions::is_imported(id) {
            return imported_subscriptions::find(&self.root, id)?.auth(&self.root, self.isolated);
        }
        if id == "official-chatgpt" {
            return self.local();
        }
        let entry = self
            .state
            .lock()
            .await
            .entries
            .iter()
            .find(|a| a.id == id)
            .cloned()
            .ok_or("官方账号不存在")?;
        if let Some(local) = self.local_matches_entry(&entry) {
            return Ok(local);
        }
        Ok(entry.auth)
    }
    fn sync_account_to_local_with_state(
        &self,
        state: &mut State,
        id: &str,
        backup: &dyn Fn(&str) -> Result<()>,
    ) -> Result<bool> {
        let path = self.home.join("auth.json");
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err("auth.json 不能经过符号链接".into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(err(error)),
        }
        let raw = read(&path)?;
        let existing = raw
            .as_deref()
            .and_then(|source| serde_json::from_str::<Value>(source).ok());
        if existing
            .as_ref()
            .is_some_and(|auth| clients::codex_auth_mode(auth) == "chatgpt")
        {
            return Ok(false);
        }
        if id == "official-chatgpt" {
            let Some(ref source) = raw else {
                return Ok(false);
            };
            let Some(existing) =
                existing.filter(|auth| !text(&auth["tokens"], "access_token").is_empty())
            else {
                return Ok(false);
            };
            let merged = merge_chatgpt_auth(Some(&existing), &existing);
            backup(source)?;
            write_checked(&path, source, &merged.to_string())?;
            return Ok(true);
        }
        if imported_subscriptions::is_imported(id) {
            let Some(ref source) = raw else {
                return Ok(false);
            };
            let Some(existing) =
                existing.filter(|auth| !text(&auth["tokens"], "access_token").is_empty())
            else {
                return Ok(false);
            };
            let registration = imported_subscriptions::find(&self.root, id)?;
            if registration.kind != "official" || registration.identity != account_key(&existing) {
                return Ok(false);
            }
            let merged = merge_chatgpt_auth(Some(&existing), &existing);
            backup(source)?;
            write_checked(&path, source, &merged.to_string())?;
            return Ok(true);
        }
        let Some(index) = state.entries.iter().position(|entry| entry.id == id) else {
            return Ok(false);
        };
        let entry_auth = state.entries[index].auth.clone();
        if text(&entry_auth["tokens"], "access_token").is_empty() {
            return Ok(false);
        }
        fs::create_dir_all(&self.home).map_err(err)?;
        let merged = merge_chatgpt_auth(existing.as_ref(), &entry_auth);
        if let Some(ref source) = raw {
            backup(source)?;
            write_checked(&path, source, &merged.to_string())?;
        } else {
            write_checked(&path, "", &merged.to_string())?;
        }
        let mut entries = state.entries.clone();
        entries[index].synced_to_client = true;
        self.save_entries(state, entries)?;
        Ok(true)
    }
    pub(super) async fn sync_account_to_local(
        &self,
        id: &str,
        backup: &(dyn Fn(&str) -> Result<()> + Sync),
    ) -> Result<bool> {
        let _operation = self.operations.lock().await;
        let mut state = self.state.lock().await;
        self.sync_account_to_local_with_state(&mut state, id, backup)
    }
    pub(super) fn sync_account_to_local_blocking(
        &self,
        id: &str,
        backup: &dyn Fn(&str) -> Result<()>,
    ) -> Result<bool> {
        let Ok(mut state) = self.state.try_lock() else {
            return Ok(false);
        };
        self.sync_account_to_local_with_state(&mut state, id, backup)
    }
    async fn persist_auth(&self, id: &str, auth: Value) -> Result<()> {
        if id == "official-chatgpt" {
            return Ok(());
        }
        let mut state = self.state.lock().await;
        let mut entries = state.entries.clone();
        let entry = entries
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or("官方账号已退出，请重新登录")?;
        if account_id(&entry.auth) != account_id(&auth) {
            return Err("官方账号身份发生变化，请重新登录".into());
        }
        entry.auth = auth;
        entry.needs_login = false;
        self.save_entries(&mut state, entries)?;
        Ok(())
    }
    async fn mark_needs_login(&self, id: &str) {
        if id == "official-chatgpt" || imported_subscriptions::is_imported(id) {
            return;
        }
        let mut state = self.state.lock().await;
        let mut entries = state.entries.clone();
        let Some(entry) = entries.iter_mut().find(|a| a.id == id) else {
            return;
        };
        if !entry.needs_login {
            entry.needs_login = true;
            let _ = self.save_entries(&mut state, entries);
        }
        official_usage_cache::forget(&self.root, id);
    }
    pub async fn credential(&self, id: &str) -> Result<String> {
        let _operation = self.operations.lock().await;
        let follows_local = self.follows_local(id).await;
        if !follows_local
            && self
                .state
                .lock()
                .await
                .entries
                .iter()
                .any(|a| a.id == id && a.needs_login)
        {
            return Err("官方账号登录已失效，请重新登录".into());
        }
        let mut auth = self.auth_for(id).await?;
        if !follows_local {
            let expires = text(&auth["tokens"], "access_token")
                .split('.')
                .nth(1)
                .and_then(|part| URL_SAFE_NO_PAD.decode(part).ok())
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|claims| claims["exp"].as_u64())
                .unwrap_or(0);
            if expires > (millis() / 1000) as u64 + 120 {
                return Ok(text(&auth["tokens"], "access_token").into());
            }
            let candidates = self.executables();
            if candidates.is_empty() {
                self.diagnostics.record(
                    "official-auth",
                    "missing_executable",
                    "error",
                    "刷新官方登录时未找到官方客户端的账号接口",
                    json!({"operation": "refresh"}),
                );
                return Err(
                    "未找到官方客户端的账号接口，请更新 ChatGPT / Codex 桌面版或 Codex CLI 后重试"
                        .into(),
                );
            }
            let mut server = Server::start_any(
                &self.root,
                &candidates,
                Some(&auth),
                &self.diagnostics,
                "refresh",
            )
            .await
            .map_err(|failure| failure.message)?;
            let result = server
                .call("account/read", json!({"refreshToken":true}))
                .await;
            let auth_failed = server.last_rpc_auth_failed;
            let updated = server.auth();
            server.stop().await;
            if let Err(error) = &result {
                let stderr_tail = server.stderr_tail().await;
                self.diagnostics.record(
                    "official-auth",
                    "refresh_failed",
                    "error",
                    error,
                    json!({"stderrTail": stderr_tail}),
                );
                if auth_failed {
                    self.mark_needs_login(id).await;
                }
            }
            if result.is_ok() {
                auth = updated?;
                self.persist_auth(id, auth.clone()).await?;
            }
            result?;
        }
        let token = text(&auth["tokens"], "access_token");
        if token.is_empty() {
            if !follows_local {
                self.mark_needs_login(id).await;
            }
            Err("请重新登录此官方账号".into())
        } else {
            Ok(token.into())
        }
    }
    pub async fn headers(
        &self,
        id: &str,
        token: Option<&str>,
    ) -> Result<Vec<(&'static str, String)>> {
        let auth = self.auth_for(id).await?;
        if token.is_some_and(|token| token != text(&auth["tokens"], "access_token")) {
            return Err("官方登录已变化，请重试".into());
        }
        let id = account_id(&auth);
        Ok(if id.is_empty() {
            vec![]
        } else {
            vec![("ChatGPT-Account-Id", id.into())]
        })
    }
    pub async fn provider(&self, id: &str, base: String) -> Result<Provider> {
        let account = metadata(id, &self.auth_for(id).await?);
        Ok(Provider {
            id: format!("subscription-{id}"),
            display_name: text(&account, "label").into(),
            subscription_account_id: id.into(),
            account_label: text(&account, "email").into(),
            codex_provider_id: "xwx_deck".into(),
            base_url: base,
            adapter: "responses".into(),
            codex_api_format: "responses".into(),
            oauth: true,
            ..Default::default()
        })
    }
    pub async fn begin(&self, target: &str) -> Result<()> {
        if target == "official-chatgpt" {
            return Err("请在 ChatGPT 或 Codex 中管理现有登录；添加账号会保留此登录".into());
        }
        let candidates = self.executables();
        if candidates.is_empty() {
            let message = "未检测到可用的 Codex 登录组件".to_string();
            let event_id = self.diagnostics.record(
                "official-auth",
                "missing_executable",
                "error",
                &message,
                json!({"operation": "login", "errorCode": "not_found"}),
            );
            let mut state = self.state.lock().await;
            state.flow = json!({
                "id": event_id,
                "platform": "chatgpt",
                "authKind": "official",
                "status": "failed",
                "error": message,
                "errorCode": "not_found",
                "eventId": event_id,
            });
            return Err(message);
        }
        let mut server = match Server::start_any(
            &self.root,
            &candidates,
            None,
            &self.diagnostics,
            "login",
        )
        .await
        {
            Ok(server) => server,
            Err(failure) => {
                let mut state = self.state.lock().await;
                state.flow = json!({
                    "id": failure.event_id,
                    "platform": "chatgpt",
                    "authKind": "official",
                    "status": "failed",
                    "error": failure.message,
                    "errorCode": failure.code,
                    "eventId": failure.event_id,
                });
                return Err(failure.message);
            }
        };
        let result = match server
            .call(
                "account/login/start",
                json!({"type":"chatgpt","useHostedLoginSuccessPage":true,"appBrand":"chatgpt"}),
            )
            .await
        {
            Ok(value) => value,
            Err(error) => {
                server.stop().await;
                let stderr_tail = server.stderr_tail().await;
                let event_id = self.diagnostics.record(
                    "official-auth",
                    "login_start_failed",
                    "error",
                    &error,
                    json!({"errorCode": "login_failed", "stderrTail": stderr_tail}),
                );
                let mut state = self.state.lock().await;
                state.flow = json!({
                    "id": event_id,
                    "platform": "chatgpt",
                    "authKind": "official",
                    "status": "failed",
                    "error": error,
                    "errorCode": "login_failed",
                    "eventId": event_id,
                });
                return Err(error);
            }
        };
        let login_id = text(&result, "loginId").to_string();
        let url = text(&result, "authUrl").to_string();
        if login_id.is_empty() || !url.starts_with("https://auth.openai.com/") && !self.test {
            server.stop().await;
            let stderr_tail = server.stderr_tail().await;
            let message = "官方登录接口返回异常，请更新 Codex CLI".to_string();
            let event_id = self.diagnostics.record(
                "official-auth",
                "invalid_auth_url",
                "error",
                &message,
                json!({"errorCode": "outdated_cli", "hasLoginId": !login_id.is_empty(), "stderrTail": stderr_tail}),
            );
            let mut state = self.state.lock().await;
            state.flow = json!({
                "id": event_id,
                "platform": "chatgpt",
                "authKind": "official",
                "status": "failed",
                "error": message,
                "errorCode": "outdated_cli",
                "eventId": event_id,
            });
            return Err(message);
        }
        let (cancel, mut cancelled) = tokio::sync::watch::channel(false);
        let (finished, completion) = tokio::sync::oneshot::channel();
        {
            let mut state = self.state.lock().await;
            state.flow = json!({
                "id": login_id,
                "platform": "chatgpt",
                "authKind": "official",
                "status": "waiting",
                "canReopenBrowser": true,
                "browserOpenFailed": false,
            });
            state.url = url;
            state.cancel = Some(cancel);
            state.finished = Some(completion);
        }
        let accounts = self.clone();
        let target = target.to_string();
        tokio::spawn(async move {
            let _finished = finished;
            let result = tokio::select! {
                _=cancelled.changed()=>Err("登录已取消".into()),
                result=tokio::time::timeout(Duration::from_secs(600),async {
                    loop { let event=server.next().await?;
                        if event["method"]=="account/login/completed" && event["params"]["loginId"]==login_id {
                            if event["params"]["success"]!=true{return Err("官方登录未完成，请重试".into());}
                            return server.auth();
                        }
                    }
                })=>result.unwrap_or_else(|_|Err("官方登录已超时，请重新添加账号".into()))
            };
            server.stop().await;
            let stderr_tail = if result.is_err() {
                server.stderr_tail().await
            } else {
                String::new()
            };
            let mut state = accounts.state.lock().await;
            if state.flow["id"] != login_id || state.flow["status"] != "waiting" {
                return;
            }
            match result {
                Ok(auth) => {
                    let identity = account_id(&auth);
                    if identity.is_empty() || text(&auth["tokens"], "access_token").is_empty() {
                        state.flow["status"] = json!("failed");
                        state.flow["error"] = json!("官方授权缺少账号信息，请重试");
                        return;
                    }
                    if target.is_empty()
                        && accounts.local_selected()
                        && accounts
                            .local()
                            .ok()
                            .is_some_and(|local| account_id(&local) == identity)
                    {
                        state.flow["status"] = json!("complete");
                        state.flow["accountId"] = json!("official-chatgpt");
                        state.cancel = None;
                        return;
                    }
                    let mut entries = state.entries.clone();
                    let existing = entries
                        .iter()
                        .find(|a| account_id(&a.auth) == identity)
                        .map(|a| a.id.clone());
                    let id = existing.unwrap_or_else(|| format!("official-chatgpt-{}", login_id));
                    if !target.is_empty() && target != id {
                        state.flow["status"] = json!("failed");
                        state.flow["error"] = json!("登录账号与待重新登录账号不同，请单独添加");
                        return;
                    }
                    if let Some(entry) = entries.iter_mut().find(|a| a.id == id) {
                        entry.auth = auth;
                        entry.synced_to_client = false;
                        entry.needs_login = false;
                    } else {
                        entries.push(Entry {
                            id: id.clone(),
                            auth,
                            synced_to_client: false,
                            needs_login: false,
                        });
                    }
                    match accounts.save_entries(&mut state, entries) {
                        Ok(()) => {
                            state.flow["status"] = json!("complete");
                            state.flow["accountId"] = json!(id);
                        }
                        Err(_) => {
                            state.flow["status"] = json!("failed");
                            state.flow["error"] = json!("官方账号未能保存，请重试");
                        }
                    }
                }
                Err(error) => {
                    let event_id = accounts.diagnostics.record(
                        "official-auth",
                        "login_wait_failed",
                        "error",
                        &error,
                        json!({"stderrTail": stderr_tail}),
                    );
                    state.flow["status"] = json!("failed");
                    state.flow["error"] = json!(error);
                    state.flow["eventId"] = json!(event_id);
                }
            }
            state.cancel = None;
        });
        Ok(())
    }
    pub async fn url(&self) -> Result<String> {
        let state = self.state.lock().await;
        if state.flow["status"] == "waiting" {
            Ok(state.url.clone())
        } else {
            Err("官方授权尚未开始".into())
        }
    }
    pub async fn mark_browser_open_failed(&self, reason: &str) {
        let mut state = self.state.lock().await;
        if state.flow["status"] == "waiting" {
            state.flow["browserOpenFailed"] = json!(true);
        }
        self.diagnostics.record(
            "official-auth",
            "browser_open_failed",
            "warning",
            "无法自动打开系统浏览器完成官方登录",
            json!({"reason": reason}),
        );
    }
    pub async fn cancel(&self) {
        let finished = {
            let mut state = self.state.lock().await;
            if let Some(cancel) = state.cancel.take() {
                state.flow["status"] = json!("cancelled");
                let _ = cancel.send(true);
            }
            state.finished.take()
        };
        if let Some(finished) = finished {
            let _ = finished.await;
        }
    }
    pub async fn sign_out(&self, id: &str, expected_account_key: Option<&str>) -> Result<Value> {
        let _operation = self.operations.lock().await;
        if id == "official-chatgpt" {
            let path = self.home.join("auth.json");
            let source = read(&path)?.ok_or("此官方账号已退出，请刷新账号列表")?;
            let mut auth: Value =
                serde_json::from_str(&source).map_err(|_| "官方登录文件无法读取，原文件已保留")?;
            let expected = account_key(&auth);
            if text(&auth["tokens"], "access_token").is_empty()
                || expected_account_key.filter(|key| !key.is_empty()) != Some(expected.as_str())
            {
                return Err("官方登录已变化，请刷新账号后重新确认退出".into());
            }
            // Clear only the displayed ChatGPT login. Keep unrelated fields and
            // any separately stored API key; avoid leaving an empty object that
            // causes Codex app-server to reject account/read with -32600.
            let document = auth.as_object_mut().ok_or("官方登录文件无法读取")?;
            for key in ["tokens", "last_refresh", "account_id"] {
                document.remove(key);
            }
            if document.get("auth_mode").and_then(Value::as_str) == Some("chatgpt") {
                document.remove("auth_mode");
            }
            let has_api_key = document.get("OPENAI_API_KEY").is_some_and(Value::is_string);
            if !has_api_key {
                if document.is_empty() {
                    fs::remove_file(&path).map_err(err)?;
                } else {
                    document.insert("auth_mode".into(), json!("apikey"));
                    document.insert("OPENAI_API_KEY".into(), Value::Null);
                    write_checked(&path, &source, &auth.to_string())?;
                }
            } else {
                write_checked(&path, &source, &auth.to_string())?;
            }
            official_usage_cache::forget(&self.root, id);
            return Ok(json!({"revoked":false,"localCredentialsCleared":true}));
        }
        let mut state = self.state.lock().await;
        let entries: Vec<_> = state
            .entries
            .iter()
            .filter(|a| a.id != id)
            .cloned()
            .collect();
        self.save_entries(&mut state, entries)?;
        official_usage_cache::forget(&self.root, id);
        Ok(json!({}))
    }
    pub async fn usage(&self, id: &str) -> Result<Value> {
        if id == "official-chatgpt" {
            return official_chatgpt::ReadAccount::new(
                self.home.clone(),
                self.usage_url.clone(),
                self.root.clone(),
            )
            .execute()
            .await;
        }
        let result = self
            .operation(id, "account/rateLimits/read", json!({}))
            .await?;
        let account = account_with_limits(id, &self.auth_for(id).await?, &result);
        official_usage_cache::store(&self.root, &account);
        Ok(account)
    }
    async fn operation(&self, id: &str, method: &str, mut params: Value) -> Result<Value> {
        let _operation = self.operations.lock().await;
        let auth = self.auth_for(id).await?;
        if method == "account/rateLimitResetCredit/consume" {
            if text(&params, "__deckAccountKey") != account_key(&auth) {
                return Err("账号登录已变化，请重新读取重置卡".into());
            }
            params.as_object_mut().unwrap().remove("__deckAccountKey");
        }
        let candidates = self.executables();
        if candidates.is_empty() {
            self.diagnostics.record(
                "official-auth",
                "missing_executable",
                "error",
                "执行官方账号操作时未找到官方客户端的账号接口",
                json!({"operation": method}),
            );
            return Err(
                "未找到官方客户端的账号接口，请更新 ChatGPT / Codex 桌面版或 Codex CLI 后重试"
                    .into(),
            );
        }
        // Only access credentials are materialized for the existing login. Its
        // refresh token stays exclusively with the official client.
        let mut scoped_auth = auth.clone();
        let follows_source = self.follows_local(id).await;
        if follows_source {
            scoped_auth["tokens"]["refresh_token"] = json!("");
        }
        let mut server = Server::start_any(
            &self.root,
            &candidates,
            Some(&scoped_auth),
            &self.diagnostics,
            method,
        )
        .await
        .map_err(|failure| failure.message)?;
        let result = server.call(method, params).await;
        let auth_failed = server.last_rpc_auth_failed;
        let updated = if !follows_source {
            Some(server.auth())
        } else {
            None
        };
        server.stop().await;
        if let Err(error) = &result {
            let stderr_tail = server.stderr_tail().await;
            let mut detail = json!({"operation": method, "stderrTail": stderr_tail});
            if let Some(rpc_error) = server.last_rpc_error.clone() {
                detail["rpcError"] = rpc_error;
            }
            self.diagnostics
                .record("official-auth", "operation_failed", "error", error, detail);
            if !follows_source && auth_failed {
                self.mark_needs_login(id).await;
            }
        }
        if result.is_ok() {
            if let Some(updated) = updated {
                self.persist_auth(id, updated?).await?;
            }
        }
        if follows_source && self.auth_for(id).await? != auth {
            return Err("官方登录已变化，请重试".into());
        }
        result
    }
    pub async fn credits(&self, id: &str) -> Result<Value> {
        let limits = self
            .operation(id, "account/rateLimits/read", json!({}))
            .await?;
        Ok(account_with_limits(id, &self.auth_for(id).await?, &limits))
    }
    pub async fn consume(
        &self,
        id: &str,
        credit: &str,
        key: &str,
        account_key: &str,
    ) -> Result<Value> {
        if credit.is_empty()
            || key.len() != 36
            || key.chars().any(|c| !c.is_ascii_hexdigit() && c != '-')
        {
            return Err("请选择重置卡后重试".into());
        }
        // Forward retries with the same key even if the credit was already
        // consumed: the official service owns redemption and idempotency.
        self.operation(
            id,
            "account/rateLimitResetCredit/consume",
            json!({"creditId":credit,"idempotencyKey":key,"__deckAccountKey":account_key}),
        )
        .await
    }
}
fn account_with_limits(id: &str, auth: &Value, data: &Value) -> Value {
    let mut account = metadata(id, auth);
    let mut windows = vec![];
    let limits: Vec<(&str, &Value)> = data["rateLimitsByLimitId"]
        .as_object()
        .map(|m| m.iter().map(|(id, limit)| (id.as_str(), limit)).collect())
        .unwrap_or_else(|| vec![("codex", &data["rateLimits"])]);
    let mut remaining: Option<f64> = None;
    let mut reset = 0;
    let mut incomplete = false;
    let mut plan_type = None;
    for (map_id, limit) in limits {
        let limit_id = limit["limitId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .unwrap_or(map_id);
        if limit_id == "codex" {
            plan_type = limit["planType"].as_str();
        }
        for name in ["primary", "secondary"] {
            let window = &limit[name];
            if !window.is_object() {
                continue;
            }
            let used = window["usedPercent"]
                .as_f64()
                .filter(|v| v.is_finite() && (0.0..=100.0).contains(v));
            let left = used.map(|v| 100. - v);
            let at = window["resetsAt"].as_u64();
            if limit_id == "codex" {
                if let (Some(left), Some(at)) = (left, at) {
                    if remaining.is_none_or(|v| left < v) {
                        remaining = Some(left);
                        reset = at;
                    }
                } else {
                    incomplete = true;
                }
            }
            windows.push(json!({"limitId":limit_id,"limitName":limit["limitName"].as_str(),"planType":limit["planType"].as_str(),"window":name,"usedPercent":used,"remainingPercent":left,"resetsAt":at,"windowSeconds":window["windowDurationMins"].as_u64().filter(|v|*v>0).and_then(|v|v.checked_mul(60))}));
        }
    }
    let credits:Vec<_>=data["rateLimitResetCredits"]["credits"].as_array().into_iter().flatten().filter(|c|!text(c,"id").is_empty()).map(|c|json!({"id":c["id"],"expiresAt":c["expiresAt"],"title":c["title"].as_str().unwrap_or("额度重置卡"),"status":c["status"]})).collect();
    let checked = (millis() / 1000) as u64;
    account["quotaDetails"] = json!({"source":"codex-app-server","checkedAt":checked,"httpStatus":200,"planType":plan_type,"windows":windows,"availableResetCredits":data["rateLimitResetCredits"]["availableCount"],"resetCredits":credits});
    if let Some(left) = remaining.filter(|_| !incomplete) {
        account["quota"] = json!({"remainingPercent":left,"resetsAt":reset,"checkedAt":checked});
    }
    account
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quota_windows_follow_the_response_instead_of_the_plan() {
        for plan in ["plus", "pro", "future-plan"] {
            for short in [
                Value::Null,
                json!({"usedPercent":20,"resetsAt":200,"windowDurationMins":300}),
            ] {
                let account = account_with_limits(
                    "official-chatgpt",
                    &json!({}),
                    &json!({
                        "rateLimitsByLimitId":{"codex":{"planType":plan,"primary":short,
                            "secondary":{"usedPercent":40,"resetsAt":900,"windowDurationMins":10080}}}
                    }),
                );
                let details = &account["quotaDetails"];
                let windows = details["windows"].as_array().unwrap();
                assert_eq!(details["planType"], plan);
                assert_eq!(windows.len(), if short.is_null() { 1 } else { 2 });
                assert_eq!(windows.last().unwrap()["windowSeconds"], 604800);
                assert_eq!(account["quota"]["remainingPercent"], 60.);
            }
        }
    }

    #[test]
    fn authoritative_empty_windows_do_not_revive_the_legacy_bucket() {
        let legacy = json!({"planType":"plus","primary":{"usedPercent":5,"resetsAt":200,"windowDurationMins":300}});
        let account = account_with_limits(
            "official-chatgpt",
            &json!({}),
            &json!({
                "rateLimits":legacy,"rateLimitsByLimitId":{}
            }),
        );
        assert_eq!(account["quotaDetails"]["windows"], json!([]));
        assert!(account["quotaDetails"]["planType"].is_null());
        assert!(account.get("quota").is_none());
        let legacy_only = account_with_limits(
            "official-chatgpt",
            &json!({}),
            &json!({"rateLimits":legacy}),
        );
        assert_eq!(
            legacy_only["quotaDetails"]["windows"][0]["windowSeconds"],
            18000
        );
    }

    #[test]
    fn extra_buckets_keep_their_identity_without_depleting_the_general_quota() {
        let account = account_with_limits(
            "official-chatgpt",
            &json!({}),
            &json!({
                "rateLimitsByLimitId":{
                    "codex":{"planType":"pro","primary":{"usedPercent":20,"resetsAt":200,"windowDurationMins":15}},
                    "special":{"limitName":"Special model","planType":"future-plan","primary":{"usedPercent":100,"resetsAt":300,"windowDurationMins":60}}
                }
            }),
        );
        assert_eq!(account["quota"]["remainingPercent"], 80.);
        assert_eq!(account["quotaDetails"]["planType"], "pro");
        let windows = account["quotaDetails"]["windows"].as_array().unwrap();
        let special = windows.iter().find(|w| w["limitId"] == "special").unwrap();
        assert_eq!(special["limitName"], "Special model");
        assert_eq!(special["planType"], "future-plan");
    }

    #[test]
    fn unknown_fields_stay_unknown_and_oversized_durations_do_not_overflow() {
        let account = account_with_limits(
            "official-chatgpt",
            &json!({}),
            &json!({
                "rateLimits":{"primary":{"usedPercent":101,"windowDurationMins":u64::MAX},
                    "secondary":{"usedPercent":20,"resetsAt":900,"windowDurationMins":0}}
            }),
        );
        assert!(account.get("quota").is_none());
        assert!(account["quotaDetails"]["planType"].is_null());
        for window in account["quotaDetails"]["windows"].as_array().unwrap() {
            assert!(window["windowSeconds"].is_null());
        }
    }

    #[test]
    fn classify_attempt_maps_source_and_os_code_to_pinpoint_diagnosis() {
        let mk =
            |stage: &'static str, os_code: Option<i32>, stderr_tail: &str| CandidateAttemptError {
                stage,
                io_kind: None,
                os_code,
                message: "raw".into(),
                stderr_tail: stderr_tail.into(),
            };
        #[cfg(windows)]
        {
            assert_eq!(
                classify_attempt("windowsapps-msix", &mk("spawn", Some(5), "")).0,
                "msix_permission"
            );
            assert_eq!(
                classify_attempt("desktop-app", &mk("spawn", Some(225), "")).0,
                "security_blocked"
            );
            assert_eq!(
                classify_attempt("path-bin", &mk("spawn", Some(5), "")).0,
                "permission_denied"
            );
        }
        #[cfg(unix)]
        {
            assert_eq!(
                classify_attempt("desktop-app", &mk("spawn", Some(libc::EPERM), "")).0,
                "security_blocked"
            );
            assert_eq!(
                classify_attempt("path-bin", &mk("spawn", Some(libc::EACCES), "")).0,
                "permission_denied"
            );
            assert_eq!(
                classify_attempt("path-bin", &mk("spawn", Some(libc::ENOEXEC), "")).0,
                "invalid_binary"
            );
            assert_eq!(
                classify_attempt("path-bin", &mk("spawn", Some(libc::EIO), "")).0,
                "process_failed"
            );
        }
        #[cfg(target_os = "macos")]
        {
            assert_eq!(
                classify_attempt("desktop-app", &mk("spawn", Some(86), "")).0,
                "invalid_binary"
            );
        }
        assert_eq!(
            classify_attempt("manual", &mk("spawn", Some(2), "")).0,
            "invalid_binary"
        );
        assert_eq!(
            classify_attempt(
                "path-bin",
                &mk(
                    "initialize",
                    None,
                    "error: unrecognized subcommand 'app-server'"
                )
            )
            .0,
            "outdated_cli"
        );
    }

    #[test]
    fn classify_rpc_error_distinguishes_network_auth_rate_limit_and_protocol() {
        let (msg, diag) = classify_rpc_error(&json!({
            "code": -32603,
            "message": "error sending request for url (https://chatgpt.com/backend-api/wham/usage): operation timed out"
        }));
        assert!(msg.contains("网络或代理"), "got {msg}");
        assert_eq!(diag["code"], -32603);
        assert!(diag["message"].as_str().unwrap().contains("timed out"));

        let (msg, diag) = classify_rpc_error(&json!({
            "code": -32603,
            "message": "HTTP 401 Unauthorized: Bearer eyJhbGciOiJIUzI1NiJ9.payload123456.sig123456"
        }));
        assert!(msg.contains("登录已失效"), "got {msg}");
        assert!(!diag["message"].as_str().unwrap().contains("payload123456"));

        let (msg, _) = classify_rpc_error(&json!({
            "code": -32603,
            "message": "429 Too Many Requests"
        }));
        assert!(msg.contains("频繁"), "got {msg}");

        let (msg, _) = classify_rpc_error(&json!({
            "code": -32601,
            "message": "Method not found"
        }));
        assert!(msg.contains("更新官方客户端"), "got {msg}");

        let (msg, _) = classify_rpc_error(&json!({
            "code": -32603,
            "message": "unexpected internal failure"
        }));
        assert!(
            msg.contains("-32603") && !msg.contains("更新官方客户端"),
            "got {msg}"
        );
    }
}
