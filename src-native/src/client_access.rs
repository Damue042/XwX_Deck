use super::*;

pub(super) fn label(client: &str) -> String {
    match client {
        "codex" => "ChatGPT".into(),
        "claude" => "Claude".into(),
        _ => ingress::label(client).into(),
    }
}

// Clients print this text as is. One short line per step keeps it readable.
fn unavailable_message(language: &str, client: &str, disabled: bool) -> String {
    let name = label(client);
    if !disabled {
        return match language {
            "zh-TW" => format!("{name} 尚未選擇模型服務\nDeck 沒有可轉發這次請求的服務。\n處理：在 Deck 的模型頁為 {name} 選擇服務和模型後重試。"),
            "ja" => format!("{name} のモデルサービスが未選択です\nDeck にはこのリクエストの転送先がありません。\n対処：Deck のモデルページで {name} のサービスとモデルを選択してから再試行してください。"),
            "ko" => format!("{name}의 모델 서비스가 선택되지 않았습니다\nDeck에 이 요청을 전달할 서비스가 없습니다.\n해결: Deck 모델 페이지에서 {name}의 서비스와 모델을 선택한 뒤 다시 시도하세요."),
            "fr" => format!("Aucun service de modèle pour {name}\nDeck n'a aucun service vers lequel transférer cette requête.\nSolution : choisissez un service et un modèle pour {name} sur la page Modèles de Deck, puis réessayez."),
            "de" => format!("Kein Modelldienst für {name} ausgewählt\nDeck hat keinen Dienst, an den diese Anfrage gehen kann.\nLösung: Wählen Sie auf der Modellseite von Deck einen Dienst und ein Modell für {name} und versuchen Sie es erneut."),
            "es" => format!("No hay un servicio de modelos para {name}\nDeck no tiene un servicio al que reenviar esta solicitud.\nSolución: elige un servicio y un modelo para {name} en la página Modelos de Deck y vuelve a intentarlo."),
            "pt-BR" => format!("Nenhum serviço de modelo para {name}\nO Deck não tem um serviço para encaminhar esta solicitação.\nSolução: escolha um serviço e um modelo para {name} na página Modelos do Deck e tente novamente."),
            "en" => format!("No model service selected for {name}\nDeck has no service to forward this request to.\nFix: choose a service and model for {name} on the Deck Models page, then try again."),
            _ => format!("{name} 尚未选择模型服务\nDeck 没有可转发这次请求的服务。\n处理：在 Deck 的模型页为 {name} 选择服务和模型后重试。"),
        };
    }
    match language {
        "zh-TW" => format!("{name} 未接入 Trace\nTrace 已開啟，但 {name} 開關已關閉，這次請求沒有發出。\n繼續使用 Trace：在 Deck 的 Trace 頁開啟 {name} 後重試。\n改為直連：完全退出並重新開啟 {name}。"),
        "ja" => format!("{name} は Trace に接続されていません\nTrace はオンですが、{name} のスイッチがオフのため、このリクエストは送信されませんでした。\nTrace を使う：Deck の Trace ページで {name} をオンにして再試行してください。\n直接接続する：{name} を完全に終了して再起動してください。"),
        "ko" => format!("{name}이(가) Trace에 연결되지 않았습니다\nTrace는 켜져 있지만 {name} 스위치가 꺼져 있어 이 요청은 전송되지 않았습니다.\nTrace 사용: Deck의 Trace 페이지에서 {name}을(를) 켠 뒤 다시 시도하세요.\n직접 연결: {name}을(를) 완전히 종료한 뒤 다시 여세요."),
        "fr" => format!("{name} n'est pas connecté à Trace\nTrace est activé, mais {name} est désactivé ; cette requête n'a pas été envoyée.\nUtiliser Trace : activez {name} sur la page Trace de Deck, puis réessayez.\nConnexion directe : quittez complètement {name}, puis rouvrez-le."),
        "de" => format!("{name} ist nicht mit Trace verbunden\nTrace ist aktiv, aber {name} ist ausgeschaltet; diese Anfrage wurde nicht gesendet.\nTrace nutzen: Aktivieren Sie {name} auf der Trace-Seite von Deck und versuchen Sie es erneut.\nDirekt verbinden: Beenden Sie {name} vollständig und öffnen Sie es erneut."),
        "es" => format!("{name} no está conectado a Trace\nTrace está activado, pero {name} está desactivado; esta solicitud no se envió.\nUsar Trace: activa {name} en la página Trace de Deck y vuelve a intentarlo.\nConexión directa: cierra {name} por completo y vuelve a abrirlo."),
        "pt-BR" => format!("{name} não está conectado ao Trace\nO Trace está ativado, mas {name} está desativado; esta solicitação não foi enviada.\nUsar o Trace: ative {name} na página Trace do Deck e tente novamente.\nConexão direta: feche {name} completamente e abra-o de novo."),
        "en" => format!("{name} is not connected to Trace\nTrace is on, but the {name} switch is off, so this request was not sent.\nUse Trace: turn on {name} on the Deck Trace page, then try again.\nConnect directly: quit {name} completely and reopen it."),
        _ => format!("{name} 未接入 Trace\nTrace 已开启，但 {name} 开关已关闭，这次请求没有发出。\n继续使用 Trace：在 Deck 的 Trace 页开启 {name} 后重试。\n改为直连：完全退出并重新打开 {name}。"),
    }
}

pub(super) fn reject(route: &Route, client: &str, incoming: &str) -> Response {
    let disabled = route.disabled_clients.contains(client);
    let language = route
        .store
        .lock()
        .map(|store| store.language.clone())
        .unwrap_or_else(|_| crate::language::system_language());
    if disabled {
        if let Ok(store) = route.store.lock() {
            let event = json!({"client":client,"label":label(client),"atMs":millis()});
            let _ = store
                .events
                .send(format!("event: client-route-disabled\ndata: {event}\n\n"));
        }
    }
    // Claude Code replaces the text of a 404 with its own model notice.
    protocol_error(
        409,
        incoming,
        &unavailable_message(&language, client, disabled),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_client_messages_follow_language_and_explain_next_step() {
        let chinese = unavailable_message("zh-CN", "codex", true);
        assert_eq!(chinese.lines().count(), 4);
        assert!(chinese.contains("ChatGPT 开关已关闭"));
        assert!(chinese.contains("Trace 页开启 ChatGPT"));
        let english = unavailable_message("en", "claude", true);
        assert!(english.contains("Claude switch is off"));
        assert!(english.contains("turn on Claude"));
        assert!(unavailable_message("ja", "pi", true).contains("Pi"));
        assert!(unavailable_message("en", "pi", false).contains("Models page"));
    }
}
