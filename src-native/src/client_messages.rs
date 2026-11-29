//! Error text that clients print as is. Keep one short step per line and put
//! the provider's own words last.
use super::routing_errors::quota_error;
use super::*;

pub(super) fn language(store: &storage::Store) -> String {
    store
        .lock()
        .map(|store| store.language.clone())
        .unwrap_or_else(|_| crate::language::system_language())
}

// Order: zh-CN, zh-TW, en, ja, ko, fr, de, es, pt-BR.
type Text = [&'static str; 9];

fn pick(language: &str, text: &Text) -> &'static str {
    let index = match language {
        "zh-TW" => 1,
        "en" => 2,
        "ja" => 3,
        "ko" => 4,
        "fr" => 5,
        "de" => 6,
        "es" => 7,
        "pt-BR" => 8,
        _ => 0,
    };
    text[index]
}

fn compose(language: &str, lines: &[&Text], values: &[(&str, &str)]) -> String {
    lines
        .iter()
        .map(|line| {
            let mut text = pick(language, line).to_string();
            for (key, value) in values {
                text = text.replace(&format!("{{{key}}}"), value);
            }
            text
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// The last line holds one line of outside text, such as the provider's message.
fn last_line(mut message: String, language: &str, prefix: &Text, detail: &str) -> String {
    let detail = detail.split_whitespace().collect::<Vec<_>>().join(" ");
    if !detail.is_empty() {
        message.push('\n');
        message.push_str(pick(language, prefix));
        message.extend(detail.chars().take(500));
    }
    message
}

pub(super) fn host(endpoint: &str) -> String {
    reqwest::Url::parse(endpoint)
        .ok()
        .and_then(|url| {
            let host = url.host_str()?.to_string();
            Some(match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host,
            })
        })
        .unwrap_or_else(|| "?".into())
}

fn service_name(provider: &Provider, endpoint: &str) -> String {
    if provider.display_name.trim().is_empty() {
        host(endpoint)
    } else {
        provider.display_name.clone()
    }
}

const PROVIDER_MESSAGE: Text = [
    "服务商原文：",
    "服務商原文：",
    "Provider message: ",
    "サービス側の原文：",
    "서비스 원문: ",
    "Message du fournisseur : ",
    "Meldung des Anbieters: ",
    "Mensaje del proveedor: ",
    "Mensagem do provedor: ",
];
const DETAILS: Text = [
    "详情：",
    "詳情：",
    "Details: ",
    "詳細：",
    "세부 정보: ",
    "Détails : ",
    "Details: ",
    "Detalles: ",
    "Detalhes: ",
];

// Upstream connection.
const CONNECT_TITLE: Text = [
    "{service} 连接失败",
    "{service} 連線失敗",
    "Could not connect to {service}",
    "{service} に接続できませんでした",
    "{service}에 연결하지 못했습니다",
    "Impossible de se connecter à {service}",
    "Keine Verbindung zu {service}",
    "No se pudo conectar con {service}",
    "Não foi possível conectar a {service}",
];
const CONNECT_BODY: Text = [
    "Deck 没有连上 {host}，这次请求未完成，也没有自动重发。",
    "Deck 沒有連上 {host}，這次請求未完成，也沒有自動重送。",
    "Deck could not reach {host}. This request did not finish and was not retried.",
    "Deck は {host} に接続できませんでした。このリクエストは完了しておらず、自動再送もしていません。",
    "Deck이 {host}에 연결하지 못했습니다. 이 요청은 완료되지 않았고 자동으로 다시 보내지 않았습니다.",
    "Deck n'a pas pu joindre {host}. Cette requête n'a pas abouti et n'a pas été renvoyée.",
    "Deck konnte {host} nicht erreichen. Diese Anfrage wurde nicht abgeschlossen und nicht wiederholt.",
    "Deck no pudo llegar a {host}. Esta solicitud no terminó y no se reintentó.",
    "O Deck não conseguiu acessar {host}. Esta solicitação não terminou e não foi reenviada.",
];
const CONNECT_FIX: Text = [
    "处理：检查网络、代理和服务地址后重试。",
    "處理：檢查網路、代理和服務位址後重試。",
    "Fix: check the network, proxy and service URL, then try again.",
    "対処：ネットワーク、プロキシ、サービスの URL を確認してから再試行してください。",
    "해결: 네트워크, 프록시, 서비스 주소를 확인한 뒤 다시 시도하세요.",
    "Solution : vérifiez le réseau, le proxy et l'URL du service, puis réessayez.",
    "Lösung: Prüfen Sie Netzwerk, Proxy und Dienst-URL und versuchen Sie es erneut.",
    "Solución: revisa la red, el proxy y la URL del servicio y vuelve a intentarlo.",
    "Solução: verifique a rede, o proxy e a URL do serviço e tente novamente.",
];
const TIMEOUT_TITLE: Text = [
    "{service} 响应超时",
    "{service} 回應逾時",
    "{service} timed out",
    "{service} の応答がタイムアウトしました",
    "{service} 응답 시간이 초과되었습니다",
    "{service} n'a pas répondu à temps",
    "{service} hat nicht rechtzeitig geantwortet",
    "{service} no respondió a tiempo",
    "{service} não respondeu a tempo",
];
const TIMEOUT_BODY: Text = [
    "{host} 长时间没有响应，这次请求未完成，也没有自动重发。",
    "{host} 長時間沒有回應，這次請求未完成，也沒有自動重送。",
    "{host} did not respond in time. This request did not finish and was not retried.",
    "{host} から長時間応答がありません。このリクエストは完了しておらず、自動再送もしていません。",
    "{host}이(가) 오랫동안 응답하지 않았습니다. 이 요청은 완료되지 않았고 자동으로 다시 보내지 않았습니다.",
    "{host} n'a pas répondu à temps. Cette requête n'a pas abouti et n'a pas été renvoyée.",
    "{host} hat zu lange nicht geantwortet. Diese Anfrage wurde nicht abgeschlossen und nicht wiederholt.",
    "{host} no respondió a tiempo. Esta solicitud no terminó y no se reintentó.",
    "{host} não respondeu a tempo. Esta solicitação não terminou e não foi reenviada.",
];
const TIMEOUT_FIX: Text = [
    "处理：稍后重试；多次超时请检查网络和代理，或换用其他服务。",
    "處理：稍後重試；多次逾時請檢查網路和代理，或改用其他服務。",
    "Fix: try again later. If it keeps timing out, check the network and proxy, or use another service.",
    "対処：しばらくしてから再試行してください。繰り返す場合はネットワークとプロキシを確認するか、別のサービスを使ってください。",
    "해결: 잠시 후 다시 시도하세요. 계속 시간이 초과되면 네트워크와 프록시를 확인하거나 다른 서비스를 사용하세요.",
    "Solution : réessayez plus tard. Si cela se répète, vérifiez le réseau et le proxy, ou utilisez un autre service.",
    "Lösung: Versuchen Sie es später erneut. Wenn es weiter auftritt, prüfen Sie Netzwerk und Proxy oder nutzen Sie einen anderen Dienst.",
    "Solución: vuelve a intentarlo más tarde. Si se repite, revisa la red y el proxy o usa otro servicio.",
    "Solução: tente novamente mais tarde. Se continuar, verifique a rede e o proxy ou use outro serviço.",
];
const BUILD_TITLE: Text = [
    "{service} 的配置无法使用",
    "{service} 的設定無法使用",
    "{service} settings cannot be used",
    "{service} の設定を使用できません",
    "{service} 설정을 사용할 수 없습니다",
    "Les réglages de {service} sont inutilisables",
    "Die Einstellungen von {service} sind nicht verwendbar",
    "La configuración de {service} no se puede usar",
    "As configurações de {service} não podem ser usadas",
];
const BUILD_BODY: Text = [
    "Deck 无法生成发往 {host} 的请求，这次请求没有发出。",
    "Deck 無法產生傳往 {host} 的請求，這次請求沒有送出。",
    "Deck could not build the request to {host}, so it was not sent.",
    "Deck は {host} へのリクエストを作成できなかったため、送信していません。",
    "Deck이 {host}(으)로 보낼 요청을 만들지 못해 요청을 보내지 않았습니다.",
    "Deck n'a pas pu préparer la requête vers {host} ; elle n'a pas été envoyée.",
    "Deck konnte die Anfrage an {host} nicht erstellen; sie wurde nicht gesendet.",
    "Deck no pudo preparar la solicitud para {host}, así que no se envió.",
    "O Deck não conseguiu preparar a solicitação para {host}, então ela não foi enviada.",
];
const CHECK_SERVICE: Text = [
    "处理：在 Deck 的设置 > 模型配置中检查 {service} 的地址和 Key 后重试。",
    "處理：在 Deck 的設定 > 模型設定中檢查 {service} 的位址和 Key 後重試。",
    "Fix: check the URL and key of {service} in Deck Settings > Model settings, then try again.",
    "対処：Deck の 設定 > モデル設定 で {service} の URL とキーを確認してから再試行してください。",
    "해결: Deck 설정 > 모델 설정에서 {service}의 주소와 키를 확인한 뒤 다시 시도하세요.",
    "Solution : vérifiez l'URL et la clé de {service} dans Réglages > Réglages des modèles de Deck, puis réessayez.",
    "Lösung: Prüfen Sie URL und Schlüssel von {service} in Deck unter Einstellungen > Modelleinstellungen und versuchen Sie es erneut.",
    "Solución: revisa la URL y la clave de {service} en Ajustes > Configuración de modelos de Deck y vuelve a intentarlo.",
    "Solução: verifique a URL e a chave de {service} em Configurações > Configurações de modelos do Deck e tente novamente.",
];

pub(super) fn connection(
    language: &str,
    failure: upstream_diagnostics::Failure,
    provider: &Provider,
    endpoint: &str,
) -> String {
    let lines: [&Text; 3] = match failure {
        upstream_diagnostics::Failure::Timeout => [&TIMEOUT_TITLE, &TIMEOUT_BODY, &TIMEOUT_FIX],
        upstream_diagnostics::Failure::Build => [&BUILD_TITLE, &BUILD_BODY, &CHECK_SERVICE],
        upstream_diagnostics::Failure::Connect => [&CONNECT_TITLE, &CONNECT_BODY, &CONNECT_FIX],
    };
    compose(
        language,
        &lines,
        &[
            ("service", &service_name(provider, endpoint)),
            ("host", &host(endpoint)),
        ],
    )
}

// Trace turned off while a request was running.
const STOPPED_TITLE: Text = [
    "Trace 已关闭，这次请求没有完成",
    "Trace 已關閉，這次請求沒有完成",
    "Trace was turned off before this request finished",
    "Trace がオフになったため、このリクエストは完了していません",
    "Trace가 꺼져 이 요청이 완료되지 않았습니다",
    "Trace a été désactivé avant la fin de cette requête",
    "Trace wurde ausgeschaltet, bevor diese Anfrage fertig war",
    "Trace se desactivó antes de que terminara esta solicitud",
    "O Trace foi desativado antes de esta solicitação terminar",
];
const STOPPED_BODY: Text = [
    "Deck 已停止转发，这次请求没有自动重发。",
    "Deck 已停止轉送，這次請求沒有自動重送。",
    "Deck stopped forwarding and did not retry this request.",
    "Deck は転送を停止し、このリクエストを自動再送していません。",
    "Deck이 전달을 중지했으며 이 요청을 자동으로 다시 보내지 않았습니다.",
    "Deck a arrêté le transfert et n'a pas renvoyé cette requête.",
    "Deck hat die Weiterleitung beendet und diese Anfrage nicht wiederholt.",
    "Deck dejó de reenviar y no reintentó esta solicitud.",
    "O Deck parou de encaminhar e não reenviou esta solicitação.",
];
const STOPPED_FIX: Text = [
    "处理：重新发送这条消息。仍然失败时，完全退出并重新打开客户端。",
    "處理：重新傳送這則訊息。仍然失敗時，完全結束並重新開啟用戶端。",
    "Fix: send the message again. If it still fails, quit the client completely and reopen it.",
    "対処：メッセージを再送してください。それでも失敗する場合は、クライアントを完全に終了して再起動してください。",
    "해결: 메시지를 다시 보내세요. 그래도 실패하면 클라이언트를 완전히 종료한 뒤 다시 여세요.",
    "Solution : renvoyez le message. Si l'échec persiste, quittez complètement le client puis rouvrez-le.",
    "Lösung: Senden Sie die Nachricht erneut. Wenn es weiter fehlschlägt, beenden Sie den Client vollständig und öffnen Sie ihn erneut.",
    "Solución: vuelve a enviar el mensaje. Si sigue fallando, cierra el cliente por completo y vuelve a abrirlo.",
    "Solução: envie a mensagem novamente. Se ainda falhar, feche o cliente completamente e abra-o de novo.",
];

pub(super) fn trace_stopped(language: &str) -> String {
    compose(
        language,
        &[&STOPPED_TITLE, &STOPPED_BODY, &STOPPED_FIX],
        &[],
    )
}

// Subscription accounts.
const NO_ACCOUNT_TITLE: Text = [
    "没有可用的订阅账号",
    "沒有可用的訂閱帳號",
    "No subscription account is available",
    "使用できるサブスクリプションアカウントがありません",
    "사용 가능한 구독 계정이 없습니다",
    "Aucun compte d'abonnement disponible",
    "Kein Abonnementkonto verfügbar",
    "No hay ninguna cuenta de suscripción disponible",
    "Nenhuma conta de assinatura disponível",
];
const NO_ACCOUNT_BODY: Text = [
    "账号都已退出登录、额度用尽或被账号策略排除，这次请求没有发出。",
    "帳號都已登出、額度用盡或被帳號策略排除，這次請求沒有送出。",
    "Every account is signed out, out of quota or excluded by the account strategy, so this request was not sent.",
    "すべてのアカウントがログアウト済み、使用量の上限に到達済み、またはアカウント戦略で除外されているため、このリクエストは送信されませんでした。",
    "모든 계정이 로그아웃되었거나 사용량이 소진되었거나 계정 전략에서 제외되어 이 요청을 보내지 않았습니다.",
    "Tous les comptes sont déconnectés, à court de quota ou exclus par la stratégie de comptes ; cette requête n'a pas été envoyée.",
    "Alle Konten sind abgemeldet, ohne Kontingent oder durch die Kontostrategie ausgeschlossen; diese Anfrage wurde nicht gesendet.",
    "Todas las cuentas cerraron sesión, agotaron su cuota o están excluidas por la estrategia de cuentas, así que esta solicitud no se envió.",
    "Todas as contas saíram, esgotaram a cota ou foram excluídas pela estratégia de contas, então esta solicitação não foi enviada.",
];
const FIXED_TITLE: Text = [
    "固定使用的订阅账号不可用",
    "固定使用的訂閱帳號無法使用",
    "The fixed subscription account is unavailable",
    "固定のサブスクリプションアカウントを使用できません",
    "고정된 구독 계정을 사용할 수 없습니다",
    "Le compte d'abonnement fixe est indisponible",
    "Das feste Abonnementkonto ist nicht verfügbar",
    "La cuenta de suscripción fija no está disponible",
    "A conta de assinatura fixa não está disponível",
];
const FIXED_BODY: Text = [
    "账号策略固定使用这个账号，但它已退出登录或额度用尽，这次请求没有发出。",
    "帳號策略固定使用這個帳號，但它已登出或額度用盡，這次請求沒有送出。",
    "The account strategy always uses this account, but it is signed out or out of quota, so this request was not sent.",
    "アカウント戦略はこのアカウントに固定されていますが、ログアウト済みまたは使用量の上限に到達しているため、このリクエストは送信されませんでした。",
    "계정 전략이 이 계정으로 고정되어 있지만 로그아웃되었거나 사용량이 소진되어 이 요청을 보내지 않았습니다.",
    "La stratégie de comptes utilise toujours ce compte, mais il est déconnecté ou à court de quota ; cette requête n'a pas été envoyée.",
    "Die Kontostrategie nutzt immer dieses Konto, es ist aber abgemeldet oder ohne Kontingent; diese Anfrage wurde nicht gesendet.",
    "La estrategia de cuentas usa siempre esta cuenta, pero cerró sesión o agotó su cuota, así que esta solicitud no se envió.",
    "A estratégia de contas usa sempre esta conta, mas ela saiu ou esgotou a cota, então esta solicitação não foi enviada.",
];
const STRATEGY_FIX: Text = [
    "处理：在 Deck 的设置 > 模型配置中打开这个订阅，重新登录账号或调整账号策略。",
    "處理：在 Deck 的設定 > 模型設定中開啟這個訂閱，重新登入帳號或調整帳號策略。",
    "Fix: open this subscription in Deck Settings > Model settings, then sign in again or change the account strategy.",
    "対処：Deck の 設定 > モデル設定 でこのサブスクリプションを開き、再ログインするかアカウント戦略を変更してください。",
    "해결: Deck 설정 > 모델 설정에서 이 구독을 열고 다시 로그인하거나 계정 전략을 변경하세요.",
    "Solution : ouvrez cet abonnement dans Réglages > Réglages des modèles de Deck, puis reconnectez-vous ou changez la stratégie de comptes.",
    "Lösung: Öffnen Sie dieses Abonnement in Deck unter Einstellungen > Modelleinstellungen und melden Sie sich erneut an oder ändern Sie die Kontostrategie.",
    "Solución: abre esta suscripción en Ajustes > Configuración de modelos de Deck y vuelve a iniciar sesión o cambia la estrategia de cuentas.",
    "Solução: abra esta assinatura em Configurações > Configurações de modelos do Deck e entre novamente ou altere a estratégia de contas.",
];
const SIGNED_OUT_TITLE: Text = [
    "订阅账号 {account} 需要重新登录",
    "訂閱帳號 {account} 需要重新登入",
    "Subscription account {account} needs to sign in again",
    "サブスクリプションアカウント {account} は再ログインが必要です",
    "구독 계정 {account}에 다시 로그인해야 합니다",
    "Le compte d'abonnement {account} doit se reconnecter",
    "Das Abonnementkonto {account} muss sich erneut anmelden",
    "La cuenta de suscripción {account} debe volver a iniciar sesión",
    "A conta de assinatura {account} precisa entrar novamente",
];
const SIGNED_OUT_BODY: Text = [
    "登录已失效，这次请求没有发出。",
    "登入已失效，這次請求沒有送出。",
    "Its sign-in has expired, so this request was not sent.",
    "ログインの有効期限が切れたため、このリクエストは送信されませんでした。",
    "로그인이 만료되어 이 요청을 보내지 않았습니다.",
    "Sa connexion a expiré ; cette requête n'a pas été envoyée.",
    "Die Anmeldung ist abgelaufen; diese Anfrage wurde nicht gesendet.",
    "Su sesión caducó, así que esta solicitud no se envió.",
    "O login expirou, então esta solicitação não foi enviada.",
];
const UNAVAILABLE_TITLE: Text = [
    "订阅账号 {account} 暂时不可用",
    "訂閱帳號 {account} 暫時無法使用",
    "Subscription account {account} is temporarily unavailable",
    "サブスクリプションアカウント {account} は一時的に使用できません",
    "구독 계정 {account}을(를) 일시적으로 사용할 수 없습니다",
    "Le compte d'abonnement {account} est temporairement indisponible",
    "Das Abonnementkonto {account} ist vorübergehend nicht verfügbar",
    "La cuenta de suscripción {account} no está disponible por ahora",
    "A conta de assinatura {account} está temporariamente indisponível",
];
const UNAVAILABLE_BODY: Text = [
    "Deck 没能读取它的授权，这次请求没有发出。",
    "Deck 無法讀取它的授權，這次請求沒有送出。",
    "Deck could not read its authorization, so this request was not sent.",
    "Deck はこのアカウントの認証情報を読み取れなかったため、このリクエストは送信されませんでした。",
    "Deck이 이 계정의 인증 정보를 읽지 못해 이 요청을 보내지 않았습니다.",
    "Deck n'a pas pu lire son autorisation ; cette requête n'a pas été envoyée.",
    "Deck konnte die Autorisierung nicht lesen; diese Anfrage wurde nicht gesendet.",
    "Deck no pudo leer su autorización, así que esta solicitud no se envió.",
    "O Deck não conseguiu ler a autorização, então esta solicitação não foi enviada.",
];
const SIGN_IN_FIX: Text = [
    "处理：在 Deck 的设置 > 模型配置中打开这个订阅，重新登录该账号后重试。",
    "處理：在 Deck 的設定 > 模型設定中開啟這個訂閱，重新登入該帳號後重試。",
    "Fix: open this subscription in Deck Settings > Model settings, sign in to the account again, then try again.",
    "対処：Deck の 設定 > モデル設定 でこのサブスクリプションを開き、このアカウントに再ログインしてから再試行してください。",
    "해결: Deck 설정 > 모델 설정에서 이 구독을 열고 이 계정에 다시 로그인한 뒤 다시 시도하세요.",
    "Solution : ouvrez cet abonnement dans Réglages > Réglages des modèles de Deck, reconnectez ce compte, puis réessayez.",
    "Lösung: Öffnen Sie dieses Abonnement in Deck unter Einstellungen > Modelleinstellungen, melden Sie das Konto erneut an und versuchen Sie es erneut.",
    "Solución: abre esta suscripción en Ajustes > Configuración de modelos de Deck, vuelve a iniciar sesión en la cuenta e inténtalo de nuevo.",
    "Solução: abra esta assinatura em Configurações > Configurações de modelos do Deck, entre novamente na conta e tente de novo.",
];
const INCOMPLETE_TITLE: Text = [
    "订阅账号 {account} 没有完成这次回答",
    "訂閱帳號 {account} 沒有完成這次回答",
    "Subscription account {account} did not finish this response",
    "サブスクリプションアカウント {account} はこの応答を完了しませんでした",
    "구독 계정 {account}이(가) 이번 응답을 완료하지 않았습니다",
    "Le compte d'abonnement {account} n'a pas terminé cette réponse",
    "Das Abonnementkonto {account} hat diese Antwort nicht abgeschlossen",
    "La cuenta de suscripción {account} no terminó esta respuesta",
    "A conta de assinatura {account} não concluiu esta resposta",
];
const INCOMPLETE_BODY: Text = [
    "返回状态为 {status}，常见原因是登录失效或套餐额度用尽。",
    "回傳狀態為 {status}，常見原因是登入失效或方案額度用盡。",
    "The status was {status}. This usually means the sign-in expired or the plan quota ran out.",
    "ステータスは {status} です。多くの場合、ログインの期限切れかプランの使用量上限が原因です。",
    "상태는 {status}입니다. 보통 로그인이 만료되었거나 요금제 사용량이 소진된 경우입니다.",
    "Le statut est {status}. En général, la connexion a expiré ou le quota du forfait est épuisé.",
    "Der Status war {status}. Meist ist die Anmeldung abgelaufen oder das Kontingent des Tarifs verbraucht.",
    "El estado fue {status}. Suele ocurrir cuando la sesión caducó o se agotó la cuota del plan.",
    "O status foi {status}. Normalmente o login expirou ou a cota do plano acabou.",
];
const USAGE_FIX: Text = [
    "处理：在 Deck 的设置 > 模型配置中打开这个订阅，检查登录和用量后重试。",
    "處理：在 Deck 的設定 > 模型設定中開啟這個訂閱，檢查登入和用量後重試。",
    "Fix: open this subscription in Deck Settings > Model settings, check its sign-in and usage, then try again.",
    "対処：Deck の 設定 > モデル設定 でこのサブスクリプションを開き、ログイン状態と使用量を確認してから再試行してください。",
    "해결: Deck 설정 > 모델 설정에서 이 구독을 열고 로그인 상태와 사용량을 확인한 뒤 다시 시도하세요.",
    "Solution : ouvrez cet abonnement dans Réglages > Réglages des modèles de Deck, vérifiez la connexion et l'utilisation, puis réessayez.",
    "Lösung: Öffnen Sie dieses Abonnement in Deck unter Einstellungen > Modelleinstellungen, prüfen Sie Anmeldung und Nutzung und versuchen Sie es erneut.",
    "Solución: abre esta suscripción en Ajustes > Configuración de modelos de Deck, revisa la sesión y el uso e inténtalo de nuevo.",
    "Solução: abra esta assinatura em Configurações > Configurações de modelos do Deck, verifique o login e o uso e tente novamente.",
];

pub(super) fn no_subscription_account(language: &str, fixed: bool) -> String {
    if fixed {
        compose(language, &[&FIXED_TITLE, &FIXED_BODY, &STRATEGY_FIX], &[])
    } else {
        compose(
            language,
            &[&NO_ACCOUNT_TITLE, &NO_ACCOUNT_BODY, &STRATEGY_FIX],
            &[],
        )
    }
}

pub(super) fn subscription_signed_out(language: &str, account: &str) -> String {
    compose(
        language,
        &[&SIGNED_OUT_TITLE, &SIGNED_OUT_BODY, &SIGN_IN_FIX],
        &[("account", account)],
    )
}

pub(super) fn subscription_unavailable(language: &str, account: &str, detail: &str) -> String {
    let message = compose(
        language,
        &[&UNAVAILABLE_TITLE, &UNAVAILABLE_BODY, &SIGN_IN_FIX],
        &[("account", account)],
    );
    last_line(message, language, &DETAILS, detail)
}

pub(super) fn subscription_incomplete(
    language: &str,
    account: &str,
    status: &str,
    detail: &str,
) -> String {
    let message = compose(
        language,
        &[&INCOMPLETE_TITLE, &INCOMPLETE_BODY, &USAGE_FIX],
        &[("account", account), ("status", status)],
    );
    last_line(message, language, &PROVIDER_MESSAGE, detail)
}

// Provider HTTP errors.
const HTTP_TITLE: Text = [
    "{service} 返回错误（HTTP {status}）",
    "{service} 回傳錯誤（HTTP {status}）",
    "{service} returned an error (HTTP {status})",
    "{service} がエラーを返しました（HTTP {status}）",
    "{service}에서 오류를 반환했습니다(HTTP {status})",
    "{service} a renvoyé une erreur (HTTP {status})",
    "{service} hat einen Fehler gemeldet (HTTP {status})",
    "{service} devolvió un error (HTTP {status})",
    "{service} retornou um erro (HTTP {status})",
];
const HTTP_KEY: Text = [
    "Key 无效、已过期，或没有权限。",
    "Key 無效、已過期，或沒有權限。",
    "The key is invalid, expired or lacks permission.",
    "キーが無効、期限切れ、または権限がありません。",
    "키가 유효하지 않거나 만료되었거나 권한이 없습니다.",
    "La clé est invalide, expirée ou sans autorisation.",
    "Der Schlüssel ist ungültig, abgelaufen oder ohne Berechtigung.",
    "La clave no es válida, caducó o no tiene permiso.",
    "A chave é inválida, expirou ou não tem permissão.",
];
const HTTP_FORBIDDEN: Text = [
    "服务商拒绝访问，常见于 Key 权限不足或模型未开通。",
    "服務商拒絕存取，常見於 Key 權限不足或模型未開通。",
    "The provider denied access. The key may lack permission, or the model may not be enabled.",
    "サービス側がアクセスを拒否しました。キーの権限不足か、モデルが有効になっていない可能性があります。",
    "서비스에서 접근을 거부했습니다. 키 권한이 부족하거나 모델이 활성화되지 않았을 수 있습니다.",
    "Le fournisseur a refusé l'accès. La clé manque peut-être d'autorisation ou le modèle n'est pas activé.",
    "Der Anbieter hat den Zugriff verweigert. Dem Schlüssel fehlt evtl. die Berechtigung oder das Modell ist nicht freigeschaltet.",
    "El proveedor denegó el acceso. Puede que la clave no tenga permiso o que el modelo no esté habilitado.",
    "O provedor negou o acesso. A chave pode não ter permissão ou o modelo pode não estar habilitado.",
];
const HTTP_ACCOUNT: Text = [
    "账号登录已失效，或没有使用这个模型的权限。",
    "帳號登入已失效，或沒有使用這個模型的權限。",
    "The account sign-in expired, or the account cannot use this model.",
    "アカウントのログインが期限切れか、このモデルを使用する権限がありません。",
    "계정 로그인이 만료되었거나 이 모델을 사용할 권한이 없습니다.",
    "La connexion du compte a expiré, ou le compte ne peut pas utiliser ce modèle.",
    "Die Anmeldung des Kontos ist abgelaufen, oder das Konto darf dieses Modell nicht nutzen.",
    "La sesión de la cuenta caducó o la cuenta no puede usar este modelo.",
    "O login da conta expirou ou a conta não pode usar este modelo.",
];
// Avoid the phrases used by quota detection, so wrapping never changes routing.
const HTTP_QUOTA: Text = [
    "账户余额或套餐额度不够了。",
    "帳戶餘額或方案額度不夠了。",
    "The account balance or plan quota has run out.",
    "アカウントの残高またはプランの使用量が不足しています。",
    "계정 잔액 또는 요금제 사용량이 부족합니다.",
    "Le solde du compte ou le quota du forfait est épuisé.",
    "Das Guthaben oder das Kontingent des Tarifs ist aufgebraucht.",
    "Se agotó el saldo de la cuenta o la cuota del plan.",
    "O saldo da conta ou a cota do plano acabou.",
];
const QUOTA_FIX: Text = [
    "处理：到服务商处充值或升级套餐，也可以在 Deck 的模型页换用其他服务。",
    "處理：到服務商處儲值或升級方案，也可以在 Deck 的模型頁改用其他服務。",
    "Fix: top up or upgrade the plan with the provider, or switch to another service on the Deck Models page.",
    "対処：サービス側でチャージまたはプランをアップグレードするか、Deck のモデルページで別のサービスに切り替えてください。",
    "해결: 서비스에서 충전하거나 요금제를 업그레이드하거나, Deck 모델 페이지에서 다른 서비스로 전환하세요.",
    "Solution : rechargez ou changez de forfait chez le fournisseur, ou passez à un autre service sur la page Modèles de Deck.",
    "Lösung: Laden Sie beim Anbieter Guthaben auf oder wechseln Sie den Tarif, oder wählen Sie auf der Modellseite von Deck einen anderen Dienst.",
    "Solución: recarga o mejora el plan con el proveedor, o cambia a otro servicio en la página Modelos de Deck.",
    "Solução: recarregue ou faça upgrade do plano no provedor, ou troque para outro serviço na página Modelos do Deck.",
];
const HTTP_NOT_FOUND: Text = [
    "服务地址或模型名称不存在。",
    "服務位址或模型名稱不存在。",
    "The service URL or model name does not exist.",
    "サービスの URL またはモデル名が存在しません。",
    "서비스 주소 또는 모델 이름이 존재하지 않습니다.",
    "L'URL du service ou le nom du modèle n'existe pas.",
    "Die Dienst-URL oder der Modellname existiert nicht.",
    "La URL del servicio o el nombre del modelo no existe.",
    "A URL do serviço ou o nome do modelo não existe.",
];
const NOT_FOUND_FIX: Text = [
    "处理：在 Deck 的设置 > 模型配置中检查 {service} 的地址，并在模型页确认模型名称。",
    "處理：在 Deck 的設定 > 模型設定中檢查 {service} 的位址，並在模型頁確認模型名稱。",
    "Fix: check the URL of {service} in Deck Settings > Model settings, and confirm the model name on the Models page.",
    "対処：Deck の 設定 > モデル設定 で {service} の URL を確認し、モデルページでモデル名を確認してください。",
    "해결: Deck 설정 > 모델 설정에서 {service}의 주소를 확인하고 모델 페이지에서 모델 이름을 확인하세요.",
    "Solution : vérifiez l'URL de {service} dans Réglages > Réglages des modèles de Deck et confirmez le nom du modèle sur la page Modèles.",
    "Lösung: Prüfen Sie die URL von {service} in Deck unter Einstellungen > Modelleinstellungen und bestätigen Sie den Modellnamen auf der Modellseite.",
    "Solución: revisa la URL de {service} en Ajustes > Configuración de modelos de Deck y confirma el nombre del modelo en la página Modelos.",
    "Solução: verifique a URL de {service} em Configurações > Configurações de modelos do Deck e confirme o nome do modelo na página Modelos.",
];
const HTTP_RATE: Text = [
    "请求太频繁，服务商暂时限流。",
    "請求太頻繁，服務商暫時限流。",
    "Too many requests. The provider is rate limiting for now.",
    "リクエストが多すぎるため、サービス側で一時的に制限されています。",
    "요청이 너무 많아 서비스에서 일시적으로 제한하고 있습니다.",
    "Trop de requêtes. Le fournisseur limite temporairement le débit.",
    "Zu viele Anfragen. Der Anbieter drosselt vorübergehend.",
    "Demasiadas solicitudes. El proveedor está limitando el ritmo por ahora.",
    "Solicitações demais. O provedor está limitando temporariamente.",
];
const RATE_FIX: Text = [
    "处理：稍等片刻后重试。",
    "處理：稍等片刻後重試。",
    "Fix: wait a moment, then try again.",
    "対処：少し待ってから再試行してください。",
    "해결: 잠시 기다린 뒤 다시 시도하세요.",
    "Solution : patientez un instant, puis réessayez.",
    "Lösung: Warten Sie kurz und versuchen Sie es erneut.",
    "Solución: espera un momento y vuelve a intentarlo.",
    "Solução: aguarde um momento e tente novamente.",
];
const HTTP_SERVER: Text = [
    "服务商暂时出现故障。",
    "服務商暫時發生故障。",
    "The provider is having a temporary problem.",
    "サービス側で一時的な障害が発生しています。",
    "서비스에 일시적인 문제가 발생했습니다.",
    "Le fournisseur rencontre un problème temporaire.",
    "Beim Anbieter gibt es ein vorübergehendes Problem.",
    "El proveedor tiene un problema temporal.",
    "O provedor está com um problema temporário.",
];
const SERVER_FIX: Text = [
    "处理：稍后重试；持续失败时，在 Deck 的模型页换用其他服务。",
    "處理：稍後重試；持續失敗時，在 Deck 的模型頁改用其他服務。",
    "Fix: try again later. If it keeps failing, switch to another service on the Deck Models page.",
    "対処：しばらくしてから再試行してください。失敗が続く場合は、Deck のモデルページで別のサービスに切り替えてください。",
    "해결: 잠시 후 다시 시도하세요. 계속 실패하면 Deck 모델 페이지에서 다른 서비스로 전환하세요.",
    "Solution : réessayez plus tard. Si l'échec persiste, passez à un autre service sur la page Modèles de Deck.",
    "Lösung: Versuchen Sie es später erneut. Wenn es weiter fehlschlägt, wählen Sie auf der Modellseite von Deck einen anderen Dienst.",
    "Solución: vuelve a intentarlo más tarde. Si sigue fallando, cambia a otro servicio en la página Modelos de Deck.",
    "Solução: tente novamente mais tarde. Se continuar falhando, troque para outro serviço na página Modelos do Deck.",
];

/// Returns `None` for statuses whose original text is clearer than a guess,
/// such as 400 request-format errors.
pub(super) fn upstream_status(
    language: &str,
    provider: &Provider,
    endpoint: &str,
    status: u16,
    quota: bool,
    original: &str,
) -> Option<String> {
    let subscription = !provider.subscription_account_id.is_empty();
    let (cause, fix): (&Text, &Text) = match status {
        _ if quota || status == 402 => (
            &HTTP_QUOTA,
            if subscription { &USAGE_FIX } else { &QUOTA_FIX },
        ),
        401 | 403 if subscription => (&HTTP_ACCOUNT, &SIGN_IN_FIX),
        401 => (&HTTP_KEY, &CHECK_SERVICE),
        403 => (&HTTP_FORBIDDEN, &CHECK_SERVICE),
        404 if !subscription => (&HTTP_NOT_FOUND, &NOT_FOUND_FIX),
        429 => (&HTTP_RATE, &RATE_FIX),
        500..=599 => (&HTTP_SERVER, &SERVER_FIX),
        _ => return None,
    };
    let status = status.to_string();
    let message = compose(
        language,
        &[&HTTP_TITLE, cause, fix],
        &[
            ("service", &service_name(provider, endpoint)),
            ("status", &status),
        ],
    );
    Some(last_line(message, language, &PROVIDER_MESSAGE, original))
}

/// Reads the readable reason from common provider error bodies.
pub(super) fn provider_reason(bytes: &[u8]) -> String {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return String::from_utf8_lossy(bytes)
            .trim()
            .chars()
            .take(500)
            .collect();
    };
    let reason = [
        &value["error"]["message"],
        &value["error"],
        &value["message"],
        &value["detail"],
        &value["response"]["error"]["message"],
        &value["incomplete_details"]["reason"],
    ]
    .into_iter()
    .find_map(|v| v.as_str().filter(|s| !s.trim().is_empty()))
    .map(str::to_owned)
    .unwrap_or_default();
    reason
}

/// Marks a provider error response. The body stays raw until `explain`, so
/// account and service switching still read the provider's own error.
#[derive(Clone)]
pub(super) struct UpstreamFailure {
    pub provider: Provider,
    pub endpoint: String,
    pub incoming: String,
}

/// Runs once at the final client-facing exit, after all routing decisions.
pub(super) async fn explain(response: Response, language: &str) -> Response {
    let Some(failure) = response.extensions().get::<UpstreamFailure>().cloned() else {
        return response;
    };
    let status = response.status().as_u16();
    // Codex prints a 400 JSON body raw, so a multi-line note would be harder to read.
    // Official sign-ins belong to the client, which already explains its own errors.
    if status == 400
        || response.status().is_success()
        || failure.provider.official
        || failure.provider.oauth
    {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let bytes = to_bytes(body, 1024 * 1024).await.unwrap_or_default();
    let reason = upstream_diagnostics::redact(
        &provider_reason(&bytes),
        &[failure.provider.bearer_token.as_str()],
    );
    let quota = quota_error(status, &bytes);
    let Some(message) = upstream_status(
        language,
        &failure.provider,
        &failure.endpoint,
        status,
        quota,
        &reason,
    ) else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    // Replace only the message. Clients still read the original type and code,
    // for example Codex stops retrying on `insufficient_quota`.
    let body = match serde_json::from_slice::<Value>(&bytes) {
        Ok(mut value) if value["error"].is_object() => {
            value["error"]["message"] = json!(message);
            value.to_string()
        }
        _ => {
            let error = protocol_error(status, &failure.incoming, &message);
            let bytes = to_bytes(error.into_body(), 64 * 1024)
                .await
                .unwrap_or_default();
            String::from_utf8_lossy(&bytes).into_owned()
        }
    };
    for name in ["content-length", "content-encoding"] {
        parts.headers.remove(name);
    }
    parts
        .headers
        .insert("content-type", "application/json".parse().unwrap());
    Response::from_parts(parts, Body::from(body))
}

pub(super) fn account_name(accounts: &Value, id: &str) -> String {
    accounts["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|account| account["id"] == id)
        .and_then(|account| {
            [text(account, "label"), text(account, "email")]
                .into_iter()
                .find(|name| !name.trim().is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(name: &str, subscription: &str) -> Provider {
        Provider {
            display_name: name.into(),
            subscription_account_id: subscription.into(),
            ..Default::default()
        }
    }

    #[test]
    fn every_language_has_short_lines_and_keeps_the_original_last() {
        for language in [
            "zh-CN", "zh-TW", "en", "ja", "ko", "fr", "de", "es", "pt-BR",
        ] {
            let message = upstream_status(
                language,
                &provider("DeepSeek", ""),
                "https://api.deepseek.com/v1",
                401,
                false,
                "Authentication Fails\n(no such user)",
            )
            .unwrap();
            let lines: Vec<_> = message.lines().collect();
            assert_eq!(lines.len(), 4, "{language}: {message}");
            assert!(lines[0].contains("DeepSeek") && lines[0].contains("401"));
            assert!(lines[3].ends_with("Authentication Fails (no such user)"));
            assert!(!message.contains('{'), "{language}: {message}");
            for text in [
                trace_stopped(language),
                no_subscription_account(language, true),
                subscription_signed_out(language, "work"),
                connection(
                    language,
                    upstream_diagnostics::Failure::Timeout,
                    &provider("", ""),
                    "http://127.0.0.1:9/v1",
                ),
            ] {
                assert_eq!(text.lines().count(), 3, "{language}: {text}");
                assert!(!text.contains('{'), "{language}: {text}");
            }
        }
    }

    #[test]
    fn quota_text_never_triggers_quota_routing() {
        for language in [
            "zh-CN", "zh-TW", "en", "ja", "ko", "fr", "de", "es", "pt-BR",
        ] {
            let message = upstream_status(language, &provider("A", ""), "", 429, true, "").unwrap();
            let body = json!({"error":{"message":message}}).to_string();
            assert!(!quota_error(429, body.as_bytes()), "{language}");
        }
    }

    #[test]
    fn status_choice_and_reason_extraction() {
        let api = provider("A", "");
        assert!(upstream_status("en", &api, "", 400, false, "x").is_none());
        assert!(upstream_status("en", &api, "", 402, false, "")
            .unwrap()
            .contains("balance"));
        assert!(upstream_status("en", &provider("B", "acct"), "", 404, false, "").is_none());
        assert!(
            upstream_status("zh-CN", &provider("B", "acct"), "", 401, false, "")
                .unwrap()
                .contains("重新登录")
        );
        assert_eq!(
            provider_reason(br#"{"error":{"message":"bad key"}}"#),
            "bad key"
        );
        assert_eq!(provider_reason(br#"{"error":"plain"}"#), "plain");
        assert_eq!(provider_reason(b"Bad Gateway"), "Bad Gateway");
        assert_eq!(
            host("https://user:pw@api.example.com:8443/v1?key=x"),
            "api.example.com:8443"
        );
    }
}
