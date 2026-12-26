//! Kiro runtime protocol adapter (CreateResponse SSE & AWS EventStream binary framing),
//! adapted from magpie-community's MIT Kiro provider.
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

pub(super) const FEATURE_SALT: &str = "kiro-feature-config-key-salt-3e9b1d7a";
pub(super) const IDE_VERSION: &str = "1.4.121";
pub(super) const IDE_KAS: &str = "0.66.89";
pub(super) const IDE_NODE: &str = "24.22.1";
pub(super) const TRIES: usize = 3;
const PROCEED: &str = "Please proceed with the task.";
const NO_RESULT: &str = "Tool use was interrupted and did not produce a result.";
const SYSTEM_ACK: &str = "I will follow these instructions.";
const UNDERSTOOD: &str = "Understood.";
const RESULT_LIMIT: usize = 250_000;
const MAX_EVENT_FRAME: usize = 16 * 1024 * 1024;
const MAX_SSE_LINE: usize = 4 * 1024 * 1024;
const USER_RATE: &str = "USER_REQUEST_RATE_EXCEEDED";
const USER_RATE_WAIT_MS: u64 = 30_000;

#[derive(Clone)]
pub(super) struct KiroWire {
    pub url: String,
    pub base: String,
    pub transport: &'static str,
    pub request: Value,
}

#[derive(Clone, Debug)]
pub(super) struct NativeReasoning {
    pub path: String,
    pub levels: Vec<String>,
    pub adaptive: bool,
}

pub(super) fn uuid() -> Result<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(err)?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let s = hex(&b);
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &s[..8],
        &s[8..12],
        &s[12..16],
        &s[16..20],
        &s[20..]
    ))
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn sha256_hex(input: &[u8]) -> String {
    hex(&Sha256::digest(input))
}

pub(super) fn feature_key(name: &str) -> String {
    sha256_hex(format!("{FEATURE_SALT}{name}").as_bytes())
}

pub(super) fn machine_id(seed: &str) -> String {
    sha256_hex(format!("xwxdeck:{seed}").as_bytes())
}

pub(super) fn ide_app_ua(machine: &str) -> String {
    format!("KiroIDE-{IDE_VERSION}-{machine}-KAS/{IDE_KAS} acp-client/kiro-ide")
}

pub(super) fn ide_sdk_ua(machine: &str) -> String {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let app = ide_app_ua(machine);
    format!(
        "aws-sdk-js/1.0.0 ua/2.1 os/{os}#{arch} lang/js md/nodejs#{IDE_NODE} api/kiroruntime#1.0.0 m/N {app}"
    )
}

pub(super) fn native_of(schema: &Value) -> Option<NativeReasoning> {
    let props = schema.get("properties")?.as_object()?;
    let adaptive = props
        .get("thinking")
        .and_then(|v| v["properties"]["type"]["enum"].as_array())
        .is_some_and(|arr| arr.iter().any(|v| v == "adaptive"));
    for path in ["output_config", "reasoning"] {
        let Some(levels) = props
            .get(path)
            .and_then(|v| v["properties"]["effort"]["enum"].as_array())
        else {
            continue;
        };
        let list: Vec<String> = levels
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        if !list.is_empty() && (adaptive || path == "reasoning") {
            return Some(NativeReasoning {
                path: path.to_string(),
                levels: list,
                adaptive,
            });
        }
    }
    None
}

fn thinks_model(model: &str) -> bool {
    let lower = model.to_ascii_lowercase();
    lower.contains("claude") || lower == "auto"
}

pub(super) fn thinking_budget(req: &Value, model: &str) -> u64 {
    let effort = req["output_config"]["effort"].as_str().unwrap_or("");
    let on = matches!(
        req["thinking"]["type"].as_str(),
        Some("enabled" | "adaptive")
    );
    if !on || !thinks_model(model) {
        return 0;
    }
    match effort {
        "low" => return 10_000,
        "high" => return 30_000,
        "xhigh" | "max" => return 50_000,
        _ => {}
    }
    if effort.is_empty() {
        if let Some(budget) = req["thinking"]["budget_tokens"].as_u64() {
            if budget > 0 {
                return budget;
            }
        }
    }
    20_000
}

fn native_fields(req: &Value, model: &str, native: Option<&NativeReasoning>) -> Option<Value> {
    let n = native?;
    let effort = if !n.adaptive && req["thinking"]["type"] == "disabled" {
        "none"
    } else {
        req["output_config"]["effort"].as_str()?
    };
    if !n.levels.iter().any(|l| l == effort) {
        return None;
    }
    if n.adaptive && thinking_budget(req, model) == 0 {
        return None;
    }
    let mut map = serde_json::Map::new();
    if n.adaptive {
        map.insert("thinking".into(), json!({"type": "adaptive"}));
    }
    map.insert(n.path.clone(), json!({"effort": effort}));
    Some(Value::Object(map))
}

fn valid_tool_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

pub(super) fn tool_id(id: &str) -> String {
    if valid_tool_id(id) {
        return id.to_string();
    }
    let encoded = URL_SAFE_NO_PAD.encode(Sha256::digest(id.as_bytes()));
    format!("t_{}", &encoded[..encoded.len().min(32)])
}

fn valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub(super) fn tool_name(name: &str) -> String {
    if valid_tool_name(name) {
        return name.to_string();
    }
    let digest = sha256_hex(name.as_bytes());
    let suffix = &digest[..12];
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64 - 1 - suffix.len())
        .collect();
    let prefix = if clean.is_empty() { "tool" } else { &clean };
    format!("{prefix}_{suffix}")
}

pub(super) fn tool_name_map(req: &Value) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut add = |name: &str| {
        if name.is_empty() {
            return;
        }
        let mapped = tool_name(name);
        if mapped != name {
            map.insert(mapped, name.to_string());
        }
    };
    for t in req["tools"].as_array().into_iter().flatten() {
        if let Some(name) = t["name"].as_str() {
            add(name);
        }
    }
    for m in req["messages"].as_array().into_iter().flatten() {
        for p in m["content"].as_array().into_iter().flatten() {
            if p["type"] == "tool_use" {
                if let Some(name) = p["name"].as_str() {
                    add(name);
                }
            }
        }
    }
    map
}

fn input_schema(schema: &Value) -> Value {
    let Some(obj) = schema.as_object() else {
        return json!({"type": "object", "properties": {}});
    };
    if obj.is_empty() {
        return json!({"type": "object", "properties": {}});
    }
    match obj.get("type") {
        None => {
            let mut copy = obj.clone();
            copy.insert("type".into(), json!("object"));
            Value::Object(copy)
        }
        Some(Value::Array(arr))
            if arr.iter().any(|v| v == "object")
                && arr.iter().all(|v| v == "object" || v == "null") =>
        {
            let mut copy = obj.clone();
            copy.insert("type".into(), json!("object"));
            Value::Object(copy)
        }
        _ => schema.clone(),
    }
}

pub(super) fn seal_reasoning(value: &Value, scope: &str) -> String {
    let encoded = URL_SAFE_NO_PAD.encode(value.to_string().as_bytes());
    format!("kiro:{scope}:{encoded}")
}

pub(super) fn unseal_reasoning(value: &str, scope: &str) -> Option<Value> {
    if scope.is_empty() {
        return None;
    }
    let prefix = format!("kiro:{scope}:");
    let body = value.strip_prefix(&prefix)?;
    let bytes = URL_SAFE_NO_PAD.decode(body).ok()?;
    let parsed: Value = serde_json::from_slice(&bytes).ok()?;
    let valid_text = parsed["reasoningText"]["text"].is_string()
        && parsed["reasoningText"]["signature"]
            .as_str()
            .is_some_and(|s| !s.is_empty());
    let valid_redacted = parsed["redactedContent"]
        .as_str()
        .is_some_and(|s| !s.is_empty());
    (valid_text || valid_redacted).then_some(parsed)
}

fn text_of(content: &Value) -> String {
    if let Some(s) = content.as_str() {
        return s.to_string();
    }
    let Some(parts) = content.as_array() else {
        return String::new();
    };
    parts
        .iter()
        .filter(|p| p["type"] == "text")
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn join_non_empty(a: &str, b: &str) -> String {
    if !a.is_empty() && !b.is_empty() {
        format!("{a}\n\n{b}")
    } else if !a.is_empty() {
        a.to_string()
    } else {
        b.to_string()
    }
}

fn strip_billing_prefix(s: &str) -> &str {
    if let Some(rest) = s.strip_prefix("x-anthropic-billing-header:") {
        match rest.find('\n') {
            Some(pos) => &rest[pos + 1..],
            None => "",
        }
    } else {
        s
    }
}

fn without_billing_line(system: &Value) -> String {
    if let Some(s) = system.as_str() {
        return strip_billing_prefix(s).to_string();
    }
    let Some(blocks) = system.as_array() else {
        return String::new();
    };
    let mut parts = Vec::new();
    for block in blocks {
        if block["type"] != "text" {
            continue;
        }
        let Some(t) = block["text"].as_str() else {
            continue;
        };
        let stripped = strip_billing_prefix(t);
        if !stripped.is_empty() {
            parts.push(stripped.to_string());
        }
    }
    parts.join("\n\n")
}

fn format_text(req: &Value) -> String {
    let fmt = if req["output_config"]["format"].is_object() {
        &req["output_config"]["format"]
    } else {
        &req["output_format"]
    };
    if fmt["type"] == "json_schema" && fmt["schema"].is_object() {
        return format!(
            "Respond with a single JSON value and nothing else, matching this JSON schema:\n{}.",
            fmt["schema"]
        );
    }
    String::new()
}

fn document_text(part: &Value) -> String {
    let title = part["title"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| format!("{s}\n"))
        .unwrap_or_default();
    match part["source"]["type"].as_str() {
        Some("text") => format!("{title}{}", part["source"]["data"].as_str().unwrap_or("")),
        Some("content") => format!("{title}{}", text_of(&part["source"]["content"])),
        _ => format!(
            "{title}[a {} attachment]",
            part["source"]["media_type"].as_str().unwrap_or("document")
        ),
    }
}

fn image_format(media_type: &str) -> Option<&'static str> {
    let normalized = media_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match normalized.as_str() {
        "image/jpeg" | "image/jpg" => Some("jpeg"),
        "image/png" => Some("png"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

fn extract_image(part: &Value) -> Option<Value> {
    if part["source"]["type"] != "base64" {
        return None;
    }
    let data = part["source"]["data"].as_str()?;
    if data.is_empty() {
        return None;
    }
    let fmt = image_format(part["source"]["media_type"].as_str().unwrap_or(""))?;
    Some(json!({"format": fmt, "source": {"bytes": data}}))
}

fn images_word(n: usize) -> String {
    if n == 1 {
        "an image".into()
    } else {
        format!("{n} images")
    }
}

fn images_attached_note(n: usize) -> String {
    format!(
        "(this tool returned {}, attached to this message)",
        images_word(n)
    )
}

fn images_gone_note(n: usize) -> String {
    format!(
        "(this tool returned {}, no longer attached; call the tool again to see {})",
        images_word(n),
        if n == 1 { "it" } else { "them" }
    )
}

fn has_cache_control(parts: &[Value]) -> bool {
    parts
        .iter()
        .any(|p| p.get("cache_control").is_some_and(|v| !v.is_null()))
}

fn content_parts(msg: &Value) -> Vec<Value> {
    if let Some(s) = msg["content"].as_str() {
        vec![json!({"type": "text", "text": s})]
    } else {
        msg["content"].as_array().cloned().unwrap_or_default()
    }
}

fn context_first(messages: &[Value]) -> Vec<Value> {
    let mut end = messages.len();
    while end > 0 && messages[end - 1]["role"] == "system" {
        end -= 1;
    }
    if end == messages.len() {
        return messages.to_vec();
    }
    let mut start = end;
    while start > 0 && messages[start - 1]["role"] == "user" {
        start -= 1;
    }
    let context = &messages[end..];
    let has_context = context.iter().any(|m| {
        content_parts(m)
            .iter()
            .any(|p| p["type"] != "text" || p["text"].as_str().is_some_and(|s| !s.is_empty()))
    });
    if start == end || !has_context {
        return messages.to_vec();
    }
    let turn = &messages[start..end];
    if turn
        .iter()
        .any(|m| content_parts(m).iter().any(|p| p["type"] == "tool_result"))
    {
        return messages.to_vec();
    }
    if start > 0
        && content_parts(&messages[start - 1]).iter().any(|p| {
            matches!(
                p["type"].as_str(),
                Some("tool_use" | "server_tool_use" | "web_search_tool_result")
            )
        })
    {
        return messages.to_vec();
    }
    let mut out = Vec::with_capacity(messages.len() + 1);
    out.extend_from_slice(&messages[..start]);
    for m in context {
        let mut copy = m.clone();
        copy["role"] = json!("user");
        out.push(copy);
    }
    out.push(json!({"role": "assistant", "content": UNDERSTOOD}));
    out.extend_from_slice(turn);
    out
}

fn conversation_id(session: Option<&str>) -> Result<String> {
    let Some(key) = session.filter(|s| !s.is_empty()) else {
        return uuid();
    };
    let h = sha256_hex(format!("kiro-conversation:{key}").as_bytes());
    let variant = match u8::from_str_radix(&h[16..17], 16).unwrap_or(0) & 3 {
        0 => '8',
        1 => '9',
        2 => 'a',
        _ => 'b',
    };
    Ok(format!(
        "{}-{}-4{}-{variant}{}-{}",
        &h[..8],
        &h[8..12],
        &h[13..16],
        &h[17..20],
        &h[20..32]
    ))
}

struct ToolResultEntry {
    tool_use_id: String,
    status: &'static str,
    text: String,
    raw_text: String,
    image_count: usize,
}

enum Entry {
    User {
        content: String,
        images: Vec<Value>,
        tool_results: Vec<ToolResultEntry>,
        cache_point: bool,
    },
    Assistant {
        content: String,
        tool_uses: Vec<Value>,
        reasoning_content: Option<Value>,
        cache_point: bool,
    },
}

pub(super) fn build_gar_request(
    req: &Value,
    model: &str,
    profile: &str,
    scope: &str,
    native: Option<&NativeReasoning>,
    session: Option<&str>,
) -> Result<Value> {
    let raw_messages = req["messages"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let messages = context_first(raw_messages);
    let mut entries: Vec<Entry> = Vec::new();

    for m in &messages {
        let parts = content_parts(m);
        let marked = has_cache_control(&parts);
        if m["role"] == "assistant" {
            let mut texts: Vec<String> = Vec::new();
            let mut tool_uses: Vec<Value> = Vec::new();
            let mut reasoning: Option<Value> = None;
            for p in &parts {
                match p["type"].as_str() {
                    Some("text") => {
                        if let Some(t) = p["text"].as_str().filter(|s| !s.is_empty()) {
                            texts.push(t.to_string());
                        }
                    }
                    Some("thinking") => {
                        if let Some(sig) = p["signature"].as_str() {
                            if let Some(r) = unseal_reasoning(sig, scope) {
                                reasoning = Some(r);
                            }
                        }
                    }
                    Some("redacted_thinking") => {
                        if let Some(data) = p["data"].as_str() {
                            if let Some(r) = unseal_reasoning(data, scope) {
                                reasoning = Some(r);
                            }
                        }
                    }
                    Some("tool_use") => {
                        let input = if p["input"].is_object() {
                            p["input"].clone()
                        } else {
                            json!({})
                        };
                        tool_uses.push(json!({
                            "name": tool_name(p["name"].as_str().unwrap_or("")),
                            "toolUseId": tool_id(p["id"].as_str().unwrap_or("")),
                            "input": input
                        }));
                    }
                    _ => {}
                }
            }
            let text_joined = texts.join("\n\n");
            if text_joined.is_empty() && tool_uses.is_empty() && reasoning.is_none() {
                continue;
            }
            if let Some(Entry::Assistant {
                content,
                tool_uses: prev_tools,
                reasoning_content,
                cache_point,
            }) = entries.last_mut()
            {
                *content = join_non_empty(content, &text_joined);
                prev_tools.extend(tool_uses);
                if reasoning.is_some() {
                    *reasoning_content = reasoning;
                }
                *cache_point |= marked;
            } else {
                entries.push(Entry::Assistant {
                    content: text_joined,
                    tool_uses,
                    reasoning_content: reasoning,
                    cache_point: marked,
                });
            }
            continue;
        }

        let mut texts: Vec<String> = Vec::new();
        let mut images: Vec<Value> = Vec::new();
        let mut tool_results: Vec<ToolResultEntry> = Vec::new();
        for p in &parts {
            match p["type"].as_str() {
                Some("text") => {
                    if let Some(t) = p["text"].as_str().filter(|s| !s.is_empty()) {
                        texts.push(t.to_string());
                    }
                }
                Some("document") => texts.push(document_text(p)),
                Some("image") => {
                    if let Some(img) = extract_image(p) {
                        images.push(img);
                    }
                }
                Some("tool_result") => {
                    let mut out = text_of(&p["content"]);
                    if out.len() > RESULT_LIMIT {
                        let mut cut = RESULT_LIMIT;
                        while !out.is_char_boundary(cut) {
                            cut -= 1;
                        }
                        out.truncate(cut);
                        out.push_str("\n… (cut)");
                    }
                    let before = images.len();
                    if let Some(arr) = p["content"].as_array() {
                        for item in arr {
                            if item["type"] == "image" {
                                if let Some(img) = extract_image(item) {
                                    images.push(img);
                                }
                            }
                        }
                    }
                    let img_count = images.len() - before;
                    let text = if img_count > 0 {
                        join_non_empty(&out, &images_attached_note(img_count))
                    } else if out.is_empty() {
                        "(no output)".to_string()
                    } else {
                        out.clone()
                    };
                    tool_results.push(ToolResultEntry {
                        tool_use_id: tool_id(p["tool_use_id"].as_str().unwrap_or("")),
                        status: if p["is_error"] == true {
                            "error"
                        } else {
                            "success"
                        },
                        text,
                        raw_text: out,
                        image_count: img_count,
                    });
                }
                _ => {}
            }
        }
        let text_joined = texts.join("\n\n");
        if let Some(Entry::User {
            content,
            images: prev_images,
            tool_results: prev_results,
            cache_point,
        }) = entries.last_mut()
        {
            *content = join_non_empty(content, &text_joined);
            prev_images.extend(images);
            prev_results.extend(tool_results);
            *cache_point |= marked;
        } else {
            entries.push(Entry::User {
                content: text_joined,
                images,
                tool_results,
                cache_point: marked,
            });
        }
    }

    // Conversation must start with a user message with no orphaned tool_results.
    while !entries.is_empty() {
        match &mut entries[0] {
            Entry::User {
                content,
                images,
                tool_results,
                ..
            } => {
                if !tool_results.is_empty() && content.is_empty() && images.is_empty() {
                    entries.remove(0);
                    continue;
                }
                tool_results.clear();
                break;
            }
            Entry::Assistant { .. } => {
                entries.remove(0);
            }
        }
    }

    // Conversation must end with a user message.
    if !matches!(entries.last(), Some(Entry::User { .. })) {
        entries.push(Entry::User {
            content: String::new(),
            images: vec![],
            tool_results: vec![],
            cache_point: false,
        });
    }

    // Pair tool_results strictly against the immediately preceding assistant toolUses.
    for i in 0..entries.len() {
        let prev_calls: Vec<String> = if i > 0 {
            match &entries[i - 1] {
                Entry::Assistant { tool_uses, .. } => tool_uses
                    .iter()
                    .filter_map(|c| c["toolUseId"].as_str().map(str::to_string))
                    .collect(),
                _ => vec![],
            }
        } else {
            vec![]
        };
        if let Entry::User {
            content,
            tool_results,
            ..
        } = &mut entries[i]
        {
            let mut answered = HashSet::new();
            let mut kept = Vec::new();
            for r in std::mem::take(tool_results) {
                if !answered.contains(&r.tool_use_id)
                    && prev_calls.iter().any(|c| c == &r.tool_use_id)
                {
                    answered.insert(r.tool_use_id.clone());
                    kept.push(r);
                }
            }
            for call_id in prev_calls {
                if !answered.contains(&call_id) {
                    answered.insert(call_id.clone());
                    kept.push(ToolResultEntry {
                        tool_use_id: call_id,
                        status: "error",
                        text: NO_RESULT.to_string(),
                        raw_text: NO_RESULT.to_string(),
                        image_count: 0,
                    });
                }
            }
            *tool_results = kept;
            if content.is_empty() && tool_results.is_empty() {
                *content = PROCEED.to_string();
            }
        }
    }

    // Only keep images on the latest user message containing images.
    let latest_image_idx = entries
        .iter()
        .rposition(|e| matches!(e, Entry::User { images, .. } if !images.is_empty()));
    for (idx, entry) in entries.iter_mut().enumerate() {
        if let Entry::User {
            images,
            tool_results,
            ..
        } = entry
        {
            if Some(idx) != latest_image_idx && !images.is_empty() {
                images.clear();
                for r in tool_results.iter_mut() {
                    if r.image_count > 0 {
                        r.text = join_non_empty(&r.raw_text, &images_gone_note(r.image_count));
                    }
                }
            }
        }
    }

    // System instructions + structured output format + non-native thinking prompt tag.
    let mut system = without_billing_line(&req["system"]);
    let fmt = format_text(req);
    if !fmt.is_empty() {
        system = join_non_empty(&system, &fmt);
    }
    let native_req = native_fields(req, model, native);
    let budget = thinking_budget(req, model);
    if budget > 0 && native_req.is_none() {
        let tag = format!(
            "<thinking_mode>enabled</thinking_mode><max_thinking_length>{budget}</max_thinking_length>"
        );
        system = if system.is_empty() {
            tag
        } else {
            format!("{tag}\n{system}")
        };
    }
    if !system.is_empty() {
        let sys_marked = req["system"]
            .as_array()
            .is_some_and(|arr| has_cache_control(arr));
        entries.insert(
            0,
            Entry::Assistant {
                content: SYSTEM_ACK.to_string(),
                tool_uses: vec![],
                reasoning_content: None,
                cache_point: false,
            },
        );
        entries.insert(
            0,
            Entry::User {
                content: system,
                images: vec![],
                tool_results: vec![],
                cache_point: sys_marked,
            },
        );
    }

    // Tool definitions (plus stub specs for historical calls no longer offered).
    let mut tools: Vec<Value> = Vec::new();
    let mut offered: HashSet<String> = HashSet::new();
    for t in req["tools"].as_array().into_iter().flatten() {
        let Some(name_raw) = t["name"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let is_server_tool = t["type"]
            .as_str()
            .is_some_and(|ty| ty != "custom" && t.get("input_schema").is_none());
        if is_server_tool {
            continue;
        }
        let name = tool_name(name_raw);
        offered.insert(name.clone());
        let desc = t["description"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(name_raw);
        tools.push(json!({
            "toolSpecification": {
                "name": name,
                "description": desc,
                "inputSchema": { "json": input_schema(&t["input_schema"]) }
            }
        }));
        if t.get("cache_control").is_some_and(|v| !v.is_null()) {
            tools.push(json!({"cachePoint": {"type": "default"}}));
        }
    }
    for e in &entries {
        if let Entry::Assistant { tool_uses, .. } = e {
            for call in tool_uses {
                if let Some(name) = call["name"].as_str() {
                    if offered.insert(name.to_string()) {
                        tools.push(json!({
                            "toolSpecification": {
                                "name": name,
                                "description": "Tool",
                                "inputSchema": { "json": { "type": "object", "properties": {} } }
                            }
                        }));
                    }
                }
            }
        }
    }

    // Keep at most 4 cachePoints total (preferring the last ones).
    let mut cache_slots: Vec<(bool, usize)> = Vec::new();
    for (idx, t) in tools.iter().enumerate() {
        if t.get("cachePoint").is_some() {
            cache_slots.push((true, idx));
        }
    }
    for (idx, e) in entries.iter().enumerate() {
        let cp = match e {
            Entry::User { cache_point, .. } | Entry::Assistant { cache_point, .. } => *cache_point,
        };
        if cp {
            cache_slots.push((false, idx));
        }
    }
    if cache_slots.len() > 4 {
        let drop_count = cache_slots.len() - 4;
        let mut drop_tool_indices = HashSet::new();
        for &(is_tool, idx) in &cache_slots[..drop_count] {
            if is_tool {
                drop_tool_indices.insert(idx);
            } else {
                match &mut entries[idx] {
                    Entry::User { cache_point, .. } | Entry::Assistant { cache_point, .. } => {
                        *cache_point = false;
                    }
                }
            }
        }
        if !drop_tool_indices.is_empty() {
            let mut idx = 0usize;
            tools.retain(|_| {
                let keep = !drop_tool_indices.contains(&idx);
                idx += 1;
                keep
            });
        }
    }

    // Serialize entries into Kiro's conversationState.
    let mut json_entries: Vec<Value> = Vec::with_capacity(entries.len());
    let last_idx = entries.len() - 1;
    for (idx, e) in entries.into_iter().enumerate() {
        match e {
            Entry::User {
                content,
                images,
                tool_results,
                cache_point,
            } => {
                let mut u = json!({
                    "content": content,
                    "modelId": model,
                    "origin": "AI_EDITOR"
                });
                if !images.is_empty() {
                    u["images"] = json!(images);
                }
                let mut ctx = serde_json::Map::new();
                if !tool_results.is_empty() {
                    let tr: Vec<Value> = tool_results
                        .into_iter()
                        .map(|r| {
                            json!({
                                "toolUseId": r.tool_use_id,
                                "status": r.status,
                                "content": [{ "text": r.text }]
                            })
                        })
                        .collect();
                    ctx.insert("toolResults".into(), Value::Array(tr));
                }
                if idx == last_idx && !tools.is_empty() {
                    ctx.insert("tools".into(), Value::Array(tools.clone()));
                }
                if !ctx.is_empty() {
                    u["userInputMessageContext"] = Value::Object(ctx);
                }
                if cache_point {
                    u["cachePoint"] = json!({"type": "default"});
                }
                json_entries.push(json!({"userInputMessage": u}));
            }
            Entry::Assistant {
                content,
                tool_uses,
                reasoning_content,
                cache_point,
            } => {
                let mut a = json!({"content": content});
                if !tool_uses.is_empty() {
                    a["toolUses"] = json!(tool_uses);
                }
                if let Some(r) = reasoning_content {
                    a["reasoningContent"] = r;
                }
                if cache_point {
                    a["cachePoint"] = json!({"type": "default"});
                }
                json_entries.push(json!({"assistantResponseMessage": a}));
            }
        }
    }

    let current = json_entries.pop().unwrap();
    let mut state = json!({
        "chatTriggerType": "MANUAL",
        "agentTaskType": "vibe",
        "conversationId": conversation_id(session)?,
        "currentMessage": current
    });
    if !json_entries.is_empty() {
        state["history"] = Value::Array(json_entries);
    }
    let mut out = json!({"conversationState": state});
    if !profile.is_empty() {
        out["profileArn"] = json!(profile);
    }
    if let Some(fields) = native_req {
        out["additionalModelRequestFields"] = fields;
    }
    Ok(out)
}

fn inline_instructions(mut entries: Vec<Value>) -> Vec<Value> {
    if entries.len() < 3 {
        return entries;
    }
    let is_sys_pair = entries[0]["userInputMessage"].is_object()
        && entries[1]["assistantResponseMessage"]["content"] == SYSTEM_ACK
        && entries[1]["assistantResponseMessage"]
            .get("toolUses")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
        && entries[1]["assistantResponseMessage"]
            .get("reasoningContent")
            .is_none()
        && entries[2]["userInputMessage"].is_object();
    if !is_sys_pair {
        return entries;
    }
    let head = entries[0]["userInputMessage"]["content"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let mut next_u = entries[2]["userInputMessage"].clone();
    let next_text = next_u["content"].as_str().unwrap_or("");
    next_u["content"] = json!(format!("{head}\n\n{next_text}"));
    let mut out = Vec::with_capacity(entries.len() - 2);
    out.push(json!({"userInputMessage": next_u}));
    out.extend(entries.drain(3..));
    out
}

fn responses_input_items(entry: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(u) = entry.get("userInputMessage") {
        for r in u["userInputMessageContext"]["toolResults"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let output = r["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            out.push(json!({
                "type": "function_call_output",
                "call_id": r["toolUseId"],
                "output": output
            }));
        }
        let images: Vec<Value> = u["images"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|i| {
                let bytes = i["source"]["bytes"].as_str()?;
                let fmt = i["format"].as_str().unwrap_or("png").to_ascii_lowercase();
                Some(json!({
                    "type": "input_image",
                    "image_url": format!("data:image/{fmt};base64,{bytes}")
                }))
            })
            .collect();
        let text = u["content"].as_str().unwrap_or("");
        if !images.is_empty() {
            let mut parts = Vec::new();
            if !text.is_empty() {
                parts.push(json!({"type": "input_text", "text": text}));
            }
            parts.extend(images);
            out.push(json!({"role": "user", "content": parts}));
        } else if !text.is_empty() {
            out.push(json!({"role": "user", "content": text}));
        }
    }
    if let Some(a) = entry.get("assistantResponseMessage") {
        if let Some(r) = a.get("reasoningContent").filter(|v| !v.is_null()) {
            out.push(json!({
                "type": "reasoning",
                "encrypted_content": r.to_string()
            }));
        }
        if let Some(text) = a["content"].as_str().filter(|s| !s.is_empty()) {
            out.push(json!({"role": "assistant", "content": text}));
        }
        for c in a["toolUses"].as_array().into_iter().flatten() {
            let arguments = match c.get("input") {
                Some(Value::String(s)) => s.clone(),
                Some(v) => v.to_string(),
                None => "{}".into(),
            };
            out.push(json!({
                "type": "function_call",
                "call_id": c["toolUseId"],
                "name": c["name"],
                "arguments": arguments
            }));
        }
    }
    out
}

pub(super) fn build_responses_request(gar: &Value) -> Value {
    let state = &gar["conversationState"];
    let current = &state["currentMessage"]["userInputMessage"];
    let mut entries = state["history"].as_array().cloned().unwrap_or_default();
    entries.push(state["currentMessage"].clone());
    let entries = inline_instructions(entries);
    let mut input = Vec::new();
    for e in &entries {
        input.extend(responses_input_items(e));
    }
    let mut tools = Vec::new();
    for t in current["userInputMessageContext"]["tools"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if let Some(spec) = t.get("toolSpecification") {
            if let Some(name) = spec["name"].as_str().filter(|s| !s.is_empty()) {
                tools.push(json!({
                    "type": "function",
                    "name": name,
                    "description": spec["description"],
                    "parameters": spec["inputSchema"]["json"]
                }));
            }
        }
    }
    let mut metadata = json!({"kiro:agent_mode": "vibe"});
    if let Some(cid) = state.get("conversationId").filter(|v| !v.is_null()) {
        metadata["kiro:conversation_id"] = cid.clone();
    }
    let mut out = json!({
        "model": current["modelId"],
        "input": input,
        "stream": true,
        "origin": current["origin"].as_str().unwrap_or("AI_EDITOR"),
        "metadata": metadata
    });
    if !tools.is_empty() {
        out["tools"] = Value::Array(tools);
    }
    if let Some(profile) = gar.get("profileArn").filter(|v| !v.is_null()) {
        out["profileArn"] = profile.clone();
    }
    if let Some(f) = gar
        .get("additionalModelRequestFields")
        .and_then(Value::as_object)
    {
        let ty = f
            .get("thinking")
            .and_then(|v| v["type"].as_str())
            .filter(|s| !s.is_empty());
        let effort = f
            .get("output_config")
            .and_then(|v| v["effort"].as_str())
            .or_else(|| f.get("reasoning").and_then(|v| v["effort"].as_str()))
            .filter(|s| !s.is_empty());
        let summary = f
            .get("thinking")
            .and_then(|v| v["display"].as_str())
            .filter(|s| !s.is_empty());
        if ty.is_some() || effort.is_some() || summary.is_some() {
            let mut r = serde_json::Map::new();
            if let Some(v) = ty {
                r.insert("type".into(), json!(v));
            }
            if let Some(v) = effort {
                r.insert("effort".into(), json!(v));
            }
            if let Some(v) = summary {
                r.insert("summary".into(), json!(v));
            }
            out["reasoning"] = Value::Object(r);
        }
    }
    out
}

// ---- Error normalization & retry helpers ---------------------------------------

fn cr_reason(status: u16, code: Option<&str>) -> Option<String> {
    if status == 413 {
        return Some("CONTENT_LENGTH_EXCEEDED".into());
    }
    let code = code.filter(|s| !s.is_empty())?;
    let mapped = match code {
        "context_length_exceeded" => "CONTENT_LENGTH_EXCEEDS_THRESHOLD",
        "model_not_found" => "INVALID_MODEL_ID",
        "invalid_function_parameters" => "TOOL_SCHEMA_INVALID",
        "invalid_json" => "REQUEST_BODY_INVALID_JSON",
        "kiro:model_requires_user_opt_in" => "MODEL_REQUIRES_USER_OPT_IN",
        "server_is_overloaded" => "MODEL_TEMPORARILY_UNAVAILABLE",
        "rate_limit_exceeded" => USER_RATE,
        _ => {
            if let Some(rest) = code.strip_prefix("kiro:") {
                return Some(rest.to_ascii_uppercase());
            }
            code
        }
    };
    Some(mapped.into())
}

pub(super) fn normalize_cr_error(status: u16, body: &str) -> String {
    let parsed = serde_json::from_str::<Value>(body).unwrap_or(Value::Null);
    let err_obj = parsed.get("error").filter(|v| v.is_object());
    let message = err_obj
        .and_then(|e| e["message"].as_str())
        .or_else(|| parsed["message"].as_str())
        .or_else(|| parsed["Message"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| {
            let trimmed = body.trim();
            if trimmed.is_empty() {
                format!("CreateResponse HTTP {status}")
            } else {
                trimmed.to_string()
            }
        });
    let reason = cr_reason(
        status,
        err_obj
            .and_then(|e| e["code"].as_str())
            .or_else(|| parsed["reason"].as_str()),
    );
    let mut out = json!({"message": message});
    if let Some(r) = reason {
        out["reason"] = json!(r);
    }
    if let Some(ms) = parsed["retryAfterMilliseconds"].as_u64() {
        out["retryAfterMilliseconds"] = json!(ms);
    }
    out.to_string()
}

pub(super) fn is_used_up(text: &str) -> bool {
    text.contains("MONTHLY_REQUEST_COUNT") || text.contains("USAGE_LIMIT")
}

pub(super) fn is_too_long(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    text.contains("CONTENT_LENGTH_EXCEEDS_THRESHOLD")
        || text.contains("CONTENT_LENGTH_EXCEEDED")
        || text.contains("MODEL_CONTEXT_WINDOW_EXCEEDED")
        || lower.contains("input is too long")
}

pub(super) fn is_throttle(text: &str) -> bool {
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        if let Some(reason) = v["reason"].as_str() {
            return matches!(
                reason,
                "USER_REQUEST_RATE_EXCEEDED"
                    | "CREDIT_CONSUMPTION_RATE_EXCEEDED"
                    | "SERVICE_REQUEST_RATE_EXCEEDED"
            );
        }
    }
    let lower = text.to_ascii_lowercase();
    !is_used_up(text)
        && !text.contains("INSUFFICIENT_MODEL_CAPACITY")
        && (lower.contains("too many requests") || lower.contains("throttl"))
}

pub(super) fn retry_after_ms(headers: &reqwest::header::HeaderMap, body: &str) -> Option<u64> {
    let parse_ms = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&n| n > 0)
    };
    parse_ms("x-amzn-kiro-ratelimit-retry-after")
        .or_else(|| parse_ms("x-amz-retry-after"))
        .or_else(|| {
            serde_json::from_str::<Value>(body)
                .ok()
                .and_then(|v| v["retryAfterMilliseconds"].as_u64())
                .filter(|&n| n > 0)
        })
        .or_else(|| {
            headers
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok())
                .filter(|&s| s > 0)
                .map(|s| s * 1000)
        })
}

pub(super) fn map_error(status: u16, body: &str) -> (u16, String, Option<u64>) {
    let mut msg = body.trim().to_string();
    if let Ok(e) = serde_json::from_str::<Value>(body) {
        if let Some(m) = e["message"].as_str().filter(|s| !s.is_empty()) {
            msg = match e["reason"].as_str().filter(|s| !s.is_empty()) {
                Some(r) => format!("{m} ({r})"),
                None => m.to_string(),
            };
        }
    }
    if msg.is_empty() {
        msg = format!("Kiro HTTP {status}");
    }
    if is_too_long(&msg) {
        return (
            400,
            format!("input is too long for the model's context: {msg}"),
            None,
        );
    }
    if msg.contains("INSUFFICIENT_MODEL_CAPACITY") {
        return (503, msg, None);
    }
    if is_used_up(&msg) {
        return (429, format!("usage limit reached: {msg}"), None);
    }
    if msg.contains(USER_RATE) {
        return (429, format!("rate limited: {msg}"), Some(USER_RATE_WAIT_MS));
    }
    (status, msg, None)
}

pub(super) fn error_response(
    status: u16,
    message: &str,
    retry_ms: Option<u64>,
) -> Result<reqwest::Response> {
    let kind = match status {
        400 => "invalid_request_error",
        401 => "authentication_error",
        402 => "billing_error",
        403 => "permission_error",
        404 => "not_found_error",
        413 => "request_too_large",
        429 => "rate_limit_error",
        503 | 529 => "overloaded_error",
        _ => "api_error",
    };
    let mut builder = axum::http::Response::builder()
        .status(status)
        .header("content-type", "application/json");
    if let Some(ms) = retry_ms.filter(|&m| m > 0) {
        builder = builder.header("retry-after", ms.div_ceil(1000).to_string());
    }
    let body = json!({"type": "error", "error": {"type": kind, "message": message}}).to_string();
    Ok(reqwest::Response::from(builder.body(body).map_err(err)?))
}

// ---- AWS EventStream binary framing (CRC32 + headers + payload) ----------------

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

#[derive(Debug)]
struct EventFrame {
    headers: HashMap<String, String>,
    payload: Vec<u8>,
}

struct EventStreamDecoder {
    buf: Vec<u8>,
}

impl EventStreamDecoder {
    fn new() -> Self {
        Self { buf: Vec::new() }
    }

    fn push(&mut self, chunk: &[u8]) -> Result<Vec<EventFrame>> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        while self.buf.len() >= 12 {
            let total = u32::from_be_bytes(self.buf[0..4].try_into().unwrap()) as usize;
            let hlen = u32::from_be_bytes(self.buf[4..8].try_into().unwrap()) as usize;
            let prelude_crc = u32::from_be_bytes(self.buf[8..12].try_into().unwrap());
            if !(16..=MAX_EVENT_FRAME).contains(&total) || hlen > total - 16 {
                return Err("Kiro 事件流帧长度无效".into());
            }
            if crc32(&self.buf[0..8]) != prelude_crc {
                return Err("Kiro 事件流帧头校验失败".into());
            }
            if self.buf.len() < total {
                break;
            }
            let frame_bytes: Vec<u8> = self.buf.drain(..total).collect();
            let msg_crc = u32::from_be_bytes(frame_bytes[total - 4..total].try_into().unwrap());
            if crc32(&frame_bytes[..total - 4]) != msg_crc {
                return Err("Kiro 事件流消息校验失败".into());
            }
            let headers = parse_event_headers(&frame_bytes[12..12 + hlen]);
            let payload = frame_bytes[12 + hlen..total - 4].to_vec();
            out.push(EventFrame { headers, payload });
        }
        Ok(out)
    }

    fn finish(&self) -> Result<()> {
        if !self.buf.is_empty() {
            return Err("Kiro 事件流意外截断".into());
        }
        Ok(())
    }
}

fn parse_event_headers(h: &[u8]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut i = 0;
    while i < h.len() {
        let name_len = h[i] as usize;
        if h.len() < i + 2 + name_len {
            break;
        }
        let name = String::from_utf8_lossy(&h[i + 1..i + 1 + name_len]).into_owned();
        let ty = h[i + 1 + name_len];
        i += 2 + name_len;
        match ty {
            0 | 1 => {}
            2 => {
                if h.len() < i + 1 {
                    break;
                }
                i += 1;
            }
            3 => {
                if h.len() < i + 2 {
                    break;
                }
                i += 2;
            }
            4 => {
                if h.len() < i + 4 {
                    break;
                }
                i += 4;
            }
            5 | 8 => {
                if h.len() < i + 8 {
                    break;
                }
                i += 8;
            }
            9 => {
                if h.len() < i + 16 {
                    break;
                }
                i += 16;
            }
            6 | 7 => {
                if h.len() < i + 2 {
                    break;
                }
                let vlen = u16::from_be_bytes([h[i], h[i + 1]]) as usize;
                if h.len() < i + 2 + vlen {
                    break;
                }
                if ty == 7 {
                    let value = String::from_utf8_lossy(&h[i + 2..i + 2 + vlen]).into_owned();
                    out.insert(name, value);
                }
                i += 2 + vlen;
            }
            _ => break,
        }
    }
    out
}

// ---- Unified Kiro stream events + ThinkParser ----------------------------------

#[derive(Debug)]
enum RawEvent {
    AssistantText(String),
    ReasoningText(String),
    ReasoningSig {
        signature: String,
        encrypted: Option<Value>,
    },
    ReasoningRedacted(String),
    ToolUse {
        tool_use_id: String,
        name: Option<String>,
        input_delta: String,
    },
    Metadata {
        stop_reason: Option<String>,
        input_tokens: u64,
        output_tokens: u64,
        cache_read: u64,
        cache_write: u64,
        has_usage: bool,
    },
    Metering {
        credits: f64,
    },
    ContextUsage {
        percentage: f64,
    },
    Error(String),
}

fn format_exception(kind: &str, payload: &[u8]) -> String {
    let raw = String::from_utf8_lossy(payload);
    let parsed = serde_json::from_str::<Value>(&raw).unwrap_or(Value::Null);
    let mut msg = parsed["message"]
        .as_str()
        .or_else(|| parsed["Message"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| raw.trim().to_string());
    if let Some(reason) = parsed["reason"].as_str().filter(|s| !s.is_empty()) {
        msg = format!("{msg} ({reason})");
    }
    if kind.to_ascii_lowercase().contains("throttl") {
        return format!("rate limited: {msg}");
    }
    if kind.is_empty() {
        msg
    } else {
        format!("{kind}: {msg}")
    }
}

fn decode_gar_frame(frame: EventFrame) -> Option<RawEvent> {
    let msg_type = frame
        .headers
        .get(":message-type")
        .map(String::as_str)
        .unwrap_or("");
    if msg_type == "exception" || msg_type == "error" {
        let kind = frame
            .headers
            .get(":exception-type")
            .or_else(|| frame.headers.get(":error-code"))
            .map(String::as_str)
            .unwrap_or("");
        return Some(RawEvent::Error(format_exception(kind, &frame.payload)));
    }
    let kind = frame
        .headers
        .get(":event-type")
        .map(String::as_str)
        .unwrap_or("");
    if matches!(
        kind,
        "error"
            | "throttlingError"
            | "validationError"
            | "serviceUnavailableError"
            | "internalServerException"
    ) {
        return Some(RawEvent::Error(format_exception(kind, &frame.payload)));
    }
    let m: Value = serde_json::from_slice(&frame.payload).ok()?;
    match kind {
        "assistantResponseEvent" => Some(RawEvent::AssistantText(
            m["content"].as_str().unwrap_or("").to_string(),
        )),
        "reasoningContentEvent" => {
            if let Some(redacted) = m["redactedContent"].as_str().filter(|s| !s.is_empty()) {
                return Some(RawEvent::ReasoningRedacted(redacted.to_string()));
            }
            if let Some(sig) = m["signature"].as_str().filter(|s| !s.is_empty()) {
                let text = m["text"].as_str().unwrap_or("");
                let enc = if !text.is_empty() {
                    Some(json!({"reasoningText": {"text": text, "signature": sig}}))
                } else {
                    None
                };
                return Some(RawEvent::ReasoningSig {
                    signature: sig.to_string(),
                    encrypted: enc,
                });
            }
            m["text"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| RawEvent::ReasoningText(s.to_string()))
        }
        "toolUseEvent" => {
            let id = m["toolUseId"].as_str().unwrap_or("").to_string();
            let name = m["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let input_delta = match m.get("input") {
                Some(Value::String(s)) => s.clone(),
                Some(v) if !v.is_null() => {
                    let s = v.to_string();
                    if s == "{}" {
                        String::new()
                    } else {
                        s
                    }
                }
                _ => String::new(),
            };
            Some(RawEvent::ToolUse {
                tool_use_id: id,
                name,
                input_delta,
            })
        }
        "metadataEvent" | "messageMetadataEvent" => {
            let stop_reason = m["stopReason"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let tu = m.get("tokenUsage").filter(|v| v.is_object());
            let (has_usage, input_tokens, output_tokens, cache_read, cache_write) = match tu {
                Some(u) => (
                    true,
                    u["uncachedInputTokens"]
                        .as_u64()
                        .or_else(|| u["inputTokens"].as_u64())
                        .unwrap_or(0),
                    u["outputTokens"].as_u64().unwrap_or(0),
                    u["cacheReadInputTokens"].as_u64().unwrap_or(0),
                    u["cacheWriteInputTokens"].as_u64().unwrap_or(0),
                ),
                None => (false, 0, 0, 0, 0),
            };
            Some(RawEvent::Metadata {
                stop_reason,
                input_tokens,
                output_tokens,
                cache_read,
                cache_write,
                has_usage,
            })
        }
        "meteringEvent" => {
            let usage = m["usage"].as_f64()?;
            let unit_ok = m["unit"]
                .as_str()
                .is_none_or(|u| u.to_ascii_lowercase().starts_with("credit"));
            (usage.is_finite() && usage >= 0.0 && unit_ok)
                .then_some(RawEvent::Metering { credits: usage })
        }
        "contextUsageEvent" => {
            let pct = m["contextUsagePercentage"].as_f64()?;
            (pct.is_finite() && pct >= 0.0).then_some(RawEvent::ContextUsage { percentage: pct })
        }
        _ => None,
    }
}

struct CrSseDecoder {
    buf: String,
    open: HashSet<String>,
    argued: HashSet<String>,
    current_call: Option<String>,
    refused: bool,
}

impl CrSseDecoder {
    fn new() -> Self {
        Self {
            buf: String::new(),
            open: HashSet::new(),
            argued: HashSet::new(),
            current_call: None,
            refused: false,
        }
    }

    fn push(&mut self, chunk: &[u8]) -> Result<Vec<RawEvent>> {
        let s = std::str::from_utf8(chunk).map_err(|_| "Kiro SSE 编码无效")?;
        self.buf.push_str(s);
        let mut out = Vec::new();
        while let Some(pos) = self.buf.find('\n') {
            let line = self.buf[..pos].trim_end_matches('\r').to_string();
            self.buf.drain(..=pos);
            self.process_line(&line, &mut out);
        }
        if self.buf.len() > MAX_SSE_LINE {
            return Err("Kiro SSE 单行超过 4 MiB 上限".into());
        }
        Ok(out)
    }

    fn finish(&mut self) -> Vec<RawEvent> {
        let mut out = Vec::new();
        if !self.buf.is_empty() {
            let line = std::mem::take(&mut self.buf);
            self.process_line(line.trim_end_matches('\r'), &mut out);
        }
        out
    }

    fn process_line(&mut self, line: &str, out: &mut Vec<RawEvent>) {
        let Some(rest) = line.strip_prefix("data:") else {
            return;
        };
        let d = rest.trim();
        if d.is_empty() || d == "[DONE]" {
            return;
        }
        let Ok(w) = serde_json::from_str::<Value>(d) else {
            return;
        };
        match w["type"].as_str().unwrap_or("") {
            "response.output_text.delta" => {
                if let Some(delta) = w["delta"].as_str() {
                    out.push(RawEvent::AssistantText(delta.to_string()));
                }
            }
            "response.reasoning_text.delta" | "response.reasoning.delta" => {
                if let Some(delta) = w["delta"].as_str() {
                    out.push(RawEvent::ReasoningText(delta.to_string()));
                }
            }
            "response.output_item.done" if w["item"]["type"] == "reasoning" => {
                if let Some(raw_enc) = w["item"]["encrypted_content"].as_str() {
                    if let Ok(env) = serde_json::from_str::<Value>(raw_enc) {
                        if let Some(sig) = env["reasoningText"]["signature"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                        {
                            out.push(RawEvent::ReasoningSig {
                                signature: sig.to_string(),
                                encrypted: Some(env.clone()),
                            });
                        }
                        if let Some(redacted) =
                            env["redactedContent"].as_str().filter(|s| !s.is_empty())
                        {
                            out.push(RawEvent::ReasoningRedacted(redacted.to_string()));
                        }
                    }
                }
            }
            "response.refusal.delta" => {
                if let Some(delta) = w["delta"].as_str() {
                    self.refused = true;
                    out.push(RawEvent::AssistantText(delta.to_string()));
                }
            }
            "response.refusal.done" => {
                if !self.refused {
                    if let Some(refusal) = w["refusal"].as_str() {
                        out.push(RawEvent::AssistantText(refusal.to_string()));
                    }
                }
            }
            "response.output_item.added" if w["item"]["type"] == "function_call" => {
                let id = w["item"]["call_id"]
                    .as_str()
                    .or_else(|| w["item"]["id"].as_str())
                    .unwrap_or("")
                    .to_string();
                let name = w["item"]["name"].as_str().map(str::to_string);
                let args = w["item"]["arguments"].as_str().unwrap_or("").to_string();
                self.current_call = Some(id.clone());
                self.open.insert(id.clone());
                out.push(RawEvent::ToolUse {
                    tool_use_id: id,
                    name,
                    input_delta: args,
                });
            }
            "response.function_call_arguments.delta" => {
                if let Some(delta) = w["delta"].as_str() {
                    if let Some(id) = self.current_call.clone() {
                        self.argued.insert(id.clone());
                        out.push(RawEvent::ToolUse {
                            tool_use_id: id,
                            name: None,
                            input_delta: delta.to_string(),
                        });
                    }
                }
            }
            "response.function_call_arguments.done" => {
                if let Some(id) = self.current_call.take() {
                    self.open.remove(&id);
                    self.argued.remove(&id);
                }
            }
            "response.output_item.done" if w["item"]["type"] == "function_call" => {
                let id = w["item"]["call_id"]
                    .as_str()
                    .or_else(|| w["item"]["id"].as_str())
                    .unwrap_or("")
                    .to_string();
                if !self.open.remove(&id) {
                    return;
                }
                if !self.argued.remove(&id) {
                    let args = w["item"]["arguments"].as_str().unwrap_or("").to_string();
                    out.push(RawEvent::ToolUse {
                        tool_use_id: id,
                        name: None,
                        input_delta: args,
                    });
                }
            }
            "response.completed" | "response.incomplete" => {
                let r = &w["response"];
                let incomplete = w["type"] == "response.incomplete" || r["status"] == "incomplete";
                let stop_reason = if incomplete {
                    match r["incomplete_details"]["reason"].as_str() {
                        Some("max_output_tokens") => "MAX_TOKENS",
                        Some("content_filter") => "CONTENT_FILTERED",
                        Some("compaction_required_for_model_handoff") => {
                            "COMPACTION_REQUIRED_FOR_MODEL_HANDOFF"
                        }
                        _ => "END_TURN",
                    }
                } else {
                    "END_TURN"
                };
                let usage_obj = r.get("usage").filter(|v| v.is_object());
                let (has_usage, input_tokens, output_tokens, cache_read, cache_write) =
                    match usage_obj {
                        Some(u) if u["input_tokens"].is_u64() || u["output_tokens"].is_u64() => (
                            true,
                            u["input_tokens"].as_u64().unwrap_or(0),
                            u["output_tokens"].as_u64().unwrap_or(0),
                            u["input_tokens_details"]["cached_tokens"]
                                .as_u64()
                                .unwrap_or(0),
                            0,
                        ),
                        _ => (false, 0, 0, 0, 0),
                    };
                out.push(RawEvent::Metadata {
                    stop_reason: Some(stop_reason.into()),
                    input_tokens,
                    output_tokens,
                    cache_read,
                    cache_write,
                    has_usage,
                });
                if let Some(pct) = r["usage"]["kiro:context_usage_percentage"]
                    .as_f64()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                {
                    out.push(RawEvent::ContextUsage { percentage: pct });
                }
                if let Some(val) = r["usage"]["kiro:credits"]["value"]
                    .as_f64()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                {
                    out.push(RawEvent::Metering { credits: val });
                }
            }
            "error" | "response.failed" => {
                let err_val = if w["type"] == "error" {
                    &w["error"]
                } else {
                    &w["response"]["error"]
                };
                let code = err_val["code"].as_str();
                let ty = err_val["type"].as_str();
                let reason = cr_reason(
                    if code == Some("context_length_exceeded") {
                        413
                    } else {
                        0
                    },
                    code,
                );
                let mut msg = err_val["message"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        format!(
                            "CreateResponse stream failed ({})",
                            ty.or(code).unwrap_or("unknown")
                        )
                    });
                if let Some(ref r) = reason {
                    msg.push_str(&format!(" ({r})"));
                }
                out.push(RawEvent::Error(msg));
            }
            _ => {}
        }
    }
}

struct ThinkParser {
    state: u8, // 0: unknown, 1: thinking, 2: text
    buf: String,
    said: bool,
}

impl ThinkParser {
    const OPEN: &'static str = "<thinking>";
    const CLOSE: &'static str = "</thinking>";

    fn new() -> Self {
        Self {
            state: 0,
            buf: String::new(),
            said: false,
        }
    }

    fn partial_suffix(s: &str, tag: &str) -> usize {
        let max = (tag.len() - 1).min(s.len());
        for n in (1..=max).rev() {
            if s.is_char_boundary(s.len() - n) && s.ends_with(&tag[..n]) {
                return n;
            }
        }
        0
    }

    fn feed(&mut self, s: &str) -> Vec<(bool, String)> {
        self.buf.push_str(s);
        let mut out = Vec::new();
        loop {
            if self.state == 0 {
                let trimmed = self.buf.trim_start_matches([' ', '\t', '\r', '\n']);
                if let Some(rest) = trimmed.strip_prefix(Self::OPEN) {
                    self.buf = rest.to_string();
                    self.state = 1;
                    continue;
                }
                if trimmed.len() < Self::OPEN.len() && Self::OPEN.starts_with(trimmed) {
                    return out;
                }
                self.state = 2;
                continue;
            }
            if self.state == 1 {
                if !self.said {
                    let trimmed = self.buf.trim_start_matches(['\r', '\n']).to_string();
                    self.buf = trimmed;
                    if self.buf.is_empty() {
                        return out;
                    }
                }
                if let Some(pos) = self.buf.find(Self::CLOSE) {
                    if pos > 0 {
                        out.push((true, self.buf[..pos].to_string()));
                        self.said = true;
                    }
                    self.buf = self.buf[pos + Self::CLOSE.len()..]
                        .trim_start_matches(['\r', '\n'])
                        .to_string();
                    self.state = 2;
                    continue;
                }
                let keep = Self::partial_suffix(&self.buf, Self::CLOSE);
                let emit_len = self.buf.len() - keep;
                if emit_len > 0 {
                    out.push((true, self.buf[..emit_len].to_string()));
                    self.buf = self.buf[emit_len..].to_string();
                    self.said = true;
                }
                return out;
            }
            if !self.buf.is_empty() {
                out.push((false, std::mem::take(&mut self.buf)));
            }
            return out;
        }
    }

    fn end(&mut self) -> Vec<(bool, String)> {
        if self.buf.is_empty() {
            return vec![];
        }
        let is_think = self.state == 1;
        if self.state == 0 {
            self.state = 2;
        }
        vec![(is_think, std::mem::take(&mut self.buf))]
    }
}

#[derive(Debug)]
enum AnthropicItem {
    Text(String),
    Think(String),
    Sig(String),
    Redacted(String),
    ToolStart {
        id: String,
        name: String,
    },
    ToolArgs(String),
    Stop {
        reason: String,
        input_tokens: u64,
        output_tokens: u64,
        cache_read: u64,
        cache_write: u64,
        reported: bool,
        credits: Option<f64>,
        context_usage_percentage: Option<f64>,
    },
    Error(String),
}

struct EventTranslator {
    budget: u64,
    scope: String,
    names: HashMap<String, String>,
    think: ThinkParser,
    reasoning_buf: String,
    current_tool: String,
    tool_count: usize,
    stop_reason: String,
    input_tokens: u64,
    output_tokens: u64,
    cache_read: u64,
    cache_write: u64,
    reported: bool,
    credits: Option<f64>,
    context_usage_percentage: Option<f64>,
    said_chars: usize,
}

impl EventTranslator {
    fn new(budget: u64, scope: String, names: HashMap<String, String>) -> Self {
        Self {
            budget,
            scope,
            names,
            think: ThinkParser::new(),
            reasoning_buf: String::new(),
            current_tool: String::new(),
            tool_count: 0,
            stop_reason: String::new(),
            input_tokens: 0,
            output_tokens: 0,
            cache_read: 0,
            cache_write: 0,
            reported: false,
            credits: None,
            context_usage_percentage: None,
            said_chars: 0,
        }
    }

    fn handle(&mut self, ev: RawEvent) -> Vec<AnthropicItem> {
        let mut out = Vec::new();
        match ev {
            RawEvent::Error(msg) => {
                for (is_think, text) in self.think.end() {
                    out.push(if is_think {
                        AnthropicItem::Think(text)
                    } else {
                        AnthropicItem::Text(text)
                    });
                }
                out.push(AnthropicItem::Error(msg));
            }
            RawEvent::AssistantText(text) => {
                self.said_chars += text.len();
                if self.budget > 0 {
                    for (is_think, piece) in self.think.feed(&text) {
                        out.push(if is_think {
                            AnthropicItem::Think(piece)
                        } else {
                            AnthropicItem::Text(piece)
                        });
                    }
                } else if !text.is_empty() {
                    out.push(AnthropicItem::Text(text));
                }
            }
            RawEvent::ReasoningText(text) => {
                self.reasoning_buf.push_str(&text);
                self.said_chars += text.len();
                out.push(AnthropicItem::Think(text));
            }
            RawEvent::ReasoningSig {
                signature,
                encrypted,
            } => {
                let content = encrypted.unwrap_or_else(|| {
                    json!({"reasoningText": {"text": self.reasoning_buf, "signature": signature}})
                });
                out.push(AnthropicItem::Sig(seal_reasoning(&content, &self.scope)));
                self.reasoning_buf.clear();
            }
            RawEvent::ReasoningRedacted(data) => {
                out.push(AnthropicItem::Redacted(seal_reasoning(
                    &json!({"redactedContent": data}),
                    &self.scope,
                )));
            }
            RawEvent::ToolUse {
                tool_use_id,
                name,
                input_delta,
            } => {
                if !tool_use_id.is_empty() && tool_use_id != self.current_tool {
                    for (is_think, piece) in self.think.end() {
                        out.push(if is_think {
                            AnthropicItem::Think(piece)
                        } else {
                            AnthropicItem::Text(piece)
                        });
                    }
                    self.current_tool = tool_use_id.clone();
                    self.tool_count += 1;
                    let raw_name = name.unwrap_or_default();
                    let restored = self.names.get(&raw_name).cloned().unwrap_or(raw_name);
                    out.push(AnthropicItem::ToolStart {
                        id: tool_use_id,
                        name: restored,
                    });
                }
                if !input_delta.is_empty() {
                    self.said_chars += input_delta.len();
                    out.push(AnthropicItem::ToolArgs(input_delta));
                }
            }
            RawEvent::Metadata {
                stop_reason,
                input_tokens,
                output_tokens,
                cache_read,
                cache_write,
                has_usage,
            } => {
                if let Some(sr) = stop_reason {
                    self.stop_reason = sr;
                }
                if has_usage {
                    self.reported = true;
                    self.input_tokens += input_tokens;
                    self.output_tokens += output_tokens;
                    self.cache_read += cache_read;
                    self.cache_write += cache_write;
                }
            }
            RawEvent::Metering { credits } => {
                self.credits = Some(self.credits.unwrap_or(0.0) + credits);
            }
            RawEvent::ContextUsage { percentage } => {
                self.context_usage_percentage = Some(percentage);
            }
        }
        out
    }

    fn finish(&mut self) -> Vec<AnthropicItem> {
        let mut out = Vec::new();
        for (is_think, piece) in self.think.end() {
            out.push(if is_think {
                AnthropicItem::Think(piece)
            } else {
                AnthropicItem::Text(piece)
            });
        }
        let input_tokens = self.input_tokens;
        let output_tokens = self.output_tokens;
        let full = self
            .stop_reason
            .eq_ignore_ascii_case("model_context_window_exceeded");
        if full && self.said_chars == 0 && self.tool_count == 0 {
            out.push(AnthropicItem::Error(
                "the reply stopped as the model's context window was full (MODEL_CONTEXT_WINDOW_EXCEEDED)".into(),
            ));
            return out;
        }
        let reason = if self.tool_count > 0 {
            "tool_use"
        } else if full {
            "model_context_window_exceeded"
        } else if self.stop_reason.eq_ignore_ascii_case("max_tokens") {
            "max_tokens"
        } else if self.stop_reason.eq_ignore_ascii_case("content_filtered") {
            "refusal"
        } else {
            "end_turn"
        };
        out.push(AnthropicItem::Stop {
            reason: reason.to_string(),
            input_tokens,
            output_tokens,
            cache_read: self.cache_read,
            cache_write: self.cache_write,
            reported: self.reported,
            credits: self.credits,
            context_usage_percentage: self.context_usage_percentage,
        });
        out
    }
}

fn sse_bytes(event: &str, data: Value) -> axum::body::Bytes {
    axum::body::Bytes::from(format!("event: {event}\ndata: {data}\n\n"))
}

struct SseEmitter {
    msg_id: String,
    model: String,
    context_window: Option<u64>,
    started: bool,
    index: i64,
    open: &'static str,
}

impl SseEmitter {
    fn new(model: String, context_window: Option<u64>) -> Self {
        let mut b = [0u8; 12];
        let _ = getrandom::fill(&mut b);
        Self {
            msg_id: format!("msg_{}", hex(&b)),
            model,
            context_window,
            started: false,
            index: -1,
            open: "",
        }
    }

    fn ensure_started(&mut self, out: &mut Vec<axum::body::Bytes>) {
        if !self.started {
            self.started = true;
            out.push(sse_bytes(
                "message_start",
                json!({
                    "type": "message_start",
                    "message": {
                        "id": self.msg_id,
                        "type": "message",
                        "role": "assistant",
                        "model": self.model,
                        "content": [],
                        "stop_reason": null,
                        "stop_sequence": null,
                        "usage": { "input_tokens": 0, "output_tokens": 0 }
                    }
                }),
            ));
        }
    }

    fn close_block(&mut self, out: &mut Vec<axum::body::Bytes>) {
        if !self.open.is_empty() {
            out.push(sse_bytes(
                "content_block_stop",
                json!({"type": "content_block_stop", "index": self.index}),
            ));
            self.open = "";
        }
    }

    fn begin_block(&mut self, kind: &'static str, block: Value, out: &mut Vec<axum::body::Bytes>) {
        self.close_block(out);
        self.index += 1;
        self.open = kind;
        out.push(sse_bytes(
            "content_block_start",
            json!({"type": "content_block_start", "index": self.index, "content_block": block}),
        ));
    }

    fn emit(&mut self, item: AnthropicItem) -> Vec<axum::body::Bytes> {
        let mut out = Vec::new();
        self.ensure_started(&mut out);
        match item {
            AnthropicItem::Text(text) => {
                if self.open != "text" {
                    self.begin_block("text", json!({"type": "text", "text": ""}), &mut out);
                }
                out.push(sse_bytes(
                    "content_block_delta",
                    json!({
                        "type": "content_block_delta",
                        "index": self.index,
                        "delta": { "type": "text_delta", "text": text }
                    }),
                ));
            }
            AnthropicItem::Think(text) => {
                if self.open != "thinking" {
                    self.begin_block(
                        "thinking",
                        json!({"type": "thinking", "thinking": "", "signature": ""}),
                        &mut out,
                    );
                }
                out.push(sse_bytes(
                    "content_block_delta",
                    json!({
                        "type": "content_block_delta",
                        "index": self.index,
                        "delta": { "type": "thinking_delta", "thinking": text }
                    }),
                ));
            }
            AnthropicItem::Sig(sig) => {
                if self.open != "thinking" {
                    self.begin_block(
                        "thinking",
                        json!({"type": "thinking", "thinking": "", "signature": ""}),
                        &mut out,
                    );
                }
                out.push(sse_bytes(
                    "content_block_delta",
                    json!({
                        "type": "content_block_delta",
                        "index": self.index,
                        "delta": { "type": "signature_delta", "signature": sig }
                    }),
                ));
            }
            AnthropicItem::Redacted(data) => {
                self.begin_block(
                    "redacted",
                    json!({"type": "redacted_thinking", "data": data}),
                    &mut out,
                );
                self.close_block(&mut out);
            }
            AnthropicItem::ToolStart { id, name } => {
                self.begin_block(
                    "tool",
                    json!({"type": "tool_use", "id": id, "name": name, "input": {}}),
                    &mut out,
                );
            }
            AnthropicItem::ToolArgs(delta) => {
                if self.open == "tool" {
                    out.push(sse_bytes(
                        "content_block_delta",
                        json!({
                            "type": "content_block_delta",
                            "index": self.index,
                            "delta": { "type": "input_json_delta", "partial_json": delta }
                        }),
                    ));
                }
            }
            AnthropicItem::Error(msg) => {
                self.close_block(&mut out);
                out.push(sse_bytes(
                    "error",
                    json!({"type": "error", "error": {"type": "api_error", "message": msg}}),
                ));
            }
            AnthropicItem::Stop {
                reason,
                input_tokens,
                output_tokens,
                cache_read,
                cache_write,
                reported,
                credits,
                context_usage_percentage,
            } => {
                self.close_block(&mut out);
                let mut usage = json!({
                    "input_tokens": input_tokens,
                    "output_tokens": output_tokens
                });
                if reported {
                    usage["cache_read_input_tokens"] = json!(cache_read);
                    usage["cache_creation_input_tokens"] = json!(cache_write);
                } else {
                    usage["usage_unreported"] = json!(true);
                }
                if let Some(c) = credits {
                    usage["credit"] = json!(c);
                }
                if let Some(pct) = context_usage_percentage {
                    usage["context_usage_percentage"] = json!(pct);
                    if let Some(win) = self.context_window.filter(|&w| w > 0) {
                        usage["context_window"] = json!(win);
                    }
                }
                out.push(sse_bytes(
                    "message_delta",
                    json!({
                        "type": "message_delta",
                        "delta": { "stop_reason": reason, "stop_sequence": null },
                        "usage": usage
                    }),
                ));
                out.push(sse_bytes("message_stop", json!({"type": "message_stop"})));
            }
        }
        out
    }
}

fn looks_like_quota(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "quota",
        "insufficient",
        "balance",
        "credit",
        "billing",
        "exceeded",
        "rate limit",
        "rate_limit",
        "usage limit",
        "usage_limit",
        "too many requests",
        "overloaded",
    ]
    .iter()
    .any(|w| lower.contains(w))
}

fn pre_stream_error(msg: &str) -> Result<reqwest::Response> {
    if is_too_long(msg) {
        return error_response(
            400,
            &format!("input is too long for the model's context: {msg}"),
            None,
        );
    }
    if msg.contains(USER_RATE) {
        return error_response(429, msg, Some(USER_RATE_WAIT_MS));
    }
    let status = if looks_like_quota(msg) { 429 } else { 502 };
    error_response(status, msg, None)
}

pub(super) struct TranslateContext {
    pub is_create_response: bool,
    pub model: String,
    pub context_window: Option<u64>,
    pub budget: u64,
    pub scope: String,
    pub names: HashMap<String, String>,
    pub wire: KiroWire,
}

pub(super) async fn translate_stream(
    upstream: reqwest::Response,
    ctx: TranslateContext,
    mut cancel: tokio::sync::watch::Receiver<bool>,
) -> Result<reqwest::Response> {
    let TranslateContext {
        is_create_response,
        model,
        context_window,
        budget,
        scope,
        names,
        wire,
    } = ctx;
    let mut byte_stream = upstream.bytes_stream();
    let mut cr_decoder = CrSseDecoder::new();
    let mut es_decoder = EventStreamDecoder::new();
    let mut translator = EventTranslator::new(budget, scope, names);

    // Peek until the first AnthropicItem so pre-content failures surface as HTTP errors.
    let mut initial_items: Vec<AnthropicItem> = Vec::new();
    let mut eof = false;
    while initial_items.is_empty() && !eof {
        let next = tokio::select! {
            biased;
            _ = cancel.changed() => return Err("请求已取消".into()),
            chunk = byte_stream.next() => chunk,
        };
        match next {
            None => {
                eof = true;
                if is_create_response {
                    for ev in cr_decoder.finish() {
                        initial_items.extend(translator.handle(ev));
                    }
                } else if let Err(e) = es_decoder.finish() {
                    initial_items.push(AnthropicItem::Error(e));
                }
                if !initial_items
                    .iter()
                    .any(|i| matches!(i, AnthropicItem::Error(_)))
                {
                    initial_items.extend(translator.finish());
                }
            }
            Some(Err(e)) => {
                return pre_stream_error(&format!("Kiro 响应流中断：{e}"));
            }
            Some(Ok(chunk)) => {
                let raw_events = if is_create_response {
                    match cr_decoder.push(&chunk) {
                        Ok(evs) => evs,
                        Err(e) => return pre_stream_error(&e),
                    }
                } else {
                    match es_decoder.push(&chunk) {
                        Ok(frames) => frames.into_iter().filter_map(decode_gar_frame).collect(),
                        Err(e) => return pre_stream_error(&e),
                    }
                };
                for ev in raw_events {
                    initial_items.extend(translator.handle(ev));
                }
            }
        }
    }

    if let Some(AnthropicItem::Error(msg)) = initial_items.first() {
        let mut resp = pre_stream_error(msg)?;
        resp.extensions_mut().insert(wire);
        return Ok(resp);
    }

    let mut emitter = SseEmitter::new(model, context_window);
    let stream = async_stream::stream! {
        let mut terminated = false;
        for item in initial_items {
            let is_end = matches!(item, AnthropicItem::Stop { .. } | AnthropicItem::Error(_));
            for bytes in emitter.emit(item) {
                yield Ok::<_, std::io::Error>(bytes);
            }
            if is_end {
                terminated = true;
                break;
            }
        }
        if eof || terminated {
            return;
        }
        loop {
            let next = tokio::select! {
                biased;
                _ = cancel.changed() => {
                    return;
                }
                chunk = byte_stream.next() => chunk,
            };
            match next {
                None => {
                    let tail = if is_create_response {
                        cr_decoder
                            .finish()
                            .into_iter()
                            .flat_map(|ev| translator.handle(ev))
                            .collect::<Vec<_>>()
                    } else if let Err(e) = es_decoder.finish() {
                        vec![AnthropicItem::Error(e)]
                    } else {
                        vec![]
                    };
                    let mut had_err = false;
                    for item in tail {
                        if matches!(item, AnthropicItem::Error(_)) {
                            had_err = true;
                        }
                        for bytes in emitter.emit(item) {
                            yield Ok(bytes);
                        }
                    }
                    if !had_err {
                        for item in translator.finish() {
                            for bytes in emitter.emit(item) {
                                yield Ok(bytes);
                            }
                        }
                    }
                    return;
                }
                Some(Err(e)) => {
                    for bytes in emitter.emit(AnthropicItem::Error(format!("Kiro 响应流中断：{e}"))) {
                        yield Ok(bytes);
                    }
                    return;
                }
                Some(Ok(chunk)) => {
                    let raw_events = if is_create_response {
                        match cr_decoder.push(&chunk) {
                            Ok(evs) => evs,
                            Err(e) => {
                                for bytes in emitter.emit(AnthropicItem::Error(e)) {
                                    yield Ok(bytes);
                                }
                                return;
                            }
                        }
                    } else {
                        match es_decoder.push(&chunk) {
                            Ok(frames) => frames.into_iter().filter_map(decode_gar_frame).collect(),
                            Err(e) => {
                                for bytes in emitter.emit(AnthropicItem::Error(e)) {
                                    yield Ok(bytes);
                                }
                                return;
                            }
                        }
                    };
                    for ev in raw_events {
                        for item in translator.handle(ev) {
                            let is_end = matches!(item, AnthropicItem::Error(_) | AnthropicItem::Stop { .. });
                            for bytes in emitter.emit(item) {
                                yield Ok(bytes);
                            }
                            if is_end {
                                return;
                            }
                        }
                    }
                }
            }
        }
    };

    let body = reqwest::Body::wrap_stream(stream);
    let mut response = reqwest::Response::from(
        axum::http::Response::builder()
            .status(200)
            .header("content-type", "text/event-stream")
            .header("cache-control", "no-cache")
            .body(body)
            .map_err(err)?,
    );
    response.extensions_mut().insert(wire);
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_event_frame(headers: &[(&str, &str)], payload: &[u8]) -> Vec<u8> {
        let mut h = Vec::new();
        for (k, v) in headers {
            h.push(k.len() as u8);
            h.extend_from_slice(k.as_bytes());
            h.push(7u8); // string
            h.extend_from_slice(&(v.len() as u16).to_be_bytes());
            h.extend_from_slice(v.as_bytes());
        }
        let total = (12 + h.len() + payload.len() + 4) as u32;
        let hlen = h.len() as u32;
        let mut frame = Vec::with_capacity(total as usize);
        frame.extend_from_slice(&total.to_be_bytes());
        frame.extend_from_slice(&hlen.to_be_bytes());
        let prelude_crc = crc32(&frame[0..8]);
        frame.extend_from_slice(&prelude_crc.to_be_bytes());
        frame.extend_from_slice(&h);
        frame.extend_from_slice(payload);
        let msg_crc = crc32(&frame);
        frame.extend_from_slice(&msg_crc.to_be_bytes());
        frame
    }

    #[test]
    fn event_stream_roundtrip_and_crc_verification() {
        let mut raw = encode_event_frame(
            &[
                (":message-type", "event"),
                (":event-type", "assistantResponseEvent"),
            ],
            br#"{"content":"hello "}"#,
        );
        raw.extend(encode_event_frame(
            &[
                (":message-type", "event"),
                (":event-type", "assistantResponseEvent"),
            ],
            br#"{"content":"world"}"#,
        ));
        let mut dec = EventStreamDecoder::new();
        // Feed in small chunks to exercise buffering.
        let mut frames = Vec::new();
        for chunk in raw.chunks(7) {
            frames.extend(dec.push(chunk).unwrap());
        }
        dec.finish().unwrap();
        assert_eq!(frames.len(), 2);
        match decode_gar_frame(frames.remove(0)) {
            Some(RawEvent::AssistantText(t)) => assert_eq!(t, "hello "),
            other => panic!("unexpected: {other:?}"),
        }
        match decode_gar_frame(frames.remove(0)) {
            Some(RawEvent::AssistantText(t)) => assert_eq!(t, "world"),
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn tool_name_shortening_and_gar_to_responses_conversion() {
        let long_name =
            "mcp__plugin_super_long_server_name_exceeding_sixty_four_characters__read_file";
        assert!(long_name.len() > 64);
        let req = json!({
            "model": "claude-sonnet-4.6",
            "system": [{"type": "text", "text": "x-anthropic-billing-header: cc_version=1; cch=abc;\nYou are helpful."}],
            "messages": [{"role": "user", "content": "hi"}],
            "tools": [{"name": long_name, "description": "Read", "input_schema": {"properties": {"path": {"type": "string"}}}}]
        });
        let map = tool_name_map(&req);
        let short = tool_name(long_name);
        assert!(short.len() <= 64);
        assert_eq!(map.get(&short).map(String::as_str), Some(long_name));

        let gar = build_gar_request(
            &req,
            "claude-sonnet-4.6",
            "arn:aws:codewhisperer:us-east-1:123456789012:profile/TEST",
            "scope",
            None,
            Some("sess-1"),
        )
        .unwrap();
        assert_eq!(
            gar["profileArn"],
            "arn:aws:codewhisperer:us-east-1:123456789012:profile/TEST"
        );
        assert_eq!(
            gar["conversationState"]["history"][0]["userInputMessage"]["content"],
            "You are helpful."
        );
        assert_eq!(
            gar["conversationState"]["currentMessage"]["userInputMessage"]
                ["userInputMessageContext"]["tools"][0]["toolSpecification"]["inputSchema"]["json"]
                ["type"],
            "object"
        );

        let cr = build_responses_request(&gar);
        assert_eq!(cr["model"], "claude-sonnet-4.6");
        assert_eq!(cr["input"][0]["content"], "You are helpful.\n\nhi");
        assert_eq!(cr["tools"][0]["name"], short);
    }

    #[test]
    fn think_parser_splits_tags_across_chunks() {
        let mut p = ThinkParser::new();
        let mut out = Vec::new();
        for piece in ["<thin", "king>\nstep 1", "</thi", "nking>\nanswer"] {
            out.extend(p.feed(piece));
        }
        out.extend(p.end());
        assert_eq!(
            out,
            vec![(true, "step 1".to_string()), (false, "answer".to_string())]
        );
    }

    #[test]
    fn cr_sse_decoder_handles_text_reasoning_tools_and_credits() {
        let mut dec = CrSseDecoder::new();
        let sse = concat!(
            "data: {\"type\":\"response.reasoning_text.delta\",\"delta\":\"plan\"}\n\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"ok\"}\n\n",
            "data: {\"type\":\"response.output_item.added\",\"item\":{\"type\":\"function_call\",\"call_id\":\"c1\",\"name\":\"lookup\",\"arguments\":\"\"}}\n\n",
            "data: {\"type\":\"response.function_call_arguments.delta\",\"delta\":\"{\\\"q\\\":\\\"a\\\"}\"}\n\n",
            "data: {\"type\":\"response.function_call_arguments.done\"}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"usage\":{\"kiro:credits\":{\"value\":0.12},\"kiro:context_usage_percentage\":14.5}}}\n\n",
        );
        let events = dec.push(sse.as_bytes()).unwrap();
        assert!(events.len() >= 6);
        assert!(matches!(&events[0], RawEvent::ReasoningText(s) if s == "plan"));
        assert!(matches!(&events[1], RawEvent::AssistantText(s) if s == "ok"));
        assert!(events.iter().any(
            |e| matches!(e, RawEvent::Metering { credits } if (*credits - 0.12).abs() < 1e-6)
        ));
        assert!(events.iter().any(|e| matches!(e, RawEvent::ContextUsage { percentage } if (*percentage - 14.5).abs() < 1e-6)));
    }

    #[test]
    fn sse_emitter_attaches_context_window_with_context_usage_percentage() {
        let mut with_win = SseEmitter::new("claude-opus-5.5".into(), Some(1_000_000));
        let frames = with_win.emit(AnthropicItem::Stop {
            reason: "end_turn".into(),
            input_tokens: 0,
            output_tokens: 0,
            cache_read: 0,
            cache_write: 0,
            reported: false,
            credits: Some(0.306),
            context_usage_percentage: Some(2.2463),
        });
        let joined = frames
            .iter()
            .map(|b| String::from_utf8_lossy(b))
            .collect::<String>();
        assert!(joined.contains("\"usage_unreported\":true"), "{joined}");
        assert!(
            joined.contains("\"context_usage_percentage\":2.2463"),
            "{joined}"
        );
        assert!(joined.contains("\"context_window\":1000000"), "{joined}");

        let mut without_win = SseEmitter::new("claude-opus-5.5".into(), None);
        let frames = without_win.emit(AnthropicItem::Stop {
            reason: "end_turn".into(),
            input_tokens: 0,
            output_tokens: 0,
            cache_read: 0,
            cache_write: 0,
            reported: false,
            credits: Some(0.306),
            context_usage_percentage: Some(2.2463),
        });
        let joined = frames
            .iter()
            .map(|b| String::from_utf8_lossy(b))
            .collect::<String>();
        assert!(
            joined.contains("\"context_usage_percentage\":2.2463"),
            "{joined}"
        );
        assert!(!joined.contains("\"context_window\""), "{joined}");
    }
}
