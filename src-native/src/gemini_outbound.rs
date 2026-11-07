//! Pure generateContent conversion. Opaque signatures belong only to the scoped
//! local sidecar; neither Responses nor capture payloads receive them.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn nonce() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        "gemini_{}_{}_{}",
        std::process::id(),
        millis(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Scrub protocol Parts, never arbitrary tool arguments/results or JSON schemas.
pub(super) fn sanitize(value: &Value) -> Value {
    fn content(value: &mut Value) {
        if let Some(parts) = value.get_mut("parts").and_then(Value::as_array_mut) {
            for part in parts {
                if let Some(object) = part.as_object_mut() {
                    object.remove("thoughtSignature");
                    object.remove("thought_signature");
                }
            }
        }
    }
    let mut value = value.clone();
    content(&mut value);
    if let Some(system) = value.get_mut("systemInstruction") {
        content(system);
    }
    if let Some(contents) = value.get_mut("contents").and_then(Value::as_array_mut) {
        for item in contents {
            content(item);
        }
    }
    if let Some(candidates) = value.get_mut("candidates").and_then(Value::as_array_mut) {
        for item in candidates {
            if let Some(value) = item.get_mut("content") {
                content(value);
            }
        }
    }
    value
}
fn call_id(response_id: &str, call: &Value, index: usize) -> String {
    use sha2::{Digest, Sha256};
    let digest = format!(
        "{:x}",
        Sha256::digest(format!("{response_id}\0{index}\0{call}").as_bytes())
    );
    format!("xwx_gemini_{}_{index}", &digest[..48])
}

#[cfg(test)]
pub(super) fn request(body: &Value) -> Result<(Value, protocol::ToolContext)> {
    request_with_records(body, &[])
}

fn image(value: &Value) -> Result<Value> {
    use base64::Engine;
    let url = value["image_url"]["url"]
        .as_str()
        .ok_or("Gemini 图片缺少地址")?;
    let (mime, encoded) = url
        .strip_prefix("data:")
        .and_then(|v| v.split_once(";base64,"))
        .ok_or("Gemini 转换仅支持内联 base64 图片，未静默获取外部文件")?;
    if ![
        "image/png",
        "image/jpeg",
        "image/webp",
        "image/heic",
        "image/heif",
    ]
    .contains(&mime)
        || encoded.len() > 28 * 1024 * 1024
        || base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .is_err()
    {
        return Err("Gemini 内联图片格式无效或超过大小限制".into());
    }
    Ok(json!({"inlineData":{"mimeType":mime,"data":encoded}}))
}

fn visible_parts(message: &Value) -> Result<Vec<Value>> {
    if let Some(content) = message["content"].as_str() {
        return Ok(if content.is_empty() {
            vec![]
        } else {
            vec![json!({"text":content})]
        });
    }
    let mut parts = vec![];
    for part in list(&message["content"]) {
        match text(part, "type") {
            "text" => {
                parts.push(json!({"text":part["text"].as_str().ok_or("Gemini 文本内容无效")?}))
            }
            "image_url" => parts.push(image(part)?),
            _ => return Err("Gemini 请求包含尚未支持的内容，原请求未改写".into()),
        }
    }
    Ok(parts)
}

// Normalize consecutive assistant messages into one turn. responses_chat emits
// visible text and pending tools as separate messages; their order stays intact.
fn turns(messages: &[Value]) -> Vec<Value> {
    let mut output: Vec<Value> = vec![];
    for message in messages {
        if message["role"] == "assistant" {
            if let Some(last) = output.last_mut().filter(|last| last["role"] == "assistant") {
                last["segments"]
                    .as_array_mut()
                    .unwrap()
                    .push(message.clone());
            } else {
                output.push(json!({"role":"assistant","segments":[message]}));
            }
        } else {
            output.push(message.clone());
        }
    }
    output
}
fn turn_identity(turn: &Value) -> Result<Value> {
    let mut visible = String::new();
    let mut thought = String::new();
    let mut calls = vec![];
    let mut ids = vec![];
    for message in list(&turn["segments"]) {
        if let Some(id) = message["_xwx_item_id"].as_str().filter(|id| !id.is_empty()) {
            ids.push(id);
        }
        for part in visible_parts(message)? {
            if part["text"].is_string() {
                visible.push_str(text(&part, "text"));
            } else {
                return Err("Gemini 模型历史不支持图片输出".into());
            }
        }
        thought.push_str(text(message, "reasoning_content"));
        for call in list(&message["tool_calls"]) {
            let arguments: Value = serde_json::from_str(text(&call["function"], "arguments"))
                .map_err(|_| "Gemini 工具参数 JSON 无效")?;
            if !arguments.is_object()
                || text(call, "id").is_empty()
                || text(&call["function"], "name").is_empty()
            {
                return Err("Gemini 工具调用缺少完整身份或对象参数".into());
            }
            calls.push(
                json!({"id":call["id"],"name":call["function"]["name"],"arguments":arguments}),
            );
        }
    }
    Ok(json!({"text":visible,"thought":thought,"calls":calls,"ids":ids}))
}
fn turn_matches(saved: &Value, identity: &Value) -> bool {
    // Visible text alone cannot identify a signed turn, even within one client.
    if list(&identity["calls"]).is_empty() && list(&identity["ids"]).is_empty() {
        return false;
    }
    let text_matches = saved["text"] == identity["text"]
        || (!list(&identity["calls"]).is_empty()
            && text(saved, "text").trim_end() == text(identity, "text").trim_end());
    let ids_match = list(&identity["ids"]).is_empty() || saved["ids"] == identity["ids"];
    let thought_matches =
        text(identity, "thought").is_empty() || saved["thought"] == identity["thought"];
    saved["calls"] == identity["calls"] && text_matches && ids_match && thought_matches
}

// One exact-model policy drives both client catalogs and outbound validation.
// Sources: Google's thinking model table and OpenAI compatibility effort table.
// Unknown aliases and image variants deliberately do not inherit text controls.
pub(super) fn thinking_levels(model: &str) -> &'static [&'static str] {
    match model.strip_prefix("models/").unwrap_or(model) {
        "gemini-2.5-pro" => &["minimal", "low", "medium", "high"],
        "gemini-2.5-flash" | "gemini-2.5-flash-lite" => {
            &["none", "minimal", "low", "medium", "high"]
        }
        "gemini-3.1-pro" | "gemini-3.1-pro-preview" | "gemini-4-argon" | "gemini-3.8-flash" => {
            &["low", "medium", "high"]
        }
        "gemini-3-flash"
        | "gemini-3-flash-preview"
        | "gemini-3.1-flash-lite"
        | "gemini-3.1-flash-lite-preview"
        | "gemini-3.6-flash"
        | "gemini-3.5-flash-lite" => &["minimal", "low", "medium", "high"],
        "gemini-3-pro" | "gemini-3-pro-preview" => &["low", "high"],
        _ => &[],
    }
}
pub(super) fn default_thinking_level(model: &str) -> Option<&'static str> {
    match model.strip_prefix("models/").unwrap_or(model) {
        "gemini-3.1-pro"
        | "gemini-3.1-pro-preview"
        | "gemini-3-pro"
        | "gemini-3-pro-preview"
        | "gemini-3-flash"
        | "gemini-3-flash-preview" => Some("high"),
        "gemini-3.5-flash-lite" => Some("minimal"),
        // The 2.5 service default is dynamic; medium is a supported client
        // selector default only, not a claim about Google's dynamic budget.
        model if !thinking_levels(model).is_empty() => Some("medium"),
        _ => None,
    }
}
fn thinking(model: &str, effort: &str) -> Result<Value> {
    if !thinking_levels(model).contains(&effort) {
        return Err("此 Gemini 型号不支持指定推理等级，未自动降级".into());
    }
    let family = model.strip_prefix("models/").unwrap_or(model);
    if [
        "gemini-2.5-pro",
        "gemini-2.5-flash",
        "gemini-2.5-flash-lite",
    ]
    .contains(&family)
    {
        let budget = match effort {
            "none" => 0,
            "minimal" | "low" => 1024,
            "medium" => 8192,
            "high" => 24576,
            _ => unreachable!("validated effort"),
        };
        Ok(json!({"thinkingBudget":budget}))
    } else {
        Ok(json!({"thinkingLevel":effort.to_ascii_uppercase()}))
    }
}

/// Records must already be loaded under the caller's provider/account/session/
/// model scope. They are exact original model Content plus visible Responses.
pub(super) fn request_with_records(
    body: &Value,
    records: &[Value],
) -> Result<(Value, protocol::ToolContext)> {
    if !body.is_object() {
        return Err("Gemini 请求必须是对象".into());
    }
    for key in body.as_object().unwrap().keys() {
        if ![
            "model",
            "input",
            "instructions",
            "tools",
            "tool_choice",
            "parallel_tool_calls",
            "stream",
            "stream_options",
            "max_output_tokens",
            "max_tokens",
            "temperature",
            "top_p",
            "seed",
            "stop",
            "reasoning",
            "text",
            "include",
            "metadata",
            "client_metadata",
            "user",
            "store",
            "prompt_cache_key",
            "prompt_cache_retention",
            "truncation",
            "safety_identifier",
            "n",
            "previous_response_id",
            "conversation",
            "prompt",
            "background",
            "frequency_penalty",
            "presence_penalty",
            "logit_bias",
            "logprobs",
            "top_logprobs",
            "service_tier",
        ]
        .contains(&key.as_str())
        {
            return Err(format!("Gemini 转换尚未支持请求字段 {key}，未静默忽略"));
        }
    }
    if body
        .get("client_metadata")
        .is_some_and(|value| !value.is_null() && !value.is_object())
    {
        return Err("Gemini 客户端路由元数据必须是对象或 null".into());
    }
    if body
        .get("instructions")
        .is_some_and(|v| !v.is_null() && !v.is_string())
    {
        return Err("Gemini instructions 必须是文本".into());
    }
    if let Some(input) = body["input"].as_array() {
        for item in input {
            if !item.is_object() {
                return Err("Gemini input 项必须是对象".into());
            }
            if item.get("type").is_some_and(|v| {
                !matches!(
                    v.as_str(),
                    Some(
                        "message"
                            | "function_call"
                            | "custom_tool_call"
                            | "tool_search_call"
                            | "function_call_output"
                            | "custom_tool_call_output"
                            | "tool_search_output"
                            | "reasoning"
                            | "compaction"
                            | "additional_tools"
                    )
                )
            }) {
                return Err("Gemini 输入包含尚未支持的项目类型".into());
            }
            if item.get("role").is_some_and(|v| {
                !matches!(
                    v.as_str(),
                    Some("user" | "assistant" | "developer" | "system")
                )
            }) {
                return Err("Gemini 输入消息角色无效".into());
            }
        }
    } else if !body["input"].is_string() {
        return Err("Gemini input 必须是文本或数组".into());
    }
    for key in [
        "previous_response_id",
        "conversation",
        "prompt",
        "background",
        "frequency_penalty",
        "presence_penalty",
        "logit_bias",
        "logprobs",
        "top_logprobs",
        "service_tier",
    ] {
        if body.get(key).is_some_and(|v| !v.is_null() && v != false) {
            return Err(format!("Gemini 转换不支持尚未展开或无法等价表达的 {key}"));
        }
    }
    if body["n"].as_u64().is_some_and(|n| n != 1) {
        return Err("Gemini 转换只支持单个候选".into());
    }
    if body["text"]["verbosity"]
        .as_str()
        .is_some_and(|v| v != "medium")
    {
        return Err("Gemini 无法等价设置该文本详细程度".into());
    }
    if body["reasoning"].as_object().is_some_and(|o| {
        o.keys()
            .any(|k| !["effort", "summary"].contains(&k.as_str()))
    }) {
        return Err("Gemini 不支持该推理配置字段".into());
    }
    if body["reasoning"]["summary"]
        .as_str()
        .is_some_and(|v| v != "auto" && v != "none")
    {
        return Err("Gemini 无法等价指定该推理摘要形式".into());
    }
    let (chat, mut context) = protocol::responses_chat_history(body)?;
    // Gemini has no disable-parallel request switch. Enforce the client's
    // contract on the returned calls instead of pretending an API flag exists.
    context.gemini_single_tool = body["parallel_tool_calls"] == false;
    context.gemini_call_scope = nonce();
    let mut saved = vec![];
    for record in records {
        if record["content"]["role"] != "model"
            || !record["content"]["parts"].is_array()
            || !record["output"].is_array()
        {
            return Err("Gemini 本地签名记录损坏，未猜测或补造签名".into());
        }
        let mut source = body.clone();
        source["input"] = record["output"].clone();
        source.as_object_mut().unwrap().remove("instructions");
        let normalized = protocol::responses_chat_history(&source)?.0;
        let grouped = turns(list(&normalized["messages"]));
        if grouped.len() != 1 || grouped[0]["role"] != "assistant" {
            return Err("Gemini 本地签名记录没有完整模型轮次".into());
        }
        saved.push((turn_identity(&grouped[0])?, &record["content"]));
    }
    let mut contents: Vec<Value> = vec![];
    let mut system = vec![];
    let mut known: BTreeMap<String, (String, Option<String>)> = BTreeMap::new();
    let mut answered = BTreeSet::new();
    let mut foreign_calls = BTreeSet::new();
    let mut previous_tool_result = false;
    // Images returned by tools follow the whole functionResponse group as one
    // user turn, so parallel results stay together and the image stays visible.
    let mut tool_images: Vec<Value> = vec![];
    let mut last_tool_id = String::new();
    for turn in turns(list(&chat["messages"])) {
        let role = text(&turn, "role");
        if role == "system" {
            for part in visible_parts(&turn)? {
                if !part["text"].is_string() {
                    return Err("Gemini 系统指令仅支持文本".into());
                }
                system.push(part);
            }
            continue;
        }
        let mut parts = vec![];
        let native_role;
        if role == "assistant" {
            // A replayed signed model turn can return early below. Flush the
            // preceding tool images before it so later rounds keep their order.
            if !tool_images.is_empty() {
                contents.push(json!({"role":"user","parts":std::mem::take(&mut tool_images)}));
            }
            native_role = "model";
            let identity = turn_identity(&turn)?;
            let matching: Vec<_> = saved
                .iter()
                .filter(|(visible, _)| turn_matches(visible, &identity))
                .collect();
            if matching.len() > 1 {
                return Err("Gemini 签名轮次匹配不唯一，未猜测历史".into());
            }
            let ids: BTreeSet<_> = list(&identity["calls"])
                .iter()
                .map(|call| text(call, "id"))
                .collect();
            if saved.iter().any(|(visible, _)| {
                !turn_matches(visible, &identity)
                    && list(&visible["calls"])
                        .iter()
                        .any(|call| ids.contains(text(call, "id")))
            }) {
                return Err("Gemini 工具历史与本地签名记录不一致，原签名未复用".into());
            }
            if let Some((_, original)) = matching.first() {
                let native_calls: Vec<_> = list(&original["parts"])
                    .iter()
                    .filter_map(|part| part.get("functionCall"))
                    .collect();
                if native_calls.len() != list(&identity["calls"]).len() {
                    return Err("Gemini 签名工具记录数量不一致".into());
                }
                for (visible, native) in list(&identity["calls"]).iter().zip(native_calls) {
                    if visible["name"] != native["name"] || visible["arguments"] != native["args"] {
                        return Err("Gemini 签名工具内容不一致".into());
                    }
                    if known
                        .insert(
                            text(visible, "id").into(),
                            (
                                text(native, "name").into(),
                                native["id"].as_str().map(str::to_owned),
                            ),
                        )
                        .is_some()
                    {
                        return Err("Gemini 历史工具调用 ID 重复".into());
                    }
                }
                let mut content = (*original).clone();
                // Some relays append an empty text Part after a function call.
                // Gemini rejects it on continuation; signed Parts stay exact.
                content["parts"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|part| part["text"] != "" || part.get("thoughtSignature").is_some());
                contents.push(content);
                previous_tool_result = false;
                continue;
            }
            if list(&identity["calls"])
                .iter()
                .any(|call| text(call, "id").starts_with("xwx_gemini_"))
            {
                return Err(
                    "Gemini 工具历史缺少当前连接、会话和模型的本地记录，未跨作用域复用签名".into(),
                );
            }
            for message in list(&turn["segments"]) {
                parts.extend(visible_parts(message)?);
                for call in list(&message["tool_calls"]) {
                    let args: Value = serde_json::from_str(text(&call["function"], "arguments"))
                        .map_err(|_| "Gemini 工具参数 JSON 无效")?;
                    let id = text(call, "id");
                    let name = text(&call["function"], "name");
                    if known
                        .insert(id.into(), (name.into(), Some(id.into())))
                        .is_some()
                    {
                        return Err("Gemini 历史工具调用 ID 重复".into());
                    }
                    // Another model has no Gemini signature. Preserve its exact
                    // completed call as text rather than inventing a signature.
                    if matches!(
                        text(body, "model"),
                        "gemini-4-argon"
                            | "gemini-3.1-pro-preview"
                            | "gemini-3-pro-preview"
                            | "gemini-3-flash-preview"
                    ) {
                        foreign_calls.insert(id.to_owned());
                        parts.push(json!({"text":json!({"type":"function_call","call_id":id,"name":name,"arguments":args}).to_string()}));
                    } else {
                        parts.push(json!({"functionCall":{"name":name,"args":args,"id":id}}));
                    }
                }
            }
        } else if role == "tool" {
            native_role = "user";
            let id = text(&turn, "tool_call_id");
            last_tool_id = id.to_owned();
            let (name, native_id) = known.get(id).ok_or("Gemini 工具结果没有对应的完整调用")?;
            if !answered.insert(id.to_owned()) {
                return Err("Gemini 同一工具调用重复提供结果".into());
            }
            let content = &turn["content"];
            let output = content
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .unwrap_or_else(|| content.clone());
            let output = if output.is_object() {
                output
            } else {
                json!({"output":output})
            };
            let mut result = json!({"name":name,"response":output});
            if let Some(id) = native_id {
                result["id"] = json!(id);
            }
            if foreign_calls.contains(id) {
                parts.push(json!({"text":json!({"type":"function_call_output","call_id":id,"name":name,"output":output}).to_string()}));
            } else {
                parts.push(json!({"functionResponse":result}));
            }
        } else if role == "user" {
            native_role = "user";
            parts = visible_parts(&turn)?;
            if previous_tool_result
                && !parts.is_empty()
                && parts.iter().all(|part| part.get("inlineData").is_some())
            {
                tool_images
                    .push(json!({"text":format!("Image output of tool call {last_tool_id}:")}));
                tool_images.extend(parts);
                continue;
            }
        } else {
            return Err("Gemini 不支持该消息角色".into());
        }
        if parts.is_empty() {
            return Err("Gemini 轮次没有可转换内容".into());
        }
        let tool_result = role == "tool";
        if !tool_result && !tool_images.is_empty() {
            contents.push(json!({"role":"user","parts":std::mem::take(&mut tool_images)}));
            previous_tool_result = false;
        }
        if let Some(last) = contents
            .last_mut()
            .filter(|last| last["role"] == native_role && previous_tool_result == tool_result)
        {
            last["parts"].as_array_mut().unwrap().extend(parts);
        } else {
            contents.push(json!({"role":native_role,"parts":parts}));
        }
        previous_tool_result = tool_result;
    }
    if !tool_images.is_empty() {
        contents.push(json!({"role":"user","parts":tool_images}));
    }
    if known.keys().any(|id| !answered.contains(id)) {
        return Err("Gemini 历史工具调用缺少结果，未补造结果".into());
    }
    if contents.is_empty() {
        return Err("Gemini 请求没有内容".into());
    }
    let mut out = json!({"contents":contents});
    if !system.is_empty() {
        out["systemInstruction"] = json!({"parts":system});
    }
    let mut config = json!({});
    for (from, to) in [
        ("max_output_tokens", "maxOutputTokens"),
        ("max_tokens", "maxOutputTokens"),
        ("temperature", "temperature"),
        ("top_p", "topP"),
        ("seed", "seed"),
    ] {
        if let Some(value) = body.get(from).filter(|v| !v.is_null()) {
            if !value.is_number() {
                return Err(format!("Gemini {from} 必须是数值"));
            }
            config[to] = value.clone();
        }
    }
    if let Some(effort) = body["reasoning"]["effort"].as_str() {
        config["thinkingConfig"] = thinking(text(body, "model"), effort)?;
    }
    if let Some(stop) = body.get("stop") {
        config["stopSequences"] = if stop.is_string() {
            json!([stop])
        } else if stop.is_array() && list(stop).iter().all(Value::is_string) {
            stop.clone()
        } else {
            return Err("Gemini stop 必须是文本或文本数组".into());
        };
    }
    let format = &body["text"]["format"];
    match format["type"].as_str() {
        None | Some("text") => {}
        Some("json_object") => config["responseMimeType"] = json!("application/json"),
        Some("json_schema") if format["schema"].is_object() => {
            config["responseMimeType"] = json!("application/json");
            config["responseJsonSchema"] = format["schema"].clone();
        }
        _ => return Err("Gemini 不支持该输出格式".into()),
    }
    if !config.as_object().unwrap().is_empty() {
        out["generationConfig"] = config;
    }
    if !list(&chat["tools"]).is_empty() {
        let mut declarations = vec![];
        for tool in list(&chat["tools"]) {
            let function = &tool["function"];
            let name = text(function, "name");
            if name.is_empty()
                || name.len() > 64
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || ['_', '-', '.'].contains(&c))
            {
                return Err("Gemini 工具名称无法无损表达".into());
            }
            if !function["parameters"].is_object() {
                return Err("Gemini 工具 schema 必须是对象".into());
            }
            declarations.push(json!({"name":name,"description":function["description"],"parametersJsonSchema":function["parameters"]}));
        }
        out["tools"] = json!([{"functionDeclarations":declarations}]);
        if let Some(choice) = chat.get("tool_choice") {
            let choice = match choice.as_str() {
                Some("auto") => json!({"mode":"AUTO"}),
                Some("none") => json!({"mode":"NONE"}),
                Some("required") => json!({"mode":"ANY"}),
                None if choice["function"]["name"].is_string() => {
                    json!({"mode":"ANY","allowedFunctionNames":[choice["function"]["name"]]})
                }
                _ => return Err("Gemini 不支持该工具选择策略".into()),
            };
            out["toolConfig"] = json!({"functionCallingConfig":choice});
        }
    }
    Ok((out, context))
}

pub(super) struct Stream {
    id: String,
    call_scope: String,
    started: bool,
    native_id: Option<String>,
    model: String,
    parts: Vec<Value>,
    call_ids: Vec<String>,
    seen_ids: BTreeSet<String>,
    terminal: Option<String>,
    usage: Option<Value>,
    failed: bool,
}
impl Default for Stream {
    fn default() -> Self {
        Self {
            id: nonce(),
            call_scope: String::new(),
            started: false,
            native_id: None,
            model: String::new(),
            parts: vec![],
            call_ids: vec![],
            seen_ids: BTreeSet::new(),
            terminal: None,
            usage: None,
            failed: false,
        }
    }
}
impl Stream {
    pub(super) fn for_context(context: &protocol::ToolContext) -> Self {
        Self {
            call_scope: context.gemini_call_scope.clone(),
            ..Default::default()
        }
    }
    pub(super) fn push(&mut self, value: &Value) -> Result<Value> {
        if self.failed {
            return Err("Gemini 流已失败".into());
        }
        let result = self.push_inner(value);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn push_inner(&mut self, value: &Value) -> Result<Value> {
        if !value.is_object() || value.get("error").is_some_and(|v| !v.is_null()) {
            return Err("Gemini 上游返回错误，响应未完成".into());
        }
        if value
            .as_object()
            .unwrap()
            .keys()
            .any(|key| key.starts_with("_xwx"))
        {
            return Err("Gemini 上游包含保留的本地元数据字段".into());
        }
        if let Some(id) = value["responseId"].as_str().filter(|id| !id.is_empty()) {
            if self
                .native_id
                .as_deref()
                .is_some_and(|previous| previous != id)
            {
                return Err("Gemini 流的响应身份发生变化".into());
            }
            if self.native_id.is_none() {
                // responseId is optional per chunk. A first late native ID may
                // not change the local basis of already emitted tool IDs.
                if !self.started {
                    self.id = id.into();
                }
                self.native_id = Some(id.into());
            }
        }
        self.started = true;
        if value["promptFeedback"]["blockReason"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s != "BLOCK_REASON_UNSPECIFIED")
        {
            return Err("Gemini 请求被上游拦截，未产生完整响应".into());
        }
        if list(&value["candidates"]).len() > 1 {
            return Err("Gemini 转换只支持一个候选".into());
        }
        if let Some(model) = value["modelVersion"].as_str() {
            self.model = model.into();
        }
        let mut delta = json!({});
        let candidate = &value["candidates"][0];
        if candidate["index"].as_u64().is_some_and(|i| i != 0) {
            return Err("Gemini 候选索引无效".into());
        }
        if self.terminal.is_some() && !list(&candidate["content"]["parts"]).is_empty() {
            return Err("Gemini 终止后继续返回内容".into());
        }
        let mut visible = String::new();
        let mut thought = String::new();
        let mut calls = vec![];
        for part in list(&candidate["content"]["parts"]) {
            if !part.is_object()
                || part.as_object().unwrap().keys().any(|key| {
                    !["text", "thought", "thoughtSignature", "functionCall"].contains(&key.as_str())
                })
            {
                return Err("Gemini 返回尚不支持的内容类型".into());
            }
            if part.get("thoughtSignature").is_some_and(|v| !v.is_string()) {
                return Err("Gemini 签名格式无效".into());
            }
            if part.get("text").is_some() && part.get("functionCall").is_some() {
                return Err("Gemini Part 同时包含互斥内容".into());
            }
            if let Some(text) = part.get("text") {
                let text = text.as_str().ok_or("Gemini 文本增量无效")?;
                if part["thought"] == true {
                    thought.push_str(text);
                } else {
                    visible.push_str(text);
                }
            } else if let Some(call) = part.get("functionCall") {
                if text(call, "name").is_empty()
                    || !call["args"].is_object()
                    || call.get("partialArgs").is_some()
                    || call.get("willContinue").is_some()
                {
                    return Err("Gemini 工具调用不完整或使用尚不支持的参数流".into());
                }
                let index = self.call_ids.len();
                let native_id = call["id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                if native_id
                    .as_ref()
                    .is_some_and(|id| !self.seen_ids.insert(id.clone()))
                {
                    return Err("Gemini 工具调用 ID 重复，未合并同名调用".into());
                }
                if index >= 4096 {
                    return Err("Gemini 工具调用数量超过上限".into());
                }
                let id = call_id(&format!("{}\0{}", self.call_scope, self.id), call, index);
                self.call_ids.push(id.clone());
                calls.push(json!({"index":index,"id":id,"type":"function","function":{"name":call["name"],"arguments":call["args"].to_string()}}));
            } else if part.get("thoughtSignature").is_none() {
                return Err("Gemini 返回空内容部件".into());
            }
            self.parts.push(part.clone());
        }
        if !visible.is_empty() {
            delta["content"] = json!(visible);
        }
        if !thought.is_empty() {
            delta["reasoning_content"] = json!(thought);
        }
        if !calls.is_empty() {
            delta["tool_calls"] = json!(calls);
        }
        if let Some(usage) = value.get("usageMetadata") {
            if !usage.is_object()
                || [
                    "promptTokenCount",
                    "candidatesTokenCount",
                    "totalTokenCount",
                    "cachedContentTokenCount",
                    "thoughtsTokenCount",
                    "toolUsePromptTokenCount",
                ]
                .iter()
                .any(|key| usage.get(*key).is_some_and(|v| v.as_u64().is_none()))
            {
                return Err("Gemini 用量数据无效".into());
            }
            let mut merged = self.usage.clone().unwrap_or_else(|| json!({}));
            for (key, value) in usage.as_object().unwrap() {
                merged[key] = value.clone();
            }
            let normalized = trace_usage::normalize(&json!({"usageMetadata":merged}), "gemini");
            if !list(&normalized["invalidFields"]).is_empty() {
                return Err("Gemini 用量计数无效或不一致".into());
            }
            // Counts are cumulative, but fields can be absent in a frame.
            // Overwrite only supplied fields; never sum or invent absent ones.
            self.usage = Some(merged);
        }
        if let Some(reason) = candidate["finishReason"].as_str() {
            if !["STOP", "MAX_TOKENS"].contains(&reason) {
                return Err("Gemini 未正常结束，未将拦截或无效工具标记为成功".into());
            }
            if self
                .terminal
                .as_deref()
                .is_some_and(|previous| previous != reason)
            {
                return Err("Gemini 终止状态不一致".into());
            }
            if reason == "MAX_TOKENS" && !self.call_ids.is_empty() {
                return Err("Gemini 工具输出被截断，未执行工具".into());
            }
            self.terminal = Some(reason.into());
        }
        Ok(
            json!({"id":self.id,"model":self.model,"choices":[{"index":0,"delta":delta,"finish_reason":self.terminal.as_deref().map(|r|if r=="MAX_TOKENS"{"length"}else if self.call_ids.is_empty(){"stop"}else{"tool_calls"})}],"usage":self.usage.as_ref().map(chat_usage)}),
        )
    }
    pub(super) fn finish(&self) -> Result<Value> {
        if self.failed || self.terminal.is_none() {
            return Err("Gemini 流未完整结束，未伪造成功终止".into());
        }
        let mut value = json!({"responseId":self.id,"modelVersion":self.model,"candidates":[{"index":0,"content":{"role":"model","parts":self.parts},"finishReason":self.terminal}]});
        if let Some(usage) = &self.usage {
            value["usageMetadata"] = usage.clone();
        }
        Ok(value)
    }
}

fn chat_usage(value: &Value) -> Value {
    let normalized = trace_usage::normalize(&json!({"usageMetadata":value}), "gemini");
    let mut usage = json!({});
    for (from, to) in [
        ("inputTotalTokens", "prompt_tokens"),
        ("outputTokens", "completion_tokens"),
        ("totalTokens", "total_tokens"),
    ] {
        if let Some(count) = normalized[from].as_u64() {
            usage[to] = json!(count);
        }
    }
    if let Some(count) = normalized["cacheReadTokens"].as_u64() {
        usage["prompt_tokens_details"] = json!({"cached_tokens":count});
    }
    if let Some(count) = normalized["reasoningTokens"].as_u64() {
        usage["completion_tokens_details"] = json!({"reasoning_tokens":count});
    }
    usage
}

fn normalized(value: &Value, scope: &str) -> Result<Value> {
    let mut stream = Stream {
        call_scope: scope.into(),
        ..Default::default()
    };
    stream.push(value)?;
    let final_value = stream.finish()?;
    let mut visible = String::new();
    let mut thought = String::new();
    let mut calls = vec![];
    let mut index = 0;
    for part in list(&final_value["candidates"][0]["content"]["parts"]) {
        if let Some(value) = part["text"].as_str() {
            if part["thought"] == true {
                thought.push_str(value);
            } else {
                visible.push_str(value);
            }
        }
        if let Some(call) = part.get("functionCall") {
            calls.push(json!({"id":stream.call_ids[index],"type":"function","function":{"name":call["name"],"arguments":call["args"].to_string()}}));
            index += 1;
        }
    }
    Ok(
        json!({"id":value["responseId"].as_str().unwrap_or(&stream.id),"model":value["modelVersion"],"choices":[{"message":{"role":"assistant","content":visible,"reasoning_content":thought,"tool_calls":calls},"finish_reason":if stream.terminal.as_deref()==Some("MAX_TOKENS"){"length"}else if calls.is_empty(){"stop"}else{"tool_calls"}}],"usage":stream.usage.as_ref().map(chat_usage)}),
    )
}

pub(super) fn validate(value: &Value) -> Result<()> {
    normalized(value, "").map(|_| ())
}
pub(super) fn response(value: &Value, context: &protocol::ToolContext) -> Result<Value> {
    if context.gemini_single_tool
        && list(&value["candidates"][0]["content"]["parts"])
            .iter()
            .filter(|part| part.get("functionCall").is_some())
            .count()
            > 1
    {
        return Err("客户端禁止并行工具调用，但 Gemini 返回了多个调用；未执行工具".into());
    }
    Ok(protocol::chat_response(
        &normalized(value, &context.gemini_call_scope)?,
        context,
    ))
}
pub(super) fn signature_records(value: &Value, actual_response: &Value) -> Result<Vec<Value>> {
    validate(value)?;
    let content = &value["candidates"][0]["content"];
    if !list(&content["parts"])
        .iter()
        .any(|part| part.get("thoughtSignature").is_some() || part.get("functionCall").is_some())
    {
        return Ok(vec![]);
    }
    if actual_response["status"] != "completed" || !actual_response["output"].is_array() {
        return Ok(vec![]);
    }
    Ok(vec![
        json!({"content":content,"output":actual_response["output"]}),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Value {
        json!({"model":"gemini-2.5-flash","input":"你好","parallel_tool_calls":false,"reasoning":{"effort":"medium"},"text":{"format":{"type":"text"},"verbosity":"medium"}})
    }
    fn function_body() -> Value {
        let mut body = base();
        body["tools"] = json!([{"type":"function","name":"lookup","parameters":{"type":"object","properties":{"snake_case":{"type":"string"}},"required":["snake_case"],"additionalProperties":false}}]);
        body
    }
    fn native(parts: Value, finish: &str) -> Value {
        json!({"responseId":"native-turn-one","modelVersion":"gemini-2.5-flash","candidates":[{"index":0,"content":{"role":"model","parts":parts},"finishReason":finish}],"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":3,"thoughtsTokenCount":2,"totalTokenCount":15,"cachedContentTokenCount":4}})
    }

    #[test]
    fn gemini_request_maps_sdk_defaults_system_inline_image_and_schema_without_renaming() {
        let mut body = function_body();
        body["instructions"] = json!("system rule");
        body["input"] = json!([{"role":"user","content":[{"type":"input_text","text":"你好"},{"type":"input_image","image_url":"data:image/png;base64,aGVsbG8="}]}]);
        body["tool_choice"] = json!("required");
        let (out, context) = request(&body).unwrap();
        assert!(context.gemini_single_tool);
        assert!(out.get("model").is_none() && out.get("stream").is_none());
        assert_eq!(out["systemInstruction"]["parts"][0]["text"], "system rule");
        assert_eq!(
            out["contents"][0]["parts"][1]["inlineData"]["data"],
            "aGVsbG8="
        );
        assert_eq!(
            out["generationConfig"]["thinkingConfig"]["thinkingBudget"],
            8192
        );
        assert!(out["generationConfig"]["thinkingConfig"]
            .get("includeThoughts")
            .is_none());
        assert_eq!(
            out["tools"][0]["functionDeclarations"][0]["parametersJsonSchema"],
            body["tools"][0]["parameters"]
        );
        assert_eq!(out["toolConfig"]["functionCallingConfig"]["mode"], "ANY");
    }

    #[test]
    fn unsigned_foreign_tool_history_preserves_context_without_a_fake_signature() {
        let input = json!([
            {"role":"user","content":"read profile"},
            {"type":"function_call","call_id":"toolu-foreign","namespace":"mcp__calendar","name":"profile","arguments":"{}"},
            {"type":"function_call_output","call_id":"toolu-foreign","output":"profile result"},
            {"role":"user","content":"continue"}
        ]);
        let (request, _) = request(&json!({"model":"gemini-4-argon","input":input})).unwrap();
        assert_eq!(request["contents"][1]["parts"][0].get("functionCall"), None);
        assert_eq!(
            request["contents"][2]["parts"][0].get("functionResponse"),
            None
        );
        assert!(request["contents"][1]["parts"][0]["text"]
            .as_str()
            .unwrap()
            .contains("mcp__calendar__profile"));
        assert!(request["contents"][2]["parts"][0]["text"]
            .as_str()
            .unwrap()
            .contains("profile result"));
        assert!(!request.to_string().contains("thoughtSignature"));
    }

    #[test]
    fn identical_signed_text_turns_use_the_original_message_identity() {
        let body = json!({"model":"gemini-2.5-flash","input":"hello"});
        let (_, context) = request(&body).unwrap();
        let value = native(
            json!([{"text":"same answer","thoughtSignature":"signature-one"}]),
            "STOP",
        );
        let first = response(&value, &context).unwrap();
        let mut second = first.clone();
        second["output"][0]["id"] = json!("second-message");
        let mut second_native = value.clone();
        second_native["candidates"][0]["content"]["parts"][0]["thoughtSignature"] =
            json!("signature-two");
        let mut records = signature_records(&value, &first).unwrap();
        records.extend(signature_records(&second_native, &second).unwrap());
        let input = json!([{"role":"user","content":"hello"}, first["output"][0], {"role":"user","content":"again"}, second["output"][0], {"role":"user","content":"continue"}]);
        let (request, _) =
            request_with_records(&json!({"model":"gemini-2.5-flash","input":input}), &records)
                .unwrap();
        assert_eq!(
            request["contents"][1]["parts"][0]["thoughtSignature"],
            "signature-one"
        );
        assert_eq!(
            request["contents"][3]["parts"][0]["thoughtSignature"],
            "signature-two"
        );
        assert!(!request.to_string().contains("_xwx_item_id"));
    }

    #[test]
    fn text_without_original_item_ids_never_recovers_a_signature() {
        let identity = json!({"text":"same answer","thought":"","calls":[],"ids":[]});
        let saved =
            json!({"text":"same answer","thought":"private thought","calls":[],"ids":["msg_one"]});
        assert!(!turn_matches(&saved, &identity));
        let different = json!({"text":"same answer","thought":"","calls":[],"ids":["msg_two"]});
        assert!(!turn_matches(&saved, &different));
    }

    #[test]
    fn identical_upstream_ids_and_calls_get_distinct_request_identities() {
        let (_, first) = request(&function_body()).unwrap();
        let (_, second) = request(&function_body()).unwrap();
        let value = native(
            json!([{"functionCall":{"name":"lookup","args":{"snake_case":"same"}}}]),
            "STOP",
        );
        let a = response(&value, &first).unwrap();
        let b = response(&value, &second).unwrap();
        assert_ne!(a["output"][0]["call_id"], b["output"][0]["call_id"]);
        let mut stream = Stream::for_context(&first);
        let delta = stream.push(&value).unwrap();
        assert_eq!(
            delta["choices"][0]["delta"]["tool_calls"][0]["id"],
            a["output"][0]["call_id"]
        );
    }

    #[test]
    fn client_search_continuation_keeps_signatures_and_omits_unsigned_empty_text() {
        let search = json!({"type":"tool_search","execution":"client","parameters":{"type":"object","properties":{"query":{"type":"string"}},"required":["query"]}});
        let body = json!({"model":"gemini-2.5-flash","input":"discover tools","tools":[search]});
        let (_, context) = request(&body).unwrap();
        let value = native(
            json!([
                {"functionCall":{"id":"search-native","name":"tool_search","args":{"query":"calendar"}},"thoughtSignature":"private-search-signature"},
                {"text":""}
            ]),
            "STOP",
        );
        let out = response(&value, &context).unwrap();
        assert_eq!(out["output"][0]["type"], "tool_search_call");
        let records = signature_records(&value, &out).unwrap();
        let mut continued = body;
        continued["input"] = json!([
            {"role":"user","content":"discover tools"},
            out["output"][0],
            {"type":"tool_search_output","call_id":out["output"][0]["call_id"],"execution":"client","tools":[{"type":"function","name":"calendar","parameters":{"type":"object","properties":{}}}]}
        ]);
        let (request, _) = request_with_records(&continued, &records).unwrap();
        assert_eq!(request["contents"][1]["parts"].as_array().unwrap().len(), 1);
        assert_eq!(
            request["contents"][1]["parts"][0]["thoughtSignature"],
            "private-search-signature"
        );
        assert_eq!(
            request["tools"][0]["functionDeclarations"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            request["contents"][2]["parts"][0]["functionResponse"]["name"],
            "tool_search"
        );
    }

    #[test]
    fn gemini_namespace_custom_tool_is_reversible_and_parallel_false_is_enforced() {
        let mut body = base();
        body["tools"] = json!([{"type":"namespace","name":"editing","tools":[{"type":"custom","name":"apply_patch","description":"patch"}]}]);
        let (request, context) = request(&body).unwrap();
        assert_eq!(
            request["tools"][0]["functionDeclarations"][0]["name"],
            "editing__apply_patch"
        );
        let value = native(
            json!([{"functionCall":{"id":"native-call","name":"editing__apply_patch","args":{"input":"*** Begin Patch\n你好\n*** End Patch"}}}]),
            "STOP",
        );
        let out = response(&value, &context).unwrap();
        assert_eq!(out["output"][0]["type"], "custom_tool_call");
        assert_eq!(out["output"][0]["namespace"], "editing");
        assert_eq!(out["output"][0]["name"], "apply_patch");
        assert_eq!(
            out["output"][0]["input"],
            "*** Begin Patch\n你好\n*** End Patch"
        );
        let two = native(
            json!([{"functionCall":{"name":"editing__apply_patch","args":{"input":"a"}}},{"functionCall":{"name":"editing__apply_patch","args":{"input":"b"}}}]),
            "STOP",
        );
        assert!(response(&two, &context).is_err());
        body["parallel_tool_calls"] = json!(true);
        let context = request_with_records(&body, &[]).unwrap().1;
        assert_eq!(list(&response(&two, &context).unwrap()["output"]).len(), 2);
    }

    #[test]
    fn gemini_signed_complete_content_replays_exactly_and_scope_or_mutation_fails() {
        let body = function_body();
        let context = request(&body).unwrap().1;
        let content = json!([{"thought":true,"text":"visible summary","thoughtSignature":"opaque-text-secret"},{"functionCall":{"id":"native-a","name":"lookup","args":{"snake_case":"x"}},"thoughtSignature":"opaque-call-secret"}]);
        let upstream = native(content.clone(), "STOP");
        let out = response(&upstream, &context).unwrap();
        assert!(!out.to_string().contains("opaque-"));
        let records = signature_records(&upstream, &out).unwrap();
        let mut next = body.clone();
        let mut input = list(&out["output"]).to_vec();
        input.push(json!({"type":"function_call_output","call_id":out["output"][1]["call_id"],"output":"{\"result\":\"ok\"}"}));
        next["input"] = json!(input);
        let native_request = request_with_records(&next, &records).unwrap().0;
        assert_eq!(native_request["contents"][0]["parts"], content);
        assert_eq!(
            native_request["contents"][1]["parts"][0]["functionResponse"]["id"],
            "native-a"
        );
        assert_eq!(
            native_request["contents"][1]["parts"][0]["functionResponse"]["response"]["result"],
            "ok"
        );
        assert!(!sanitize(&native_request).to_string().contains("opaque-"));
        assert!(request_with_records(&next, &[]).is_err());
        next["input"][1]["arguments"] = json!("{\"snake_case\":\"changed\"}");
        assert!(request_with_records(&next, &records).is_err());
    }

    #[test]
    fn gemini_signed_turn_replays_across_chat_completions_trimmed_text_and_omitted_metadata() {
        let body = function_body();
        let context = request(&body).unwrap().1;
        let content = json!([
            {"thought":true,"text":"thinking summary\n","thoughtSignature":"opaque-thought-sig"},
            {"text":"我将调用工具查询。\r\n"},
            {"functionCall":{"id":"native-call-1","name":"lookup","args":{"snake_case":"val"}},"thoughtSignature":"opaque-call-sig"}
        ]);
        let upstream = native(content.clone(), "STOP");
        let out = response(&upstream, &context).unwrap();
        let records = signature_records(&upstream, &out).unwrap();
        let call_id = out["output"][2]["call_id"].as_str().unwrap();
        // Simulate VS Code Copilot Chat Completions history: no _xwx_item_id,
        // no reasoning item, and assistant content has .trimEnd() applied.
        let chat_turn = super::super::ingress::chat_input(&json!({
            "model": "gemini-2.5-flash",
            "tools": [{"type":"function","function":{"name":"lookup","parameters":{"type":"object","properties":{"snake_case":{"type":"string"}}}}}],
            "messages": [
                {"role":"user","content":"你好"},
                {"role":"assistant","content":"我将调用工具查询。","tool_calls":[{"id":call_id,"type":"function","function":{"name":"lookup","arguments":"{\"snake_case\":\"val\"}"}}]},
                {"role":"tool","tool_call_id":call_id,"content":"{\"ok\":true}"}
            ]
        }))
        .unwrap();
        let (native_request, _) = request_with_records(&chat_turn, &records).unwrap();
        assert_eq!(native_request["contents"][1]["parts"], content);
        assert_eq!(
            native_request["contents"][2]["parts"][0]["functionResponse"]["id"],
            "native-call-1"
        );
    }

    #[test]
    fn gemini_sanitize_preserves_arbitrary_argument_result_and_schema_keys() {
        let value = json!({"contents":[{"role":"model","parts":[{"functionCall":{"name":"f","args":{"thoughtSignature":"USER ARG","nested":{"thought_signature":9}}},"thoughtSignature":"PRIVATE"}]},{"role":"user","parts":[{"functionResponse":{"name":"f","response":{"thoughtSignature":"USER RESULT"}}}]}],"tools":[{"functionDeclarations":[{"parametersJsonSchema":{"properties":{"thoughtSignature":{"type":"string"}}}}]}]});
        let clean = sanitize(&value);
        assert!(!clean.to_string().contains("PRIVATE"));
        assert_eq!(
            clean["contents"][0]["parts"][0]["functionCall"]["args"],
            value["contents"][0]["parts"][0]["functionCall"]["args"]
        );
        assert_eq!(clean["contents"][1], value["contents"][1]);
        assert_eq!(clean["tools"], value["tools"]);
    }

    #[test]
    fn gemini_stream_keeps_utf8_deltas_distinct_repeated_calls_and_stable_final_ids() {
        let mut stream = Stream::default();
        let a=stream.push(&json!({"responseId":"stream-id","candidates":[{"content":{"parts":[{"text":"你好🌍"}]}}]})).unwrap();
        assert_eq!(a["choices"][0]["delta"]["content"], "你好🌍");
        let b=stream.push(&json!({"responseId":"stream-id","candidates":[{"content":{"parts":[{"functionCall":{"name":"lookup","args":{"snake_case":"a"}},"thoughtSignature":"PRIVATE"},{"functionCall":{"name":"lookup","args":{"snake_case":"a"}}}]}}]})).unwrap();
        let calls = &b["choices"][0]["delta"]["tool_calls"];
        assert_ne!(calls[0]["id"], calls[1]["id"]);
        assert!(!b.to_string().contains("PRIVATE"));
        stream.push(&json!({"responseId":"stream-id","candidates":[{"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":3,"thoughtsTokenCount":2,"totalTokenCount":15}})).unwrap();
        let final_value = stream.finish().unwrap();
        let chat = normalized(&final_value, "").unwrap();
        assert_eq!(
            chat["choices"][0]["message"]["tool_calls"][0]["id"],
            calls[0]["id"]
        );
        assert_eq!(
            chat["choices"][0]["message"]["tool_calls"][1]["id"],
            calls[1]["id"]
        );
        assert_eq!(chat["usage"]["completion_tokens"], 5);
        assert_eq!(chat["usage"]["total_tokens"], 15);
        assert!(stream
            .push(&json!({"candidates":[{"content":{"parts":[{"text":"late"}]}}]}))
            .is_err());
    }

    #[test]
    fn gemini_terminal_errors_truncation_and_vendor_metadata_are_fail_closed() {
        for reason in [
            "SAFETY",
            "RECITATION",
            "MALFORMED_FUNCTION_CALL",
            "UNEXPECTED_TOOL_CALL",
            "OTHER",
        ] {
            assert!(validate(&native(json!([{"text":"partial"}]), reason)).is_err());
        }
        let mut partial = Stream::default();
        partial
            .push(&json!({"candidates":[{"content":{"parts":[{"text":"not terminal"}]}}]}))
            .unwrap();
        assert!(partial.finish().is_err());
        let context = request(&base()).unwrap().1;
        assert_eq!(
            response(&native(json!([{"text":"partial"}]), "MAX_TOKENS"), &context).unwrap()
                ["status"],
            "incomplete"
        );
        assert!(validate(&native(
            json!([{"functionCall":{"name":"f","args":{}}}]),
            "MAX_TOKENS"
        ))
        .is_err());
        assert!(validate(&native(json!([{"functionCall":{"id":"same","name":"f","args":{}}},{"functionCall":{"id":"same","name":"f","args":{}}}]),"STOP")).is_err());
        let mut forged = native(json!([{"text":"x"}]), "STOP");
        forged["_xwxCallIds"] = json!(["forged"]);
        assert!(validate(&forged).is_err());
        assert!(!Stream::default()
            .push(&json!({"error":{"message":"PRIVATE ERROR"}}))
            .unwrap_err()
            .contains("PRIVATE ERROR"));
    }

    #[test]
    fn gemini_first_late_optional_response_id_does_not_change_call_identity() {
        let mut stream = Stream::default();
        let delta=stream.push(&json!({"candidates":[{"content":{"parts":[{"functionCall":{"name":"lookup","args":{}}}]}}]})).unwrap();
        let id = delta["choices"][0]["delta"]["tool_calls"][0]["id"].clone();
        stream
            .push(&json!({"responseId":"first-native-id","candidates":[{"finishReason":"STOP"}]}))
            .unwrap();
        assert_eq!(
            normalized(&stream.finish().unwrap(), "").unwrap()["choices"][0]["message"]
                ["tool_calls"][0]["id"],
            id
        );
        assert!(stream
            .push(
                &json!({"responseId":"different-native-id","usageMetadata":{"totalTokenCount":1}})
            )
            .is_err());
    }

    #[test]
    fn gemini_unsupported_request_semantics_and_orphan_results_are_not_dropped() {
        for item in [
            json!({"type":"function_call_output","call_id":"missing","output":"x"}),
            json!({"role":"user","content":[{"type":"input_file","file_id":"not-local"}]}),
            json!({"role":"user","content":[{"type":"input_image","image_url":"https://example.invalid/image.png"}]}),
        ] {
            let mut body = base();
            body["input"] = json!([item]);
            assert!(request(&body).is_err());
        }
        let mut body = base();
        body["previous_response_id"] = json!("not-expanded");
        assert!(request(&body).is_err());
        let mut body = base();
        body["tools"] = json!([{"type":"web_search"}]);
        assert!(request(&body).is_err());
        for (model, effort) in [
            ("unknown", "medium"),
            ("gemini-2.5-pro", "none"),
            ("gemini-3-pro-preview", "medium"),
            ("gemini-3.1-pro", "xhigh"),
        ] {
            let mut body = base();
            body["model"] = json!(model);
            body["reasoning"]["effort"] = json!(effort);
            assert!(request(&body).is_err());
        }
    }

    #[test]
    fn gemini_effort_advertised_levels_round_trip_to_valid_native_controls() {
        for model in [
            "gemini-2.5-pro",
            "gemini-2.5-flash",
            "gemini-2.5-flash-lite",
            "gemini-3-pro-preview",
            "gemini-3.1-pro-preview",
            "gemini-3-flash-preview",
            "gemini-3.1-flash-lite",
            "gemini-3.5-flash-lite",
            "gemini-3.6-flash",
            "gemini-3.8-flash",
            "gemini-4-argon",
        ] {
            let levels = thinking_levels(model);
            assert!(!levels.is_empty());
            assert!(levels.contains(&default_thinking_level(model).unwrap()));
            for effort in levels {
                let mut body = base();
                body["model"] = json!(model);
                body["reasoning"] = json!({"effort":effort,"summary":"none"});
                let (wire, _) = request(&body).unwrap();
                let expected = if model.starts_with("gemini-2.5-") {
                    json!({"thinkingBudget":match *effort {"none"=>0,"minimal"|"low"=>1024,"medium"=>8192,"high"=>24576,_=>unreachable!()}})
                } else {
                    json!({"thinkingLevel":effort.to_ascii_uppercase()})
                };
                assert_eq!(
                    wire["generationConfig"]["thinkingConfig"], expected,
                    "{model}/{effort}"
                );
                assert!(wire["generationConfig"]["thinkingConfig"]
                    .get("includeThoughts")
                    .is_none());
            }
            for effort in [
                "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
            ] {
                assert_eq!(
                    thinking(model, effort).is_ok(),
                    levels.contains(&effort),
                    "{model}/{effort}"
                );
            }
        }
        assert!(thinking_levels("gemini-unknown").is_empty());
        assert_eq!(default_thinking_level("gemini-unknown"), None);
    }
    #[test]
    fn gemini_thinking_mapping_does_not_expand_to_image_or_unknown_variants() {
        for model in [
            "gemini-2.5-flash-image",
            "gemini-2.5-pro-unknown",
            "gemini-3.1-flash-lite-image-preview",
            "gemini-3-flash-image",
            "gemini-3.1-pro-new-variant",
        ] {
            for effort in ["minimal", "medium", "high", "none"] {
                assert!(thinking(model, effort).is_err(), "{model}/{effort}");
            }
        }
        assert_eq!(
            thinking("models/gemini-2.5-flash", "medium").unwrap(),
            json!({"thinkingBudget":8192})
        );
        assert_eq!(
            thinking("gemini-2.5-flash-lite", "none").unwrap(),
            json!({"thinkingBudget":0})
        );
        assert_eq!(
            thinking("gemini-3.1-pro-preview", "medium").unwrap(),
            json!({"thinkingLevel":"MEDIUM"})
        );
        assert!(thinking("gemini-3-pro-preview", "medium").is_err());
    }

    #[test]
    fn gemini_tool_results_stay_a_separate_group_from_following_user_text() {
        let mut body = function_body();
        body["input"] = json!([
            {"role":"user","content":"hi"},
            {"type":"function_call","call_id":"a","name":"lookup","arguments":"{\"snake_case\":\"a\"}"},
            {"type":"function_call","call_id":"b","name":"lookup","arguments":"{\"snake_case\":\"b\"}"},
            {"type":"function_call_output","call_id":"a","output":"ok"},
            {"type":"function_call_output","call_id":"b","output":"{\"snake_case\":1}"},
            {"role":"user","content":"next"}
        ]);
        let out = request(&body).unwrap().0;
        let contents = list(&out["contents"]);
        assert_eq!(contents.len(), 4);
        assert_eq!(list(&contents[2]["parts"]).len(), 2);
        assert!(list(&contents[2]["parts"])
            .iter()
            .all(|part| part.get("functionResponse").is_some() && part.get("text").is_none()));
        assert_eq!(
            contents[2]["parts"][0]["functionResponse"]["response"]["output"],
            "ok"
        );
        assert_eq!(
            contents[2]["parts"][1]["functionResponse"]["response"]["snake_case"],
            1
        );
        assert_eq!(contents[3]["parts"], json!([{"text":"next"}]));
        body["input"][3]["output"] = json!([
            {"type":"input_text","text":"screenshot"},
            {"type":"input_image","image_url":"data:image/png;base64,aGVsbG8="}
        ]);
        let out = request(&body).unwrap().0;
        let contents = list(&out["contents"]);
        assert_eq!(contents.len(), 4);
        assert_eq!(list(&contents[2]["parts"]).len(), 2);
        assert_eq!(
            contents[2]["parts"][0]["functionResponse"]["response"]["output"],
            "screenshot"
        );
        assert_eq!(contents[3]["role"], "user");
        assert_eq!(
            contents[3]["parts"],
            json!([{"text":"Image output of tool call a:"},{"inlineData":{"mimeType":"image/png","data":"aGVsbG8="}},{"text":"next"}])
        );
        body["input"].as_array_mut().unwrap().pop();
        let out = request(&body).unwrap().0;
        assert_eq!(list(&out["contents"]).len(), 4);
        assert!(out["contents"][3]["parts"][1]["inlineData"].is_object());
    }

    #[test]
    fn gemini_sparse_usage_keeps_known_fields_without_summing_or_hiding_bad_values() {
        let mut stream = Stream::default();
        stream
            .push(&json!({"usageMetadata":{"promptTokenCount":10}}))
            .unwrap();
        let final_chunk = json!({"candidates":[{"content":{"parts":[{"text":"ok"}]},"finishReason":"STOP"}],"usageMetadata":{"candidatesTokenCount":3,"totalTokenCount":13}});
        stream.push(&final_chunk).unwrap();
        stream
            .push(&json!({"usageMetadata":{"candidatesTokenCount":3,"totalTokenCount":13}}))
            .unwrap();
        let final_value = stream.finish().unwrap();
        assert_eq!(
            final_value["usageMetadata"],
            json!({"promptTokenCount":10,"candidatesTokenCount":3,"totalTokenCount":13})
        );
        assert!(final_value["usageMetadata"]
            .get("thoughtsTokenCount")
            .is_none());
        assert!(final_value["usageMetadata"]
            .get("cachedContentTokenCount")
            .is_none());
        let usage = normalized(&final_value, "").unwrap()["usage"].clone();
        assert_eq!(usage["prompt_tokens"], 10);
        assert_eq!(usage["completion_tokens"], 3);
        assert_eq!(usage["total_tokens"], 13);
        for bad in [Value::Null, json!(-1), json!("invalid")] {
            let mut stream = Stream::default();
            stream
                .push(&json!({"usageMetadata":{"promptTokenCount":10}}))
                .unwrap();
            assert!(stream
                .push(&json!({"usageMetadata":{"promptTokenCount":bad}}))
                .is_err());
            assert!(stream.finish().is_err());
        }
        let mut overflow = Stream::default();
        assert!(overflow
            .push(&json!({"usageMetadata":{"candidatesTokenCount":u64::MAX}}))
            .is_err());
        assert!(overflow.finish().is_err());
    }

    #[test]
    fn gemini_client_usage_reuses_trace_accounting_and_retains_unknowns() {
        let context = request(&base()).unwrap().1;
        let mut upstream = native(json!([{"text":"ok"}]), "STOP");
        upstream["usageMetadata"] = json!({"promptTokenCount":10,"toolUsePromptTokenCount":2,"candidatesTokenCount":3,"thoughtsTokenCount":1,"totalTokenCount":16,"cachedContentTokenCount":4});
        let out = response(&upstream, &context).unwrap();
        assert_eq!(out["usage"]["input_tokens"], 12);
        assert_eq!(out["usage"]["output_tokens"], 4);
        assert_eq!(out["usage"]["total_tokens"], 16);
        assert_eq!(out["usage"]["output_tokens_details"]["reasoning_tokens"], 1);
        assert_eq!(out["usage"]["input_tokens_details"]["cached_tokens"], 4);
        let incomplete = chat_usage(&json!({"promptTokenCount":10}));
        assert!(incomplete.get("prompt_tokens").is_none());
        assert!(incomplete.get("completion_tokens").is_none());
        assert!(incomplete.get("total_tokens").is_none());
        let invalid = chat_usage(
            &json!({"promptTokenCount":10,"toolUsePromptTokenCount":"bad","candidatesTokenCount":3,"thoughtsTokenCount":1}),
        );
        assert!(invalid.get("prompt_tokens").is_none());
        let mut stream = Stream::default();
        stream
            .push(&json!({"usageMetadata":{"promptTokenCount":10,"toolUsePromptTokenCount":2}}))
            .unwrap();
        assert!(stream
            .push(&json!({"usageMetadata":{"toolUsePromptTokenCount":null}}))
            .is_err());
        assert!(stream.finish().is_err());
    }

    #[test]
    fn gemini_accepts_consumed_client_metadata_without_forwarding_it() {
        let mut body = base();
        body["client_metadata"] =
            json!({"thread_id":"synthetic-thread","session_id":"synthetic-session"});
        let out = request(&body).unwrap().0;
        assert!(out.get("client_metadata").is_none());
        assert!(!out.to_string().contains("synthetic-thread"));
        body["client_metadata"] = Value::Null;
        assert!(request(&body).is_ok());
        for value in [json!("invalid"), json!(42), json!([])] {
            body["client_metadata"] = value;
            assert!(request(&body).is_err());
        }
        body.as_object_mut().unwrap().remove("client_metadata");
        body["unknown_semantic_option"] = json!({"enabled":true});
        assert!(request(&body).is_err());
    }
}
