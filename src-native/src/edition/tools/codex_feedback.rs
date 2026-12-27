use serde_json::{json, Value};
use std::{
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::Duration,
};
use toml_edit::{DocumentMut, Item};

fn model_id(value: Option<&str>) -> Option<String> {
    let id = value?.trim();
    if id.is_empty()
        || id.len() > 96
        || id.starts_with("sk-")
        || id.starts_with("eyJ")
        || id.contains("//")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./:[]".contains(&b))
    {
        return None;
    }
    let safe = crate::core::app_diagnostics::redact_text(id);
    (safe == id).then_some(safe)
}

// Only project model settings. Never copy URLs, headers or raw network errors.
fn compare(source: &str, bundle: &Value) -> Value {
    let Ok(doc) = source.parse::<DocumentMut>() else {
        return json!({"state":"invalid"});
    };
    let route = &bundle["activeRoutes"]["codex"];
    let expected = route["codexModel"]
        .as_str()
        .or_else(|| route["model"].as_str());
    let actual = doc.get("model").and_then(Item::as_str);
    let matches = expected
        .filter(|s| !s.is_empty())
        .zip(actual)
        .map(|(a, b)| a == b);
    let provider = doc
        .get("model_provider")
        .and_then(Item::as_str)
        .unwrap_or("openai");
    let base = if provider == "openai" {
        doc.get("openai_base_url")
    } else {
        doc.get("model_providers")
            .and_then(|p| p.get(provider))
            .and_then(|p| p.get("base_url"))
    };
    let endpoint = match base.and_then(Item::as_str) {
        None => "unset",
        Some(raw) => match reqwest::Url::parse(raw) {
            Err(_) => "invalid",
            Ok(url) => match url.host_str() {
                Some("localhost" | "127.0.0.1" | "[::1]") => {
                    if url
                        .port()
                        .is_some_and(|p| bundle["runtime"]["gatewayPort"] == p)
                    {
                        "gatewayPort"
                    } else {
                        "otherLocalPort"
                    }
                }
                _ => "external",
            },
        },
    };
    json!({"state":"read","modelMatches":matches,"endpoint":endpoint,
        "model":model_id(actual),"openaiProvider":provider=="openai",
        "contextWindow":doc.get("model_context_window").and_then(Item::as_integer),
        "hasCatalog":doc.get("model_catalog_json").and_then(Item::as_str).is_some()})
}

fn summarize(row: &Value, bundle: &Value, session: usize, now: i64) -> Option<Value> {
    let started = row["startedAtMs"].as_i64()?;
    if row["source"] != "codex-cli" || !(now - 1_800_000..=now).contains(&started) {
        return None;
    }
    let upstream = &row["upstream"];
    let code = [
        &upstream["body"]["error"],
        &row["response"]["body"]["error"],
        &row["error"],
    ]
    .into_iter()
    .flat_map(|e| [&e["code"], &e["type"]])
    .filter_map(Value::as_str)
    .find(|s| {
        matches!(
            *s,
            "model_not_found"
                | "model_not_supported"
                | "unsupported_model"
                | "usage_limit_reached"
                | "insufficient_quota"
                | "quota_exceeded"
                | "credits_exhausted"
                | "billing_hard_limit_reached"
                | "credit_balance_too_low"
                | "rate_limit_exceeded"
                | "authentication_error"
                | "invalid_api_key"
                | "permission_denied"
                | "context_length_exceeded"
        )
    });
    let provider = row["provider"]["id"].as_str().and_then(|id| {
        bundle["providers"]
            .as_array()?
            .iter()
            .position(|p| p["id"] == id)
    });
    let changes = &row["contextChanges"];
    Some(json!({
        "session":session,"turn":row["turn"].as_u64(),"startedAtMs":started,
        "durationMs":row["durationMs"].as_u64(),"providerIndex":provider,
        "clientModel":model_id(row["request"]["clientModel"].as_str()),
        "upstreamModel":model_id(upstream["model"].as_str()),
        "responseModel":model_id(upstream["body"]["model"].as_str()),
        "upstreamStatus":upstream["statusCode"].as_u64(),"responseStatus":row["response"]["statusCode"].as_u64(),
        "errorCode":code,"traceError":!row["error"].is_null(),
        "serviceSwitch":changes["serviceSwitch"].is_object(),
        "historyRestored":changes["historyRestored"].as_bool(),
        "auxiliary":!row["auxiliary"].is_null() || !row["subagent"].is_null()
    }))
}

fn recent(files: Option<Vec<PathBuf>>, bundle: &Value, now: i64) -> Value {
    let Some(files) = files else {
        return json!({"state":"unavailable"});
    };
    let mut rows = Vec::new();
    let mut partial = false;
    for (i, path) in files.iter().enumerate() {
        // Never load the body store. Bound reads even for long conversations.
        let tail = (|| -> std::io::Result<Vec<u8>> {
            let mut file = std::fs::File::open(path)?;
            let start = file.metadata()?.len().saturating_sub(2_097_152);
            file.seek(SeekFrom::Start(start))?;
            let mut buf = Vec::new();
            file.take(2_097_152).read_to_end(&mut buf)?;
            Ok(buf)
        })();
        let Ok(buf) = tail else {
            partial = true;
            continue;
        };
        let mut count = 0;
        for line in buf.rsplit(|b| *b == b'\n').filter(|l| !l.is_empty()) {
            let Ok(row) = serde_json::from_slice::<Value>(line) else {
                partial = true;
                continue;
            };
            if let Some(summary) = summarize(&row, bundle, i + 1, now) {
                rows.push(summary);
                count += 1;
                if count == 4 {
                    break;
                }
            }
        }
    }
    rows.sort_by_key(|r| r["startedAtMs"].as_i64());
    json!({"state":if partial {"partial"} else if rows.is_empty() {"empty"} else {"sampled"},"rows":rows})
}

async fn probe(client: &reqwest::Client, url: &str) -> Value {
    match client.head(url).send().await {
        Ok(response) => json!({"http": response.status().as_u16()}),
        Err(e) if e.is_timeout() => json!("timeout"),
        Err(e) if e.is_connect() => json!("connectionFailed"),
        Err(_) => json!("requestFailed"),
    }
}

async fn network(enabled: bool) -> Value {
    if !enabled {
        return json!("skipped");
    }
    let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()
    else {
        return json!("clientFailed");
    };
    let (chat, auth) = tokio::join!(
        probe(&client, "https://chatgpt.com/"),
        probe(&client, "https://auth.openai.com/")
    );
    json!({"chatgpt":chat,"auth":auth})
}

pub(super) async fn collect(
    path: &Path,
    files: Option<Vec<PathBuf>>,
    bundle: &Value,
    enabled: bool,
) -> Value {
    let config = match std::fs::read_to_string(path) {
        Ok(source) => compare(&source, bundle),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({"state":"missing"}),
        Err(_) => json!({"state":"unreadable"}),
    };
    let now = chrono::Utc::now().timestamp_millis();
    let requests = recent(files, bundle, now);
    json!({"checkedAtMs":now,"config":config,"requests":requests,"network":network(enabled).await})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_codex_evidence_keeps_model_changes_without_content() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let bundle = json!({"providers":[{"id":"private-provider"}]});
        let now = 10_000_000;
        let mut row = json!({"source":"codex-cli","startedAtMs":now,"provider":{"id":"private-provider"},
            "clientConversationKey":"private-session","request":{"clientModel":"opus-5.5","body":"private-prompt"},
            "upstream":{"model":"other-model","statusCode":400,"body":{"error":{"code":"model_not_found","message":"private-message"}}},
            "contextChanges":{"serviceSwitch":{"providerId":"private-provider"}}});
        let mut lines = String::new();
        for turn in 1..=6 {
            row["turn"] = json!(turn);
            lines.push_str(&format!("{row}\n"));
        }
        std::fs::write(file.path(), lines).unwrap();
        let sample = recent(Some(vec![file.path().into()]), &bundle, now);
        assert_eq!(sample["rows"].as_array().unwrap().len(), 4);
        let evidence = &sample["rows"][0];
        assert_eq!(evidence["providerIndex"], 0);
        assert_eq!(evidence["errorCode"], "model_not_found");
        assert_eq!(evidence["clientModel"], "opus-5.5");
        assert_eq!(evidence["upstreamModel"], "other-model");
        assert_eq!(evidence["serviceSwitch"], true);
        assert!(!sample.to_string().contains("private"));
        assert!(summarize(&row, &bundle, 1, now + 1_800_001).is_none());
        row["source"] = json!("claude-cli");
        assert!(summarize(&row, &bundle, 1, now).is_none());
        assert_eq!(recent(None, &bundle, now)["state"], "unavailable");
        assert!(model_id(Some("sk-private")).is_none());
    }

    #[tokio::test]
    async fn distinguishes_http_denial_timeout_and_connection_failure() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        assert_eq!(network(false).await, "skipped");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(500))
            .build()
            .unwrap();
        let (response, ()) = tokio::join!(probe(&client, &url), async {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = [0; 1024];
            let n = socket.read(&mut buffer).await.unwrap();
            assert!(buffer[..n].starts_with(b"HEAD "));
            socket
                .write_all(b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
        });
        assert_eq!(response, json!({"http":403}));
        assert_eq!(probe(&client, &url).await, "timeout");
        drop(listener);
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap();
        assert_eq!(probe(&client, &url).await, "connectionFailed");
    }

    #[test]
    fn compares_without_exporting_raw_values() {
        let bundle =
            json!({"activeRoutes":{"codex":{"codexModel":"opus"}},"runtime":{"gatewayPort":45123}});
        let direct = "model='other'\nmodel_provider='custom'\n[model_providers.custom]\nbase_url='https://example.org/private?key=secret'";
        assert_eq!(
            compare(direct, &bundle),
            json!({"state":"read","modelMatches":false,"endpoint":"external","model":"other","openaiProvider":false,"contextWindow":null,"hasCatalog":false})
        );
        let local = "model='opus'\nopenai_base_url='http://127.0.0.1:45123/v1'";
        assert_eq!(
            compare(local, &bundle),
            json!({"state":"read","modelMatches":true,"endpoint":"gatewayPort","model":"opus","openaiProvider":true,"contextWindow":null,"hasCatalog":false})
        );
        assert_eq!(compare(local, &Value::Null)["endpoint"], "otherLocalPort");
        assert_eq!(compare("invalid", &bundle), json!({"state":"invalid"}));
    }
}
