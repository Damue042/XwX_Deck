//! Private Gemini model-part state. Signatures never enter Responses or Trace.
use super::*;

const FILE: &str = "gemini-continuations.json";
// Leave room for the existing encrypted-document envelope and its base64 data.
const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_RECORDS: usize = 2048;
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(super) fn scoped_session(source: &str, incoming: &str, session: &str) -> String {
    if session.is_empty() {
        return String::new();
    }
    storage::digest(
        json!(["gemini-session-v1", source, incoming, session])
            .to_string()
            .as_bytes(),
    )
}

fn scope(provider: &Provider, session: &str, model: &str) -> String {
    let identity = if provider.subscription_account_id.is_empty() {
        &provider.bearer_token
    } else {
        &provider.subscription_account_id
    };
    storage::digest(
        json!([
            provider.id,
            provider.base_url,
            provider.adapter,
            identity,
            session,
            model
        ])
        .to_string()
        .as_bytes(),
    )
}

fn call_ids(output: &Value) -> std::collections::BTreeSet<String> {
    output
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| {
            matches!(
                text(item, "type"),
                "function_call" | "custom_tool_call" | "tool_search_call"
            )
        })
        .filter_map(|item| item["call_id"].as_str().filter(|id| !id.is_empty()))
        .map(str::to_owned)
        .collect()
}

// Without a native conversation ID, only a Gateway-generated invocation ID
// can retrieve a record. Never open the former shared client-only namespace.
fn history_scopes(source: &str, incoming: &str, session: &str, output: &Value) -> Vec<String> {
    if !session.is_empty() {
        return vec![scoped_session(source, incoming, session)];
    }
    call_ids(output)
        .into_iter()
        .filter(|id| id.starts_with("xwx_gemini_"))
        .map(|id| scoped_session(source, incoming, &format!("invocation:{id}")))
        .collect()
}

pub(super) fn load_history(
    root: &Path,
    provider: &Provider,
    source: &str,
    incoming: &str,
    session: &str,
    model: &str,
    input: &Value,
) -> Result<Vec<Value>> {
    let mut records = vec![];
    for scope in history_scopes(source, incoming, session, input) {
        for record in load(root, provider, &scope, model)? {
            if !records.contains(&record) {
                records.push(record);
            }
        }
    }
    Ok(records)
}

pub(super) fn save_history(
    root: &Path,
    provider: &Provider,
    identity: (&str, &str, &str),
    model: &str,
    request: &Value,
    response: &Value,
    records: &[Value],
) -> Result<()> {
    let (source, incoming, session) = identity;
    for record in records {
        for scope in history_scopes(source, incoming, session, &record["output"]) {
            save(
                root,
                provider,
                &scope,
                model,
                request,
                response,
                std::slice::from_ref(record),
            )?;
        }
    }
    Ok(())
}

fn validate_record(record: &Value) -> Result<()> {
    let parts = record["content"]["parts"]
        .as_array()
        .ok_or("Gemini 续聊签名记录损坏，未恢复或伪造签名")?;
    if record["content"]["role"] != "model"
        || !record["output"].is_array()
        || parts.is_empty()
        || parts.iter().any(|part| {
            part.get("thoughtSignature")
                .is_some_and(|signature| !signature.is_string() || signature == "")
        })
    {
        return Err("Gemini 续聊签名记录损坏，未恢复或伪造签名".into());
    }
    let native_calls: Vec<_> = parts
        .iter()
        .filter_map(|part| part.get("functionCall"))
        .collect();
    let signed = parts
        .iter()
        .any(|part| part.get("thoughtSignature").is_some());
    if !signed && native_calls.is_empty() {
        return Err("Gemini 续聊记录既无原始签名也无完整工具调用".into());
    }
    // Reuse the existing custom/namespace wire-name conversion instead of
    // mistaking a legitimate flattened tool name for a different invocation.
    let output_calls: Vec<_> = record["output"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| {
            matches!(
                text(item, "type"),
                "function_call" | "custom_tool_call" | "tool_search_call"
            )
        })
        .collect();
    let tools: Vec<_> = output_calls.iter().map(|item| {
        if item["type"] == "tool_search_call" {
            return json!({"type":"tool_search","execution":"client"});
        }
        let tool = json!({"type":if item["type"]=="custom_tool_call"{"custom"}else{"function"},"name":item["name"]});
        if text(item,"namespace").is_empty() {tool} else {json!({"type":"namespace","name":item["namespace"],"tools":[tool]})}
    }).collect();
    let (chat, _) = protocol::responses_chat(
        &json!({"model":"local-binding-check","tools":tools,"input":record["output"]}),
    )?;
    let visible_calls: Vec<_> = chat["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|message| message["tool_calls"].as_array().into_iter().flatten())
        .collect();
    if native_calls.len() != visible_calls.len()
        || call_ids(&record["output"]).len() != output_calls.len()
    {
        return Err("Gemini 续聊工具调用与实际输出数量或身份不一致".into());
    }
    for (native, visible) in native_calls.iter().zip(visible_calls) {
        let args: Value = serde_json::from_str(text(&visible["function"], "arguments"))
            .map_err(|_| "Gemini 续聊工具参数损坏")?;
        if text(native, "name").is_empty()
            || native["name"] != visible["function"]["name"]
            || !native["args"].is_object()
            || native["args"] != args
            || native.get("partialArgs").is_some()
            || native.get("willContinue").is_some()
            || native
                .get("id")
                .is_some_and(|id| !id.is_string() || id == "")
        {
            return Err("Gemini 续聊工具调用与实际输出不一致".into());
        }
    }
    Ok(())
}

fn document(root: &Path) -> Result<Value> {
    let path = root.join(FILE);
    if fs::symlink_metadata(&path).is_ok_and(|info| info.len() > 64 * 1024 * 1024) {
        return Err("Gemini 续聊记录超过读取上限，原文件已保留".into());
    }
    let Some(source) = read(&path)? else {
        return Ok(json!({"version":1,"records":[]}));
    };
    if source.len() > MAX_BYTES {
        return Err("Gemini 续聊记录超过读取上限，原文件已保留".into());
    }
    let value: Value =
        serde_json::from_str(&source).map_err(|_| "Gemini 续聊记录损坏，原文件已保留")?;
    if value["version"] != 1
        || value["records"]
            .as_array()
            .is_none_or(|records| records.len() > MAX_RECORDS)
    {
        return Err("Gemini 续聊记录格式无效，原文件已保留".into());
    }
    for entry in value["records"].as_array().unwrap() {
        let key = text(entry, "scope");
        if key.len() != 64
            || !key.bytes().all(|byte| byte.is_ascii_hexdigit())
            || entry["at"].as_u64().is_none()
        {
            return Err("Gemini 续聊身份记录损坏，原文件已保留".into());
        }
        validate_record(&entry["record"])?;
    }
    Ok(value)
}

pub(super) fn load(
    root: &Path,
    provider: &Provider,
    session: &str,
    model: &str,
) -> Result<Vec<Value>> {
    // An unidentified request must not reuse another caller's signed history.
    if session.is_empty() || model.is_empty() {
        return Ok(vec![]);
    }
    let _guard = LOCK.lock().map_err(err)?;
    let key = scope(provider, session, model);
    Ok(document(root)?["records"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["scope"] == key)
        .map(|entry| entry["record"].clone())
        .collect())
}

pub(super) fn save(
    root: &Path,
    provider: &Provider,
    session: &str,
    model: &str,
    request: &Value,
    response: &Value,
    records: &[Value],
) -> Result<()> {
    if response["status"] != "completed" || records.is_empty() {
        return Ok(());
    }
    if session.is_empty() || model.is_empty() {
        return Err("无法确认 Gemini 续聊会话，未保存或跨会话复用签名".into());
    }
    if request["model"].as_str() != Some(model) {
        return Err("Gemini 续聊型号与请求不一致，未保存签名".into());
    }
    for record in records {
        validate_record(record)?;
        if record["output"] != response["output"] {
            return Err("Gemini 续聊签名与实际回复不一致，未保存签名".into());
        }
    }
    let _guard = LOCK.lock().map_err(err)?;
    let key = scope(provider, session, model);
    let mut value = document(root)?;
    let entries = value["records"].as_array_mut().unwrap();
    for record in records {
        if entries
            .iter()
            .any(|entry| entry["scope"] == key && entry["record"] == *record)
        {
            continue;
        }
        let ids = call_ids(&record["output"]);
        if !ids.is_empty()
            && entries.iter().any(|entry| {
                entry["scope"] == key && !ids.is_disjoint(&call_ids(&entry["record"]["output"]))
            })
        {
            return Err("Gemini 工具调用签名身份冲突，原记录已保留".into());
        }
        entries.push(json!({"scope":key,"at":millis() as u64,"record":record}));
    }
    entries.sort_by_key(|entry| entry["at"].as_u64().unwrap_or(0));
    while entries.len() > MAX_RECORDS {
        entries.remove(0);
    }
    let mut source = value.to_string();
    while source.len() > MAX_BYTES && value["records"].as_array().unwrap().len() > 1 {
        value["records"].as_array_mut().unwrap().remove(0);
        source = value.to_string();
    }
    if source.len() > MAX_BYTES {
        return Err("Gemini 单次续聊记录超过上限，原记录已保留".into());
    }
    // Existing staged writes enforce private permissions, encryption and source
    // rechecks. No credential values or plaintext signature enter diagnostics.
    write(&root.join(FILE), &source)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unidentified_conversations_only_load_their_exact_generated_invocations() {
        let (root, provider, request, _, mut first) = fixture();
        first["output"][0]["call_id"] = json!("xwx_gemini_unique_one");
        let mut second = first.clone();
        second["output"][0]["call_id"] = json!("xwx_gemini_unique_two");
        second["content"]["parts"][1]["thoughtSignature"] = json!("second-private-signature");
        for record in [&first, &second] {
            let response = json!({"status":"completed","output":record["output"]});
            save_history(
                &root,
                &provider,
                ("vscode-copilot", "responses", ""),
                "synthetic-gemini",
                &request,
                &response,
                std::slice::from_ref(record),
            )
            .unwrap();
        }
        for record in [&first, &second] {
            assert_eq!(
                load_history(
                    &root,
                    &provider,
                    "vscode-copilot",
                    "responses",
                    "",
                    "synthetic-gemini",
                    &record["output"]
                )
                .unwrap(),
                vec![record.clone()]
            );
        }
        for input in [
            json!([]),
            json!([{"role":"assistant","content":"thinking"}]),
            json!([{"type":"function_call","call_id":"client-generated","name":"lookup","arguments":"{\"id\":1}"}]),
        ] {
            assert!(load_history(
                &root,
                &provider,
                "vscode-copilot",
                "responses",
                "",
                "synthetic-gemini",
                &input
            )
            .unwrap()
            .is_empty());
        }
        assert!(load_history(
            &root,
            &provider,
            "other-client",
            "responses",
            "",
            "synthetic-gemini",
            &first["output"]
        )
        .unwrap()
        .is_empty());
        assert!(load_history(
            &root,
            &provider,
            "vscode-copilot",
            "responses",
            "stable-other-session",
            "synthetic-gemini",
            &first["output"]
        )
        .unwrap()
        .is_empty());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn client_source_and_incoming_protocol_partition_identical_session_headers() {
        let (root, provider, request, response, record) = fixture();
        let codex = scoped_session("codex-cli", "responses", "same-header");
        assert_eq!(
            codex,
            scoped_session("codex-cli", "responses", "same-header")
        );
        let claude = scoped_session("claude-cli", "anthropic-messages", "same-header");
        let other_source = scoped_session("claude-cli", "responses", "same-header");
        let other_protocol = scoped_session("codex-cli", "anthropic-messages", "same-header");
        save(
            &root,
            &provider,
            &codex,
            "synthetic-gemini",
            &request,
            &response,
            std::slice::from_ref(&record),
        )
        .unwrap();
        assert_eq!(
            load(&root, &provider, &codex, "synthetic-gemini").unwrap(),
            vec![record]
        );
        for foreign in [claude, other_source, other_protocol] {
            assert_ne!(codex, foreign);
            assert!(load(&root, &provider, &foreign, "synthetic-gemini")
                .unwrap()
                .is_empty());
        }
        assert!(scoped_session("codex-cli", "responses", "").is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unsigned_tool_turns_replay_without_invented_signatures_and_remain_scoped() {
        let (root, provider, request, response, mut record) = fixture();
        record["content"]["parts"][1]
            .as_object_mut()
            .unwrap()
            .remove("thoughtSignature");
        save(
            &root,
            &provider,
            "session-one",
            "synthetic-gemini",
            &request,
            &response,
            std::slice::from_ref(&record),
        )
        .unwrap();
        let records = load(&root, &provider, "session-one", "synthetic-gemini").unwrap();
        assert_eq!(records, vec![record.clone()]);
        assert!(!records[0].to_string().contains("thoughtSignature"));
        let replay = json!({"model":"synthetic-gemini","tools":[{"type":"function","name":"lookup","parameters":{"type":"object","properties":{"id":{"type":"integer"}}}}],"input":[record["output"][0],{"type":"function_call_output","call_id":"call-one","output":"{\"found\":true}"}]});
        let (native, _) = gemini_outbound::request_with_records(&replay, &records).unwrap();
        assert_eq!(native["contents"][0], record["content"]);
        assert_eq!(
            native["contents"][1]["parts"][0]["functionResponse"]["name"],
            "lookup"
        );
        assert!(!native.to_string().contains("thoughtSignature"));
        let mut second = record.clone();
        second["output"][0]["call_id"] = json!("call-two");
        second["output"][0]["arguments"] = json!("{\"id\":2}");
        second["content"]["parts"][1]["functionCall"]["args"] = json!({"id":2});
        let second_response = json!({"status":"completed","output":second["output"]});
        save(
            &root,
            &provider,
            "session-one",
            "synthetic-gemini",
            &request,
            &second_response,
            &[second],
        )
        .unwrap();
        assert_eq!(
            load(&root, &provider, "session-one", "synthetic-gemini")
                .unwrap()
                .len(),
            2
        );
        assert!(load(&root, &provider, "session-two", "synthetic-gemini")
            .unwrap()
            .is_empty());
        let mut foreign = provider.clone();
        foreign.id = "other-provider".into();
        assert!(load(&root, &foreign, "session-one", "synthetic-gemini")
            .unwrap()
            .is_empty());
        let original = fs::read(root.join(FILE)).unwrap();
        record["content"]["parts"][1]["thoughtSignature"] = json!("");
        assert!(save(
            &root,
            &provider,
            "session-one",
            "synthetic-gemini",
            &request,
            &response,
            &[record]
        )
        .is_err());
        assert_eq!(fs::read(root.join(FILE)).unwrap(), original);
        fs::remove_dir_all(root).unwrap();
    }

    fn fixture() -> (PathBuf, Provider, Value, Value, Value) {
        let root = std::env::temp_dir().join(format!(
            "xwx-gemini-state-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let provider = Provider {
            id: "synthetic".into(),
            base_url: "http://synthetic.invalid".into(),
            bearer_token: "not-a-real-key".into(),
            ..Default::default()
        };
        let output = json!([{"type":"function_call","call_id":"call-one","name":"lookup","arguments":"{\"id\":1}"}]);
        let response = json!({"status":"completed","output":output});
        let request = json!({"model":"synthetic-gemini"});
        let record = json!({"content":{"role":"model","parts":[{"text":"thinking","thought":true},{"functionCall":{"name":"lookup","args":{"id":1}},"thoughtSignature":"synthetic-opaque"}]},"output":output});
        (root, provider, request, response, record)
    }

    #[test]
    fn signed_parts_are_private_and_bound_to_provider_session_model_and_call() {
        let (root, provider, request, response, record) = fixture();
        save(
            &root,
            &provider,
            "session-one",
            "synthetic-gemini",
            &request,
            &response,
            std::slice::from_ref(&record),
        )
        .unwrap();
        assert_eq!(
            load(&root, &provider, "session-one", "synthetic-gemini").unwrap(),
            vec![record]
        );
        for (session, model) in [
            ("session-two", "synthetic-gemini"),
            ("session-one", "other-model"),
            ("", "synthetic-gemini"),
        ] {
            assert!(load(&root, &provider, session, model).unwrap().is_empty());
        }
        let mut other = provider.clone();
        other.bearer_token = "different-synthetic-key".into();
        assert!(load(&root, &other, "session-one", "synthetic-gemini")
            .unwrap()
            .is_empty());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(root.join(FILE)).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_incomplete_and_mismatched_replies_cannot_publish_signed_state() {
        let (root, provider, request, mut response, record) = fixture();
        for status in ["failed", "incomplete", "in_progress"] {
            response["status"] = json!(status);
            save(
                &root,
                &provider,
                "session",
                "synthetic-gemini",
                &request,
                &response,
                std::slice::from_ref(&record),
            )
            .unwrap();
            assert!(!root.join(FILE).exists());
        }
        response["status"] = json!("completed");
        response["output"][0]["arguments"] = json!("{\"id\":2}");
        assert!(save(
            &root,
            &provider,
            "session",
            "synthetic-gemini",
            &request,
            &response,
            &[record]
        )
        .is_err());
        assert!(!root.join(FILE).exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn conflicting_call_identity_and_corrupt_document_preserve_existing_bytes() {
        let (root, provider, request, response, record) = fixture();
        save(
            &root,
            &provider,
            "session",
            "synthetic-gemini",
            &request,
            &response,
            std::slice::from_ref(&record),
        )
        .unwrap();
        let original = fs::read(root.join(FILE)).unwrap();
        let mut changed = record.clone();
        changed["content"]["parts"][1]["thoughtSignature"] = json!("other-opaque");
        assert!(save(
            &root,
            &provider,
            "session",
            "synthetic-gemini",
            &request,
            &response,
            &[changed]
        )
        .is_err());
        assert_eq!(fs::read(root.join(FILE)).unwrap(), original);
        fs::write(root.join(FILE), "foreign-corrupt-state").unwrap();
        assert!(load(&root, &provider, "session", "synthetic-gemini").is_err());
        assert_eq!(
            fs::read_to_string(root.join(FILE)).unwrap(),
            "foreign-corrupt-state"
        );
        fs::remove_dir_all(root).unwrap();
    }
}
