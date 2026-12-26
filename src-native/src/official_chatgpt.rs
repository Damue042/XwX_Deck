//! Read the client's official account without importing, refreshing or rewriting its credentials.
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

pub(super) fn backend_subscription(provider: &Provider) -> bool {
    provider.official
        && provider.oauth
        && reqwest::Url::parse(&provider.base_url)
            .is_ok_and(|url| url.host_str() == Some("chatgpt.com"))
}

// The backend interprets Codex's private `version` header as a model gate.
// An actual 0.147 request succeeds with identical auth/body/User-Agent when
// that metadata is omitted. Keep the real client identity; never forge a newer
// version or retry a generation. Custom OAuth/API endpoints retain their header.
pub(super) fn omit_client_version(provider: &Provider, name: &str) -> bool {
    name == "version"
        && provider.oauth
        && (provider.official || official_accounts::is_official(&provider.subscription_account_id))
        && reqwest::Url::parse(&provider.base_url)
            .is_ok_and(|url| url.host_str() == Some("chatgpt.com"))
}

pub(super) fn authorization(
    provider: &Provider,
    incoming: Option<&str>,
    third_party_tokens: &[String],
) -> Option<String> {
    // A long-lived CLI can retain the previous service's Key after a switch.
    // Replace only an exact known Key; keep refreshed official client tokens.
    let stale = backend_subscription(provider)
        && incoming
            .and_then(|value| value.strip_prefix("Bearer "))
            .is_some_and(|token| third_party_tokens.iter().any(|known| known == token));
    let configured_client_key = provider.id == "client-codex" && !provider.bearer_token.is_empty();
    if provider.official && !stale && !configured_client_key {
        if let Some(value) = incoming {
            return Some(value.into());
        }
    }
    (!provider.bearer_token.is_empty()).then(|| format!("Bearer {}", provider.bearer_token))
}

pub(crate) struct ReadAccount {
    auth_path: PathBuf,
    usage_url: String,
    cache_root: PathBuf,
}

impl ReadAccount {
    pub(super) fn new(home: PathBuf, usage_url: String, cache_root: PathBuf) -> Self {
        Self {
            auth_path: home.join("auth.json"),
            usage_url,
            cache_root,
        }
    }

    pub fn cached(self) -> Result<Value> {
        let auth: Value = read(&self.auth_path)?
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|_| "官方登录文件无法读取，请在 ChatGPT 中检查登录后重试")?
            .unwrap_or(Value::Null);
        let mut account = official_accounts::metadata("official-chatgpt", &auth);
        official_usage_cache::apply(&self.cache_root, &mut account);
        Ok(account)
    }

    pub async fn execute(self) -> Result<Value> {
        let source = read(&self.auth_path)?;
        let auth: Value = source
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|_| "官方登录文件无法读取，请在 ChatGPT 中检查登录后重试")?
            .unwrap_or(Value::Null);
        let token = auth["tokens"]["access_token"]
            .as_str()
            .filter(|s| !s.is_empty());
        // The ID token is display metadata only. Never derive routing headers from unverified claims.
        let identity = auth["tokens"]["id_token"]
            .as_str()
            .and_then(|s| s.split('.').nth(1))
            .and_then(|s| URL_SAFE_NO_PAD.decode(s).ok())
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .unwrap_or(Value::Null);
        let mut account = json!({"id":"official-chatgpt","accountKey":official_accounts::account_key(&auth),"label":identity["name"].as_str().filter(|s|!s.trim().is_empty()).or_else(||identity["email"].as_str()).unwrap_or("ChatGPT"),"platform":"chatgpt","authKind":"official","externalLogin":true,
            "email":identity["email"].as_str().unwrap_or(""),
            "status":if token.is_some(){"connected"}else{"signed-out"}});
        let Some(token) = token else {
            official_usage_cache::forget(&self.cache_root, "official-chatgpt");
            account["quotaError"] = json!("请先在 ChatGPT 或 Codex CLI 中登录，完成后刷新");
            return Ok(account);
        };
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| "无法初始化官方额度查询")?;
        let mut request = client
            .get(&self.usage_url)
            .bearer_auth(token)
            .header("user-agent", "XwX-Deck/1.1.7");
        if let Some(id) = auth["tokens"]["account_id"]
            .as_str()
            .or_else(|| auth["account_id"].as_str())
            .filter(|s| !s.is_empty())
        {
            request = request.header("ChatGPT-Account-Id", id);
        }
        let checked = (millis() / 1000) as u64;
        let result = async {
            let response = request.send().await.map_err(|_| "读取官方额度失败，请检查网络后重试".to_string())?;
            let status = response.status().as_u16();
            account["quotaDetails"] = json!({"source":"chatgpt-wham","checkedAt":checked,"httpStatus":status,"windows":[]});
            if !response.status().is_success() {
                return Err(if status == 401 {
                    "官方登录暂时未通过验证（HTTP 401），请在 ChatGPT 中确认登录后刷新".into()
                } else { format!("读取官方额度失败（HTTP {status}），请稍后重试") });
            }
            let data = response.json::<Value>().await.map_err(|_| "官方额度响应无法识别，请重试".to_string())?;
            let (mut details, quota) = chatgpt_usage::parse(&data);
            details["checkedAt"] = json!(checked);
            account["quotaDetails"] = details;
            if let Some((remaining, reset)) = quota {
                account["quota"] = json!({"remainingPercent":remaining,"resetsAt":reset,"checkedAt":checked});
            } else {
                return Err("官方暂未返回完整额度，请稍后刷新或查看官方用量页".into());
            }
            Ok::<(), String>(())
        }.await;
        // A user may log in to a different account while this request is in flight.
        if read(&self.auth_path)? != source {
            return Err("官方登录已变化，请刷新以读取当前账号额度".into());
        }
        if account["quotaDetails"]["httpStatus"] == 200 {
            official_usage_cache::store(&self.cache_root, &account);
        } else if [json!(401), json!(403)].contains(&account["quotaDetails"]["httpStatus"]) {
            official_usage_cache::forget(&self.cache_root, "official-chatgpt");
        } else {
            official_usage_cache::apply(&self.cache_root, &mut account);
        }
        if let Err(error) = result {
            account["quotaError"] = json!(error);
        }
        Ok(account)
    }
}

static REMINDER_ACCESS: std::sync::Mutex<()> = std::sync::Mutex::new(());
const RESET_DRIFT_TOLERANCE_SECS: u64 = 120;
const FALLBACK_COOLDOWN_SECS: u64 = 18_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReminderCopy {
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) primary_action: String,
    pub(crate) open_action: String,
}

pub(crate) fn reminder_copy(language: &str, provider_name: &str) -> ReminderCopy {
    let provider = if provider_name.trim().is_empty() {
        match language {
            "zh-TW" => "第三方服務",
            "en" => "third-party service",
            "ja" => "サードパーティサービス",
            "ko" => "타사 서비스",
            "fr" => "service tiers",
            "de" => "Drittanbieterdienst",
            "es" => "servicio de terceros",
            "pt-BR" => "serviço de terceiros",
            _ => "第三方服务",
        }
    } else {
        provider_name.trim()
    };
    let (title, body_template, primary, open) = match language {
        "zh-TW" => (
            "ChatGPT 官方額度已用完，可能無法傳送訊息",
            "目前實際使用 {0}。關閉「保留官方登入」並重新啟動 ChatGPT 即可繼續傳送，不會刪除登入憑證。",
            "立即關閉",
            "開啟 XwX Deck",
        ),
        "en" => (
            "ChatGPT official quota exhausted; sending may be blocked",
            "Currently using {0}. Turn off Keep official sign-in and restart ChatGPT to keep sending without deleting credentials.",
            "Turn off now",
            "Open XwX Deck",
        ),
        "ja" => (
            "ChatGPT 公式クォータを使い切ったため送信できない場合があります",
            "現在は {0} を使用中です。「公式サインインを保持する」をオフにして ChatGPT を再起動すると、認証情報を削除せず送信を続けられます。",
            "今すぐオフ",
            "XwX Deck を開く",
        ),
        "ko" => (
            "ChatGPT 공식 할당량이 소진되어 메시지를 보낼 수 없을 수 있습니다",
            "현재 {0}을(를) 사용 중입니다. '공식 로그인 유지'를 끄고 ChatGPT를 다시 시작하면 로그인 자격 증명을 삭제하지 않고 계속 보낼 수 있습니다.",
            "지금 끄기",
            "XwX Deck 열기",
        ),
        "fr" => (
            "Quota officiel ChatGPT épuisé, l'envoi peut être bloqué",
            "Service actuellement utilisé : {0}. Désactivez Conserver la connexion officielle puis redémarrez ChatGPT pour continuer sans supprimer vos identifiants.",
            "Désactiver",
            "Ouvrir XwX Deck",
        ),
        "de" => (
            "Offizielles ChatGPT-Kontingent erschöpft, Senden ggf. blockiert",
            "Aktuell genutzt: {0}. Deaktiviere „Offizielle Anmeldung behalten“ und starte ChatGPT neu, um weiterzusenden, ohne Zugangsdaten zu löschen.",
            "Jetzt deaktivieren",
            "XwX Deck öffnen",
        ),
        "es" => (
            "Cuota oficial de ChatGPT agotada; el envío puede bloquearse",
            "Actualmente usas {0}. Desactiva Mantener inicio de sesión oficial y reinicia ChatGPT para seguir enviando sin borrar credenciales.",
            "Desactivar ahora",
            "Abrir XwX Deck",
        ),
        "pt-BR" => (
            "Cota oficial do ChatGPT esgotada; o envio pode ser bloqueado",
            "Atualmente usando {0}. Desative Manter login oficial e reinicie o ChatGPT para continuar enviando sem apagar credenciais.",
            "Desativar agora",
            "Abrir XwX Deck",
        ),
        _ => (
            "ChatGPT 官方额度已用完，可能无法发送消息",
            "当前实际使用 {0}。关闭「保留官方登录」并重启 ChatGPT 即可继续发送，不会删除登录凭据。",
            "立即关闭",
            "打开 XwX Deck",
        ),
    };
    ReminderCopy {
        title: title.into(),
        body: body_template.replace("{0}", provider),
        primary_action: primary.into(),
        open_action: open.into(),
    }
}

pub(crate) fn disabled_copy(language: &str) -> (&'static str, &'static str) {
    match language {
        "zh-TW" => (
            "已關閉保留官方登入",
            "官方登入憑證已保留，請重新啟動 ChatGPT 後繼續傳送。",
        ),
        "en" => (
            "Official sign-in preservation disabled",
            "Official sign-in credentials are preserved. Restart ChatGPT to continue sending.",
        ),
        "ja" => (
            "公式サインインの保持が無効になりました",
            "公式サインインの認証情報は保持されています。ChatGPT を再起動してから送信を続けてください。",
        ),
        "ko" => (
            "공식 로그인 보존이 비활성화되었습니다",
            "공식 로그인 자격 증명은 그대로 유지됩니다. ChatGPT를 다시 시작한 뒤 계속 보내세요.",
        ),
        "fr" => (
            "Préservation de la connexion officielle désactivée",
            "Vos identifiants officiels sont conservés. Redémarrez ChatGPT pour continuer à envoyer.",
        ),
        "de" => (
            "Beibehaltung der offiziellen Anmeldung deaktiviert",
            "Offizielle Zugangsdaten bleiben erhalten. Starte ChatGPT neu, um weiterzusenden.",
        ),
        "es" => (
            "Preservación del inicio de sesión oficial deshabilitada",
            "Las credenciales oficiales se conservan. Reinicia ChatGPT para seguir enviando.",
        ),
        "pt-BR" => (
            "Preservação de login oficial desativada",
            "As credenciais oficiais foram mantidas. Reinicie o ChatGPT para continuar enviando.",
        ),
        _ => (
            "已关闭保留官方登录",
            "官方登录凭据已保留，请重启 ChatGPT 后继续发送。",
        ),
    }
}

/// Strictly evaluates confirmed official quota exhaustion from a valid WHAM
/// response/cache. Unknown, network errors, HTTP non-200, model-specific limits
/// and already-expired windows never report exhaustion.
pub(crate) fn evaluate_exhaustion(account: &Value, now_sec: u64) -> Option<(String, Option<u64>)> {
    if account["status"] != "connected" {
        return None;
    }
    let account_key = text(account, "accountKey");
    if account_key.is_empty() || account_key == storage::digest(b"\0\0") {
        return None;
    }
    let details = &account["quotaDetails"];
    if details["httpStatus"].as_u64() != Some(200) {
        return None;
    }
    let checked_at = details["checkedAt"].as_u64().unwrap_or(0);
    let fresh_without_reset = checked_at > 0 && now_sec.saturating_sub(checked_at) < 300;
    let codex_windows: Vec<&Value> = details["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|w| w["limitId"].as_str().unwrap_or("codex") == "codex")
        .collect();
    let active_windows: Vec<&Value> = codex_windows
        .iter()
        .copied()
        .filter(|w| {
            w["resetsAt"]
                .as_u64()
                .map_or(fresh_without_reset, |reset| reset > now_sec)
        })
        .collect();

    let mut zero_resets: Vec<u64> = Vec::new();
    let mut has_zero_remaining = false;
    let mut has_flag_blocked = false;
    for window in &active_windows {
        let remaining = window["remainingPercent"].as_f64();
        if remaining.is_some_and(|n| n.is_finite() && n <= 0.0) {
            has_zero_remaining = true;
            if let Some(reset) = window["resetsAt"].as_u64() {
                zero_resets.push(reset);
            }
        }
        if window["limitReached"] == true || window["allowed"] == false {
            has_flag_blocked = true;
        }
    }
    let top_disallowed = details["ordinaryUsageAllowed"] == false
        && (!active_windows.is_empty() || (codex_windows.is_empty() && fresh_without_reset));

    if !has_zero_remaining && !has_flag_blocked && !top_disallowed {
        return None;
    }
    let reset_at = if !zero_resets.is_empty() {
        // When specific windows hit 0%, the account remains blocked until the
        // longest exhausted window resets (e.g., 5h only -> 5h reset; 7d -> 7d reset).
        zero_resets.into_iter().max()
    } else {
        // Blocked by server flag without 0% window value: fall back to the
        // earliest unexpired codex window reset.
        active_windows
            .iter()
            .filter_map(|w| w["resetsAt"].as_u64())
            .min()
    };
    Some((account_key.to_owned(), reset_at))
}

fn reminder_ledger_path(root: &Path) -> PathBuf {
    root.join("official-quota-reminder.json")
}

fn load_reminder_ledger(root: &Path) -> Value {
    let path = reminder_ledger_path(root);
    if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
        return json!({"version":1,"accounts":{}});
    }
    read(&path)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(|v| v["version"] == 1 && v["accounts"].is_object())
        .unwrap_or_else(|| json!({"version":1,"accounts":{}}))
}

pub(crate) fn is_cycle_reminded(
    root: &Path,
    account_key: &str,
    reset_at: Option<u64>,
    now_sec: u64,
) -> bool {
    if account_key.is_empty() {
        return true;
    }
    let Ok(_guard) = REMINDER_ACCESS.lock() else {
        return true;
    };
    let ledger = load_reminder_ledger(root);
    let entry = &ledger["accounts"][account_key];
    if !entry.is_object() {
        return false;
    }
    match (entry["resetAt"].as_u64(), reset_at) {
        (Some(prev), Some(curr)) => curr <= prev.saturating_add(RESET_DRIFT_TOLERANCE_SECS),
        _ => {
            let reminded_at = entry["remindedAt"].as_u64().unwrap_or(0);
            reminded_at > 0 && now_sec.saturating_sub(reminded_at) < FALLBACK_COOLDOWN_SECS
        }
    }
}

pub(crate) fn mark_cycle_reminded(
    root: &Path,
    account_key: &str,
    reset_at: Option<u64>,
    now_sec: u64,
    dismissed: bool,
) {
    if account_key.is_empty() || account_key == storage::digest(b"\0\0") {
        return;
    }
    let Ok(_guard) = REMINDER_ACCESS.lock() else {
        return;
    };
    let path = reminder_ledger_path(root);
    if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
        return;
    }
    let mut ledger = load_reminder_ledger(root);
    let prev = &ledger["accounts"][account_key];
    let effective_reset = match (prev["resetAt"].as_u64(), reset_at) {
        (Some(old), Some(new)) if new <= old.saturating_add(RESET_DRIFT_TOLERANCE_SECS) => {
            Some(old.max(new))
        }
        (_, Some(new)) => Some(new),
        (Some(old), None) if old > now_sec => Some(old),
        _ => None,
    };
    let prev_dismissed = prev["dismissed"].as_bool().unwrap_or(false)
        && match (prev["resetAt"].as_u64(), reset_at) {
            (Some(old), Some(new)) => new <= old.saturating_add(RESET_DRIFT_TOLERANCE_SECS),
            _ => true,
        };
    ledger["accounts"][account_key] = json!({
        "resetAt": effective_reset,
        "remindedAt": now_sec,
        "dismissed": dismissed || prev_dismissed,
    });
    let _ = write(&path, &ledger.to_string());
}

pub(crate) fn reminder_payload(
    account_key: &str,
    reset_at: Option<u64>,
    provider_name: &str,
    language: &str,
) -> Value {
    let copy = reminder_copy(language, provider_name);
    json!({
        "accountKey": account_key,
        "resetAt": reset_at,
        "providerName": provider_name,
        "title": copy.title,
        "body": copy.body,
        "primaryAction": copy.primary_action,
        "openAction": copy.open_action,
    })
}

#[cfg(test)]
mod reminder_tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "xwx-quota-reminder-{name}-{}-{}",
            std::process::id(),
            millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn exhaustion_requires_confirmed_codex_limit_and_picks_blocking_window() {
        let now = 1_800_000_000u64;
        // 5h exhausted (T+3600), 7d still 60% remaining (T+604800) -> blocking reset is 5h.
        let five_hour_blocked = json!({
            "status": "connected",
            "accountKey": "acct-1",
            "quotaDetails": {
                "httpStatus": 200,
                "checkedAt": now,
                "ordinaryUsageAllowed": false,
                "windows": [
                    {"limitId":"codex","window":"primary_window","remainingPercent":0.0,"resetsAt":now+3600,"allowed":false,"limitReached":true},
                    {"limitId":"codex","window":"secondary_window","remainingPercent":60.0,"resetsAt":now+604800,"allowed":false,"limitReached":true}
                ]
            }
        });
        assert_eq!(
            evaluate_exhaustion(&five_hour_blocked, now),
            Some(("acct-1".into(), Some(now + 3600)))
        );

        // Weekly exhausted -> blocking reset is 7d.
        let weekly_blocked = json!({
            "status": "connected",
            "accountKey": "acct-1",
            "quotaDetails": {
                "httpStatus": 200,
                "checkedAt": now,
                "ordinaryUsageAllowed": false,
                "windows": [
                    {"limitId":"codex","window":"primary_window","remainingPercent":40.0,"resetsAt":now+3600,"allowed":false,"limitReached":true},
                    {"limitId":"codex","window":"secondary_window","remainingPercent":0.0,"resetsAt":now+604800,"allowed":false,"limitReached":true}
                ]
            }
        });
        assert_eq!(
            evaluate_exhaustion(&weekly_blocked, now),
            Some(("acct-1".into(), Some(now + 604800)))
        );

        // Model-specific additional limit only -> NOT account exhaustion.
        let model_only = json!({
            "status": "connected",
            "accountKey": "acct-1",
            "quotaDetails": {
                "httpStatus": 200,
                "checkedAt": now,
                "ordinaryUsageAllowed": true,
                "windows": [
                    {"limitId":"codex","window":"primary_window","remainingPercent":50.0,"resetsAt":now+3600,"allowed":true,"limitReached":false},
                    {"limitId":"specific-model","window":"primary_window","remainingPercent":0.0,"resetsAt":now+1800,"allowed":false,"limitReached":true}
                ]
            }
        });
        assert_eq!(evaluate_exhaustion(&model_only, now), None);

        // Expired window or non-200 error or signed-out -> NEVER report exhaustion.
        for non_exhausted in [
            json!({"status":"connected","accountKey":"acct-1","quotaDetails":{"httpStatus":401,"windows":[]}}),
            json!({"status":"connected","accountKey":"acct-1","quotaDetails":{"httpStatus":500,"ordinaryUsageAllowed":false,"windows":[]}}),
            json!({"status":"signed-out","accountKey":"acct-1","quotaDetails":{"httpStatus":200,"ordinaryUsageAllowed":false,"windows":[]}}),
            json!({"status":"connected","accountKey":"acct-1","quotaDetails":{"httpStatus":200,"checkedAt":now-600,"ordinaryUsageAllowed":false,"windows":[
                {"limitId":"codex","window":"primary_window","remainingPercent":0.0,"resetsAt":now-10,"allowed":false,"limitReached":true}
            ]}}),
        ] {
            assert_eq!(evaluate_exhaustion(&non_exhausted, now), None);
        }
    }

    #[test]
    fn dedup_tolerates_reset_jitter_and_triggers_once_per_cycle() {
        let root = temp_root("dedup");
        let now = 1_800_000_000u64;
        let reset = now + 3600;
        assert!(!is_cycle_reminded(&root, "acct-1", Some(reset), now));
        mark_cycle_reminded(&root, "acct-1", Some(reset), now, false);
        // Exact same reset or +/- jitter within 2 minutes -> still suppressed.
        assert!(is_cycle_reminded(&root, "acct-1", Some(reset), now + 60));
        assert!(is_cycle_reminded(
            &root,
            "acct-1",
            Some(reset + 45),
            now + 600
        ));
        assert!(is_cycle_reminded(
            &root,
            "acct-1",
            Some(reset - 30),
            now + 600
        ));
        // Different account -> not suppressed.
        assert!(!is_cycle_reminded(&root, "acct-2", Some(reset), now + 60));
        // Genuine next exhaustion cycle (e.g., 5h later) -> allowed once again.
        let next_reset = reset + 18_000;
        assert!(!is_cycle_reminded(
            &root,
            "acct-1",
            Some(next_reset),
            reset + 100
        ));
        mark_cycle_reminded(&root, "acct-1", Some(next_reset), reset + 100, true);
        assert!(is_cycle_reminded(
            &root,
            "acct-1",
            Some(next_reset + 20),
            reset + 200
        ));
        // Persisted file never stores credentials or emails.
        let disk = fs::read_to_string(reminder_ledger_path(&root)).unwrap();
        assert!(disk.contains("acct-1"));
        assert!(!disk.contains("Bearer"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reminder_copy_covers_all_supported_languages_with_provider_name() {
        for lang in [
            "zh-CN", "zh-TW", "en", "ja", "ko", "fr", "de", "es", "pt-BR",
        ] {
            let copy = reminder_copy(lang, "Acme Gateway");
            assert!(!copy.title.is_empty());
            assert!(
                copy.body.contains("Acme Gateway"),
                "missing provider for {lang}"
            );
            assert!(!copy.body.contains('·'), "middle dot forbidden for {lang}");
            assert!(!copy.primary_action.is_empty());
            assert!(!copy.open_action.is_empty());
            let (done_title, done_body) = disabled_copy(lang);
            assert!(!done_title.is_empty());
            assert!(!done_body.is_empty());
            assert!(done_body.contains("ChatGPT"));
        }
    }
}

#[cfg(test)]
mod transport_tests {
    use super::*;

    #[test]
    fn official_switch_replaces_only_a_known_third_party_key() {
        let mut provider = Provider {
            official: true,
            oauth: true,
            base_url: "https://chatgpt.com/backend-api".into(),
            bearer_token: "saved-official-oauth".into(),
            ..Provider::default()
        };
        let known = vec!["old-api-key".into()];
        assert_eq!(
            authorization(&provider, Some("Bearer old-api-key"), &known).as_deref(),
            Some("Bearer saved-official-oauth")
        );
        assert_eq!(
            authorization(&provider, Some("Bearer refreshed-official-oauth"), &known).as_deref(),
            Some("Bearer refreshed-official-oauth")
        );
        provider.base_url = "https://custom.example/backend-api".into();
        assert_eq!(
            authorization(&provider, Some("Bearer old-api-key"), &known).as_deref(),
            Some("Bearer old-api-key")
        );
        provider.official = false;
        assert_eq!(
            authorization(&provider, Some("Bearer unrelated"), &known).as_deref(),
            Some("Bearer saved-official-oauth")
        );
    }

    #[test]
    fn private_client_version_is_omitted_only_for_the_official_backend() {
        let mut p = Provider {
            official: true,
            oauth: true,
            base_url: "https://chatgpt.com/backend-api".into(),
            ..Provider::default()
        };
        assert!(omit_client_version(&p, "version"));
        for header in [
            "user-agent",
            "authorization",
            "chatgpt-account-id",
            "originator",
        ] {
            assert!(!omit_client_version(&p, header));
        }
        for base in [
            "https://chatgpt.com.example.org/backend-api",
            "https://custom.example/backend-api",
            "https://api.openai.com/v1",
        ] {
            p.base_url = base.into();
            assert!(!omit_client_version(&p, "version"));
        }
        p.base_url = "https://chatgpt.com/backend-api".into();
        p.oauth = false;
        assert!(!omit_client_version(&p, "version"));
        p.oauth = true;
        p.official = false;
        assert!(!omit_client_version(&p, "version"));
        p.subscription_account_id = "official-chatgpt".into();
        assert!(omit_client_version(&p, "version"));
        p.subscription_account_id = "official-chatgpt-second".into();
        assert!(omit_client_version(&p, "version"));
        p.base_url = "https://custom.example/backend-api".into();
        assert!(!omit_client_version(&p, "version"));
    }
}
