use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn append_tool_id(current: &str, part: &str) -> String {
    if current == part {
        current.to_owned()
    } else {
        format!("{current}{part}")
    }
}

fn items(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::String(s) => vec![json!({"role":"user","content":s})],
        Value::Object(_) => vec![v.clone()],
        _ => vec![],
    }
}
// These Responses tools need an upstream implementation or a conversion that
// this service can reliably execute. Function/MCP wrappers and tool_search are
// client tools and must stay available.
pub(super) fn disable_upstream_builtins(body: &mut Value) -> Result<()> {
    let mut kept = vec![];
    let mut disabled = vec![];
    for tool in items(&body["tools"]) {
        let kind = text(&tool, "type");
        if matches!(
            kind,
            "web_search"
                | "web_search_preview"
                | "web_search_preview_2025_03_11"
                | "file_search"
                | "code_interpreter"
                | "image_generation"
                | "computer"
                | "computer_use_preview"
                | "mcp"
        ) {
            if !disabled.iter().any(|s| s == kind) {
                disabled.push(kind.to_owned());
            }
        } else {
            kept.push(tool);
        }
    }
    if disabled.is_empty() {
        return Ok(());
    }
    if disabled
        .iter()
        .any(|kind| body["tool_choice"]["type"] == *kind)
        || (body["tool_choice"] == "required" && kept.is_empty())
    {
        return Err(format!(
            "当前服务已停用上游内置工具 {}；请关闭强制工具选择后重试，或使用已配置的客户端工具",
            disabled.join(", ")
        ));
    }
    body["tools"] = json!(kept);
    body["instructions"] = json!(format!(
        "{}\nUnavailable upstream built-in tools: {}. These capabilities are disabled for this service. Do not claim to have executed an unavailable built-in or obtained live results without a successful available tool call. Use available client tools, or explain that the requested capability is unavailable.",
        text(body, "instructions"), disabled.join(", ")
    ));
    Ok(())
}
fn string(v: &Value) -> String {
    v.as_str()
        .map(str::to_string)
        .unwrap_or_else(|| v.to_string())
}
fn parts_text(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        s.into()
    } else {
        items(v)
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}
fn frame(event: &str, value: Value) -> String {
    format!("event: {event}\ndata: {value}\n\n")
}

#[derive(Default, Clone)]
pub(super) struct ToolContext {
    pub(super) gemini_single_tool: bool,
    pub(super) gemini_call_scope: String,
    specs: BTreeMap<String, Value>,
    tools: Vec<Value>,
}
impl ToolContext {
    pub(super) fn spec(&self, name: &str) -> Option<&Value> {
        self.specs.get(name)
    }
    fn name(&self, name: &str, namespace: &str) -> String {
        let joined = if namespace.is_empty() {
            name.to_owned()
        } else {
            format!("{namespace}__{name}")
        };
        let legal = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
        let same_tool = |spec: &Value| spec["name"] == name && spec["namespace"] == namespace;
        if joined.len() <= 64
            && joined.bytes().all(legal)
            && self.specs.get(&joined).is_none_or(same_tool)
        {
            return joined;
        }
        let prefix: String = joined
            .bytes()
            .take(46)
            .map(|b| if legal(b) { b as char } else { '_' })
            .collect();
        let hash_byte = |hash: u64, byte: u8| (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        let original_hash = joined.bytes().fold(0xcbf29ce484222325u64, hash_byte);
        let alias = format!("{prefix}_{original_hash:016x}");
        if self.specs.get(&alias).is_none_or(same_tool) {
            return alias;
        }
        // Include the boundary so two namespace/name pairs with the same
        // flattened spelling still have distinct, reversible aliases.
        for salt in 0u64.. {
            let hash = namespace
                .bytes()
                .chain([0])
                .chain(name.bytes())
                .chain(salt.to_le_bytes())
                .fold(0xcbf29ce484222325u64, hash_byte);
            let alias = format!("{prefix}_{hash:016x}");
            if self.specs.get(&alias).is_none_or(same_tool) {
                return alias;
            }
        }
        unreachable!()
    }
    fn add(&mut self, tool: &Value, namespace: &str) -> Result<()> {
        let name = text(tool, "name");
        match text(tool, "type") {
            "namespace" => {
                for t in items(&tool["tools"]) {
                    self.add(&t, name)?;
                }
                return Ok(());
            }
            "function" | "custom" | "tool_search" => {}
            _ => {
                return Err(format!(
                    "当前转换协议不支持内置工具 {}；请在客户端关闭该工具，或选择明确支持此工具的 Responses 服务",
                    text(tool, "type")
                ))
            }
        }
        let original = if name.is_empty() && tool["type"] == "tool_search" {
            "tool_search"
        } else {
            name
        };
        if original.is_empty() {
            return Err("工具缺少名称".into());
        }
        let flat = self.name(original, namespace);
        if self.specs.contains_key(&flat) {
            return Ok(());
        }
        let mut parameters = tool["parameters"].clone();
        if parameters.is_null() {
            parameters = json!({"type":"object","properties":{}});
        }
        normalize_converted_tool_schema(&mut parameters, true);
        let mut function =
            json!({"name":flat,"description":text(tool,"description"),"parameters":parameters});
        if tool["type"] == "custom" {
            function["description"] = json!(format!(
                "{}\nPass the original free-form input as the JSON string field named input.\nOriginal tool definition: {}",
                text(tool, "description"),
                tool
            ));
            function["parameters"] = json!({"type":"object","properties":{"input":{"type":"string"}},"required":["input"]});
        }
        if tool["type"] == "tool_search" && tool.get("parameters").is_none() {
            function["parameters"] = json!({"type":"object","properties":{"query":{"type":"string"},"limit":{"type":"integer"}},"required":["query"]});
        }
        if let Some(strict) = tool.get("strict") {
            function["strict"] = strict.clone();
        }
        self.specs.insert(
            flat.clone(),
            json!({"type":tool["type"],"name":original,"namespace":namespace}),
        );
        self.tools
            .push(json!({"type":"function","function":function}));
        Ok(())
    }
    fn from_body(body: &Value) -> Result<Self> {
        let mut c = Self::default();
        for tool in items(&body["tools"]) {
            c.add_available(&tool, "")?;
        }
        let input = items(&body["input"]);
        for item in input
            .iter()
            .filter(|item| item["type"] == "additional_tools")
        {
            for tool in items(&item["tools"]) {
                c.add_available(&tool, "")?;
            }
        }
        let search = c.specs.values().any(|spec| spec["type"] == "tool_search");
        let mut searches = BTreeSet::new();
        for item in &input {
            let id = text(item, "call_id");
            if !search || id.is_empty() || item["execution"] == "server" {
                continue;
            }
            if item["type"] == "tool_search_call" {
                searches.insert(id);
            } else if item["type"] == "tool_search_output" && searches.remove(id) {
                for tool in items(&item["tools"]) {
                    c.add(&tool, "")?;
                }
            }
        }
        Ok(c)
    }
    fn add_available(&mut self, tool: &Value, namespace: &str) -> Result<()> {
        if tool["defer_loading"] == true {
            return Ok(());
        }
        if tool["type"] == "namespace" {
            for child in items(&tool["tools"]) {
                self.add_available(&child, text(tool, "name"))?;
            }
            return Ok(());
        }
        if tool["type"] == "tool_search" && tool["execution"] != "client" {
            return Err("当前转换协议只支持由客户端执行的工具搜索".into());
        }
        self.add(tool, namespace)
    }
}

// Walk schema positions only. Property names, enum values and examples are
// data, even when they happen to look like JSON Schema keywords.
fn normalize_converted_tool_schema(schema: &mut Value, root: bool) {
    let Some(fields) = schema.as_object_mut() else {
        return;
    };
    // The translated call returns normal JSON arguments. A provider must
    // not try to seal arguments with Codex's private schema annotation.
    if fields.get("encrypted").is_some_and(Value::is_boolean) {
        fields.remove("encrypted");
    }
    if (root || fields.contains_key("properties") || fields.contains_key("required"))
        && fields.get("type").is_none_or(Value::is_null)
        && !["$ref", "const", "enum", "oneOf", "anyOf", "allOf"]
            .iter()
            .any(|key| fields.contains_key(*key))
    {
        fields.insert("type".into(), json!("object"));
    }
    for key in [
        "properties",
        "patternProperties",
        "$defs",
        "definitions",
        "dependentSchemas",
    ] {
        if let Some(children) = fields.get_mut(key).and_then(Value::as_object_mut) {
            for child in children.values_mut() {
                normalize_converted_tool_schema(child, false);
            }
        }
    }
    for key in [
        "items",
        "additionalProperties",
        "contains",
        "not",
        "if",
        "then",
        "else",
        "oneOf",
        "anyOf",
        "allOf",
        "prefixItems",
    ] {
        match fields.get_mut(key) {
            Some(Value::Array(children)) => {
                for child in children {
                    normalize_converted_tool_schema(child, false);
                }
            }
            Some(child) => normalize_converted_tool_schema(child, false),
            None => {}
        }
    }
}

// Grok's CLI backend uses Responses with flat function tools. Reuse the same
// reversible mapping as Chat conversion so Codex custom/namespace tools survive.
pub(super) fn grok_request(body: &mut Value) -> Result<ToolContext> {
    let mut context = ToolContext::default();
    let mut builtins = vec![];
    for tool in items(&body["tools"]) {
        match text(&tool, "type") {
            "function" | "custom" | "namespace" => context.add(&tool, "")?,
            "web_search" | "x_search" | "image_generation" | "collections_search"
            | "file_search" | "code_execution" | "code_interpreter" | "mcp" | "shell"
            | "tool_search" => builtins.push(tool),
            other => return Err(format!("Grok 订阅暂不支持该工具类型：{other}")),
        }
    }
    for item in items(&body["input"]) {
        if item["type"] == "additional_tools" {
            for tool in items(&item["tools"]) {
                context.add(&tool, "")?;
            }
        }
    }
    if !body["tools"].is_null() || !context.tools.is_empty() {
        let mut tools: Vec<_> = context
            .tools
            .iter()
            .map(|t| {
                let mut f = t["function"].clone();
                f["type"] = json!("function");
                f
            })
            .collect();
        tools.extend(builtins);
        body["tools"] = json!(tools);
    }
    if let Some(input) = body["input"].as_array_mut() {
        input.retain(|item| item["type"] != "additional_tools");
        for item in input {
            if item["type"] == "function_call" || item["type"] == "custom_tool_call" {
                let name = context.name(text(item, "name"), text(item, "namespace"));
                if item["type"] == "custom_tool_call" {
                    item["arguments"] = json!(json!({"input":item["input"]}).to_string());
                    item["type"] = json!("function_call");
                    item.as_object_mut().unwrap().remove("input");
                }
                item["name"] = json!(name);
                item.as_object_mut().unwrap().remove("namespace");
            } else if item["type"] == "custom_tool_call_output" {
                item["type"] = json!("function_call_output");
            }
            if item["type"] == "reasoning" && item["content"].is_null() {
                item.as_object_mut().unwrap().remove("content");
            }
        }
    }
    if body["tool_choice"].is_object()
        && ["function", "custom"].contains(&text(&body["tool_choice"], "type"))
    {
        let choice = &body["tool_choice"];
        body["tool_choice"] = json!({"type":"function","name":context.name(text(choice,"name"),text(choice,"namespace"))});
    }
    Ok(context)
}
pub(super) fn grok_response(value: &mut Value, context: &ToolContext) {
    if let Some(output) = value["output"].as_array_mut() {
        for item in output {
            if item["type"] != "function_call" {
                continue;
            }
            if let Some(spec) = context.specs.get(text(item, "name")) {
                item["name"] = spec["name"].clone();
                if let Some(namespace) = spec["namespace"].as_str().filter(|s| !s.is_empty()) {
                    item["namespace"] = json!(namespace);
                }
                if spec["type"] == "custom" {
                    let arguments = serde_json::from_str::<Value>(text(item, "arguments")).ok();
                    item["type"] = json!("custom_tool_call");
                    item["input"] = arguments
                        .as_ref()
                        .and_then(|a| a.get("input"))
                        .cloned()
                        .unwrap_or_else(|| item["arguments"].clone());
                    item.as_object_mut().unwrap().remove("arguments");
                }
            }
        }
    }
}

// Codex's client tool search through a third-party Responses service. Many
// services reject `tool_search`, its history items, or deferred tools. Send
// the search as an ordinary function, its history as function results, and
// only the tools already found. Restore the model's call before Codex sees it.
// Same contract as Magpie's searchAsFunction/searchTidy.
pub(super) fn search_as_function(body: &mut Value) -> bool {
    let mut search = false;
    let mut tools = vec![];
    let offered = items(&body["tools"]);
    let count = offered.len();
    for tool in offered {
        if tool["type"] == "tool_search" && tool["execution"] != "server" {
            let parameters = tool.get("parameters").cloned().unwrap_or_else(|| {
                json!({"type":"object","properties":{"query":{"type":"string"},"limit":{"type":"integer"}},"required":["query"]})
            });
            tools.push(json!({"type":"function","name":"tool_search","description":tool["description"],"parameters":parameters}));
            search = true;
        } else if let Some(tool) = loaded_tool(tool, false) {
            tools.push(tool);
        }
    }
    if let Some(input) = body["input"].as_array_mut() {
        for item in input.iter_mut() {
            if item["execution"] == "server" {
                continue;
            }
            if item["type"] == "tool_search_call" {
                *item = json!({"type":"function_call","call_id":item["call_id"],"name":"tool_search","arguments":item["arguments"].to_string()});
            } else if item["type"] == "tool_search_output" {
                let mut names = vec![];
                for tool in items(&item["tools"]) {
                    let Some(tool) = loaded_tool(tool, true) else {
                        continue;
                    };
                    if tool["type"] == "namespace" {
                        let children = items(&tool["tools"])
                            .iter()
                            .map(|t| text(t, "name").to_owned())
                            .collect::<Vec<_>>();
                        names.push(format!("{}: {}", text(&tool, "name"), children.join(", ")));
                    } else {
                        names.push(text(&tool, "name").to_owned());
                    }
                    if search {
                        merge_tool(&mut tools, tool);
                    }
                }
                let output = if names.is_empty() {
                    "No tools matched the search.".to_owned()
                } else {
                    format!(
                        "These tools are now available to call: {}",
                        names.join("; ")
                    )
                };
                *item = json!({"type":"function_call_output","call_id":item["call_id"],"output":output});
            }
        }
    }
    if search || count != tools.len() {
        body["tools"] = json!(tools);
    }
    if body["tool_choice"]["type"] == "tool_search" {
        body["tool_choice"] = json!({"type":"function","name":"tool_search"});
    }
    search
}

// A deferred tool is offered only after a search returned it.
fn loaded_tool(mut tool: Value, found: bool) -> Option<Value> {
    if tool["defer_loading"] == true && !found {
        return None;
    }
    if let Some(fields) = tool.as_object_mut() {
        fields.remove("defer_loading");
    }
    if tool["type"] == "namespace" {
        let children = items(&tool["tools"])
            .into_iter()
            .filter_map(|child| loaded_tool(child, found))
            .collect::<Vec<_>>();
        if children.is_empty() {
            return None;
        }
        tool["tools"] = json!(children);
    }
    Some(tool)
}

fn merge_tool(tools: &mut Vec<Value>, tool: Value) {
    let key = |t: &Value| (text(t, "type").to_owned(), text(t, "name").to_owned());
    let Some(old) = tools.iter_mut().find(|old| key(old) == key(&tool)) else {
        tools.push(tool);
        return;
    };
    if tool["type"] != "namespace" {
        return;
    }
    let mut children = items(&old["tools"]);
    for child in items(&tool["tools"]) {
        if !children.iter().any(|c| c["name"] == child["name"]) {
            children.push(child);
        }
    }
    old["tools"] = json!(children);
}

// Restore `tool_search` function calls in one Responses event or response.
pub(super) fn restore_search_calls(value: &mut Value) -> bool {
    let mut changed = false;
    if let Some(item) = value.get_mut("item") {
        changed |= search_call(item);
    }
    for path in ["/response/output", "/output"] {
        for item in value
            .pointer_mut(path)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            changed |= search_call(item);
        }
    }
    changed
}

fn search_call(item: &mut Value) -> bool {
    if item["type"] != "function_call"
        || item["name"] != "tool_search"
        || !text(item, "namespace").is_empty()
    {
        return false;
    }
    let arguments = serde_json::from_str::<Value>(text(item, "arguments"))
        .ok()
        .filter(Value::is_object)
        .unwrap_or(json!({}));
    let fields = item.as_object_mut().unwrap();
    fields.remove("name");
    fields.remove("namespace");
    fields.insert("type".into(), json!("tool_search_call"));
    fields.insert("execution".into(), json!("client"));
    fields.insert("arguments".into(), arguments);
    true
}

// Rewrites complete SSE lines, or a whole JSON response at the end.
pub(super) struct SearchTidy {
    sse: bool,
    buffer: Vec<u8>,
}
impl SearchTidy {
    pub(super) fn new(sse: bool) -> Self {
        Self {
            sse,
            buffer: vec![],
        }
    }
    pub(super) fn write(&mut self, chunk: &[u8]) -> Vec<u8> {
        self.buffer.extend_from_slice(chunk);
        // Some relays stream SSE without the event-stream content type.
        self.sse |= is_sse_body(&self.buffer);
        if !self.sse {
            return vec![];
        }
        let Some(end) = self.buffer.iter().rposition(|b| *b == b'\n') else {
            return vec![];
        };
        let rest = self.buffer.split_off(end + 1);
        let lines = std::mem::replace(&mut self.buffer, rest);
        search_lines(&lines)
    }
    pub(super) fn finish(&mut self) -> Vec<u8> {
        let rest = std::mem::take(&mut self.buffer);
        if self.sse {
            return search_lines(&rest);
        }
        let Ok(mut value) = serde_json::from_slice::<Value>(&rest) else {
            return rest;
        };
        if restore_search_calls(&mut value) {
            value.to_string().into_bytes()
        } else {
            rest
        }
    }
}

fn search_lines(bytes: &[u8]) -> Vec<u8> {
    if !bytes.windows(13).any(|w| w == b"\"tool_search\"") {
        return bytes.to_vec();
    }
    let mut out = vec![];
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        let body = line.trim_ascii_end();
        let ending = &line[body.len()..];
        let restored = body
            .strip_prefix(b"data:")
            .and_then(|data| serde_json::from_slice::<Value>(data).ok())
            .and_then(|mut event| restore_search_calls(&mut event).then_some(event));
        match restored {
            Some(event) => {
                out.extend_from_slice(b"data: ");
                out.extend_from_slice(event.to_string().as_bytes());
                out.extend_from_slice(ending);
            }
            None => out.extend_from_slice(line),
        }
    }
    out
}

pub(super) fn responses_chat(body: &Value) -> Result<(Value, ToolContext)> {
    responses_chat_inner(body, false)
}
pub(super) fn responses_chat_history(body: &Value) -> Result<(Value, ToolContext)> {
    responses_chat_inner(body, true)
}

/// Replay only complete exchanges as protocol tool messages. Keep damaged
/// calls and stray results as visible history, without making up executions.
pub(super) fn repair_tool_history(messages: &mut Vec<Value>) {
    let mut source = std::mem::take(messages);
    let mut results = BTreeMap::<String, Vec<usize>>::new();
    for (index, message) in source.iter().enumerate() {
        if message["role"] == "tool" {
            results
                .entry(text(message, "tool_call_id").into())
                .or_default()
                .push(index);
        }
    }
    let mut seen = BTreeSet::new();
    for index in 0..source.len() {
        let mut message = source[index].take();
        match text(&message, "role") {
            "tool" => {
                messages.push(json!({"role":"user","content":format!(
                    "Historical tool result for {}:\n{}", text(&message,"tool_call_id"), string(&message["content"])
                )}));
            }
            "assistant" => {
                let mut complete = vec![];
                let mut follow = vec![];
                let mut interrupted = vec![];
                if let Some(calls) = message.as_object_mut().and_then(|m| m.remove("tool_calls")) {
                    for call in items(&calls) {
                        let id = text(&call, "id");
                        let result = results
                            .get(id)
                            .and_then(|indices| indices.iter().find(|&&i| i > index));
                        if let Some(&result) = result.filter(|_| {
                            !id.is_empty()
                                && !text(&call["function"], "name").is_empty()
                                && serde_json::from_str::<Value>(text(
                                    &call["function"],
                                    "arguments",
                                ))
                                .is_ok_and(|args| args.is_object())
                                && seen.insert(id.to_owned())
                        }) {
                            complete.push(call);
                            follow.push(result);
                        } else {
                            interrupted.push(format!(
                                "Historical tool call without a complete exchange: {call}"
                            ));
                        }
                    }
                }
                let visible = message["content"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty())
                    || message["content"].as_array().is_some_and(|parts| {
                        parts
                            .iter()
                            .any(|p| p["type"] != "text" || !text(p, "text").trim().is_empty())
                    });
                if !complete.is_empty() {
                    message["tool_calls"] = json!(complete);
                    messages.push(message);
                    follow.sort_unstable();
                    messages.extend(follow.into_iter().map(|i| source[i].take()));
                } else if visible {
                    messages.push(message);
                }
                if !interrupted.is_empty() {
                    messages.push(json!({"role":"assistant","content":interrupted.join("\n")}));
                }
            }
            "" if message.is_null() => {}
            _ => messages.push(message),
        }
    }
}

pub(super) fn prepare_chat_request(body: &mut Value) {
    if let Some(messages) = body["messages"].as_array_mut() {
        repair_tool_history(messages);
        for message in messages {
            for part in message
                .get_mut("content")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if part["type"] == "image_url" && part["image_url"]["detail"] == "original" {
                    part["image_url"]["detail"] = json!("auto");
                }
            }
        }
    }
    for tool in body
        .get_mut("tools")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let parameters = &mut tool["function"]["parameters"];
        *parameters = plain_tool_schema(parameters.take());
    }
}

/// Codex Desktop can inject user context in an output carrier with no call ID.
/// Standard Responses endpoints require an ID on actual tool results.
pub(super) fn restore_unpaired_responses_context(body: &mut Value) {
    for item in body
        .get_mut("input")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if !matches!(
            text(item, "type"),
            "function_call_output" | "custom_tool_call_output"
        ) || !text(item, "call_id").is_empty()
        {
            continue;
        }
        let mut content = item["output"].take();
        if let Some(parts) = content.as_array_mut() {
            for part in parts {
                if matches!(text(part, "type"), "text" | "output_text") {
                    part["type"] = json!("input_text");
                }
            }
        } else if !content.is_string() {
            content = json!(content.to_string());
        }
        *item = json!({"type":"message","role":"user","content":content});
    }
}

fn responses_chat_inner(body: &Value, history_ids: bool) -> Result<(Value, ToolContext)> {
    let context = ToolContext::from_body(body)?;
    let mut messages = vec![];
    let mut systems = vec![];
    let instructions = parts_text(&body["instructions"]);
    if !instructions.is_empty() {
        systems.push(instructions);
    }
    let mut pending = vec![];
    let mut thought = String::new();
    // Tool images follow the whole group of tool results as one user message.
    // Chat, Messages and Gemini all require every result of a parallel call
    // group to come before any other user content.
    let mut tool_images: Vec<Value> = vec![];
    for item in items(&body["input"]) {
        let kind = text(&item, "type");
        let answers_call = matches!(
            kind,
            "function_call_output" | "custom_tool_call_output" | "tool_search_output"
        ) && !text(&item, "call_id").is_empty();
        if !answers_call && !tool_images.is_empty() {
            messages.push(json!({"role":"user","content":std::mem::take(&mut tool_images)}));
        }
        match kind {
            "additional_tools" => continue,
            "function_call" | "custom_tool_call" | "tool_search_call" => {
                let name = if item["type"] == "tool_search_call" {
                    context
                        .specs
                        .iter()
                        .find(|(_, spec)| spec["type"] == "tool_search")
                        .map(|(name, _)| name.clone())
                        .unwrap_or_else(|| "tool_search".into())
                } else {
                    context.name(text(&item, "name"), text(&item, "namespace"))
                };
                let arguments = if item["type"] == "custom_tool_call" {
                    json!({"input":item["input"]}).to_string()
                } else {
                    string(&item["arguments"])
                };
                pending.push(json!({"id":item["call_id"],"type":"function","function":{"name":name,"arguments":arguments}}));
                continue;
            }
            "reasoning" => {
                let visible = parts_text(&item["content"]);
                thought.push_str(if visible.is_empty() { "" } else { &visible });
                if visible.is_empty() {
                    thought.push_str(&parts_text(&item["summary"]));
                }
                continue;
            }
            _ => {}
        }
        if !pending.is_empty() {
            let mut message = json!({"role":"assistant","content":null,"tool_calls":std::mem::take(&mut pending)});
            if !thought.is_empty() {
                message["reasoning_content"] = json!(std::mem::take(&mut thought));
            }
            messages.push(message);
        }
        if !answers_call
            && matches!(
                kind,
                "function_call_output" | "custom_tool_call_output" | "tool_search_output"
            )
        {
            // An app-injected output (for example a delegated chat message)
            // answers no call. Keep its text as user context instead of an
            // unpaired tool result with a null id.
            let output = &item["output"];
            let content = if output.is_string() {
                string(output)
            } else {
                parts_text(output)
            };
            if !content.trim().is_empty() {
                messages.push(json!({"role":"user","content":content}));
            }
            continue;
        }
        match text(&item, "type") {
            "tool_search_output" => {
                messages.push(json!({"role":"tool","tool_call_id":item["call_id"],"content":json!({"tools":item["tools"]}).to_string()}));
            }
            "function_call_output" | "custom_tool_call_output" => {
                if item["output"].is_array() {
                    let mut text_parts = vec![];
                    let mut images = vec![];
                    for part in items(&item["output"]) {
                        match text(&part, "type") {
                            "input_text" | "output_text" | "text" => {
                                text_parts.push(text(&part, "text").to_string())
                            }
                            "input_image" => images.push(
                                json!({"type":"image_url","image_url":{"url":part["image_url"],"detail":part.get("detail").cloned().unwrap_or(json!("auto"))}}),
                            ),
                            // Official encrypted MCP output is unreadable elsewhere.
                            "encrypted_content" => {}
                            _ => {
                                return Err(
                                    "工具结果包含当前协议无法转换的内容，原输入已保留".into()
                                )
                            }
                        }
                    }
                    let mut content = text_parts.join("\n");
                    if content.is_empty() && !images.is_empty() {
                        content =
                            "[The tool returned an image; it follows after the tool results.]"
                                .into();
                    }
                    messages.push(
                        json!({"role":"tool","tool_call_id":item["call_id"],"content":content}),
                    );
                    if !images.is_empty() {
                        tool_images.push(json!({"type":"text","text":format!("Image output of tool call {}:",text(&item,"call_id"))}));
                        tool_images.extend(images);
                    }
                } else {
                    messages.push(json!({"role":"tool","tool_call_id":item["call_id"],"content":string(&item["output"])}));
                }
            }
            "compaction" => {
                use base64::Engine;
                let encoded = text(&item, "encrypted_content");
                let summary = encoded
                    .strip_prefix("xwxc1:")
                    .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok())
                    .and_then(|b| String::from_utf8(b).ok())
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("当前上游无法解密其他 Provider 的 compaction，请恢复完整上下文后继续")?;
                messages.push(json!({"role":"user","content":format!("Continue from this context checkpoint without repeating completed work:\n{summary}")}));
            }
            _ => {
                let role = match text(&item, "role") {
                    "developer" | "system" => "system",
                    "assistant" => "assistant",
                    _ => "user",
                };
                if role == "system" {
                    systems.push(parts_text(&item["content"]));
                    continue;
                }
                let content = if item["content"].is_string() {
                    item["content"].clone()
                } else {
                    let mut content = vec![];
                    for p in items(&item["content"]) {
                        match text(&p,"type") {
                        "input_text"|"output_text"|"text"=>content.push(json!({"type":"text","text":p["text"]})),
                        "input_image"=>content.push(json!({"type":"image_url","image_url":{"url":p["image_url"],"detail":p.get("detail").cloned().unwrap_or(json!("auto"))}})),
                        // Codex agent messages may carry an official encrypted
                        // payload. Other providers cannot read it; keep the text.
                        "encrypted_content"=>{},
                        "input_file"=>return Err("所选 Chat 协议尚未支持文件输入，未删除原输入".into()),
                        _=>return Err(format!("当前转换尚未支持 {} 内容，原输入已保留",text(&p,"type"))),
                    }
                    }
                    json!(content)
                };
                if content.as_array().is_some_and(|parts| parts.is_empty()) {
                    continue;
                }
                messages.push(json!({"role":role,"content":content}));
                if history_ids && role == "assistant" && !text(&item, "id").is_empty() {
                    messages.last_mut().unwrap()["_xwx_item_id"] = item["id"].clone();
                }
                if role == "assistant" && !thought.is_empty() {
                    messages.last_mut().unwrap()["reasoning_content"] =
                        json!(std::mem::take(&mut thought));
                }
            }
        }
    }
    if !pending.is_empty() {
        let mut message = json!({"role":"assistant","content":null,"tool_calls":pending});
        if !thought.is_empty() {
            message["reasoning_content"] = json!(thought);
        }
        messages.push(message);
    }
    if !tool_images.is_empty() {
        messages.push(json!({"role":"user","content":tool_images}));
    }
    if !systems.is_empty() {
        messages.insert(0, json!({"role":"system","content":systems.join("\n\n")}));
    }
    let mut out = json!({"model":body["model"],"messages":messages});
    if let Some(limit) = body.get("max_output_tokens") {
        out["max_tokens"] = limit.clone();
    }
    for key in [
        "temperature",
        "top_p",
        "stream",
        "max_tokens",
        "max_completion_tokens",
        "frequency_penalty",
        "logit_bias",
        "logprobs",
        "metadata",
        "n",
        "parallel_tool_calls",
        "presence_penalty",
        "response_format",
        "seed",
        "service_tier",
        "stop",
        "stream_options",
        "top_logprobs",
        "user",
    ] {
        if let Some(v) = body.get(key) {
            out[key] = v.clone();
        }
    }
    if let Some(effort) = body["reasoning"].get("effort") {
        out["reasoning_effort"] = effort.clone();
    }
    if !context.tools.is_empty() {
        out["tools"] = json!(context.tools);
        if let Some(choice) = body.get("tool_choice") {
            out["tool_choice"] = if choice.is_string() {
                choice.clone()
            } else {
                json!({"type":"function","function":{"name":context.name(text(choice,"name"),text(choice,"namespace"))}})
            };
        }
    } else {
        out.as_object_mut().unwrap().remove("parallel_tool_calls");
    }
    if out["stream"] == true {
        if !out["stream_options"].is_object() {
            out["stream_options"] = json!({});
        }
        out["stream_options"]["include_usage"] = json!(true);
    }
    Ok((out, context))
}

pub(super) fn messages_responses(body: &Value) -> Result<Value> {
    let mut input = vec![];
    for message in items(&body["messages"]) {
        let role = text(&message, "role");
        let mut content = vec![];
        if let Some(s) = message["content"].as_str() {
            input.push(json!({"type":"message","role":role,"content":[{"type":if role=="assistant"{"output_text"}else{"input_text"},"text":s}]}));
            continue;
        }
        for block in items(&message["content"]) {
            match text(&block,"type") {
                "text"=>content.push(json!({"type":if role=="assistant"{"output_text"}else{"input_text"},"text":block["text"]})),
                "image"=>{let source=&block["source"];let url=if source["type"]=="base64"{format!("data:{};base64,{}",text(source,"media_type"),text(source,"data"))}else{text(source,"url").into()};content.push(json!({"type":"input_image","image_url":url}));},
                "tool_use"=>{if !content.is_empty(){input.push(json!({"type":"message","role":role,"content":std::mem::take(&mut content)}));}input.push(json!({"type":"function_call","call_id":block["id"],"name":block["name"],"arguments":block["input"].to_string()}));},
                "tool_result"=>{
                    if !content.is_empty(){input.push(json!({"type":"message","role":role,"content":std::mem::take(&mut content)}));}
                    let output=if block["content"].is_string(){json!(if block["is_error"]==true{format!("Error: {}",text(&block,"content"))}else{string(&block["content"])})}else{
                        let mut output=vec![];
                        if block["is_error"]==true { output.push(json!({"type":"input_text","text":"Error:"})); }
                        for part in items(&block["content"]) {match text(&part,"type") {
                            "text"=>output.push(json!({"type":"input_text","text":part["text"]})),
                            "image"=>{let source=&part["source"];let url=if source["type"]=="base64"{format!("data:{};base64,{}",text(source,"media_type"),text(source,"data"))}else{text(source,"url").into()};output.push(json!({"type":"input_image","image_url":url}));},
                            _=>return Err("工具结果包含当前协议无法转换的内容，原输入已保留".into()),
                        }}json!(output)
                    };
                    input.push(json!({"type":"function_call_output","call_id":block["tool_use_id"],"output":output}));
                },
                "thinking"=>input.push(json!({"type":"reasoning","content":[{"type":"reasoning_text","text":block["thinking"]}],"summary":[]})),
                "redacted_thinking"=>{},
                _=>return Err(format!("当前转换尚未支持 Messages {} 内容，原请求已保留",text(&block,"type"))),
            }
        }
        if !content.is_empty() {
            input.push(json!({"type":"message","role":role,"content":content}));
        }
    }
    let mut out = json!({"model":body["model"],"input":input,"instructions":parts_text(&body["system"]),"max_output_tokens":body["max_tokens"],"stream":body["stream"]==true});
    let effort = if body["thinking"]["type"] == "disabled" {
        Some("none")
    } else if let Some(effort) = body["output_config"]["effort"].as_str() {
        Some(effort)
    } else if body["thinking"]["type"] == "adaptive" {
        Some("medium")
    } else if body["thinking"]["type"] == "enabled" {
        Some(
            match body["thinking"]["budget_tokens"].as_u64().unwrap_or(0) {
                0..=4096 => "low",
                4097..=16384 => "medium",
                _ => "high",
            },
        )
    } else {
        None
    };
    if let Some(effort) = effort {
        out["reasoning"] = json!({"effort":effort});
    }
    let tools:Vec<_>=items(&body["tools"]).iter().map(|t|json!({"type":"function","name":t["name"],"description":t["description"],"parameters":t["input_schema"]})).collect();
    if !tools.is_empty() {
        out["tools"] = json!(tools);
    }
    if let Some(choice) = body.get("tool_choice") {
        out["tool_choice"] = match text(choice, "type") {
            "any" => json!("required"),
            "tool" => json!({"type":"function","name":choice["name"]}),
            "none" => json!("none"),
            _ => json!("auto"),
        };
        if text(choice, "type") != "none" {
            if let Some(disabled) = choice["disable_parallel_tool_use"].as_bool() {
                out["parallel_tool_calls"] = json!(!disabled);
            }
        }
    }
    for key in ["temperature", "top_p"] {
        if let Some(v) = body.get(key) {
            out[key] = v.clone();
        }
    }
    if let Some(v) = body.get("stop_sequences") {
        out["stop"] = v.clone();
    }
    Ok(out)
}

// Strict Chat and Messages endpoints reject composed tool schemas at the root. Project the branches to
// a flat object without changing the tool name or its argument wire format.
fn plain_tool_schema(mut schema: Value) -> Value {
    for (key, alternative) in [("allOf", false), ("anyOf", true), ("oneOf", true)] {
        let Some(branches) = schema.as_object_mut().and_then(|s| s.remove(key)) else {
            continue;
        };
        schema["type"] = json!("object");
        let branches: Vec<_> = branches
            .as_array()
            .into_iter()
            .flatten()
            .filter(|branch| {
                branch.is_object()
                    && branch["type"].as_str().is_none_or(|kind| kind == "object")
                    && branch["type"]
                        .as_array()
                        .is_none_or(|types| types.contains(&json!("object")))
            })
            .map(|branch| plain_tool_schema(branch.clone()))
            .collect();
        let mut fields = BTreeMap::<String, Vec<Value>>::new();
        let mut required = vec![];
        let mut choices = vec![];
        for (index, branch) in branches.iter().enumerate() {
            let mut allowed = vec![];
            if let Some(properties) = branch["properties"].as_object() {
                for (name, property) in properties {
                    allowed.push(name.as_str());
                    let variants = fields.entry(name.clone()).or_default();
                    if !variants.contains(property) {
                        variants.push(property.clone());
                    }
                }
            }
            let names = branch["required"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            if alternative && index > 0 {
                required.retain(|name| names.contains(name));
            } else {
                required.extend(
                    names
                        .iter()
                        .filter(|name| !required.contains(name))
                        .cloned()
                        .collect::<Vec<_>>(),
                );
            }
            if alternative {
                choices.push(format!(
                    "fields [{}], required {}",
                    allowed.join(", "),
                    json!(names)
                ));
            }
        }
        if !fields.is_empty() {
            if !schema["properties"].is_object() {
                schema["properties"] = json!({});
            }
            for (name, mut variants) in fields {
                let constraint = if variants.len() == 1 {
                    variants.pop().unwrap()
                } else {
                    json!({ if alternative { "anyOf" } else { "allOf" }: variants })
                };
                let existing = &mut schema["properties"][name];
                if existing.is_null() {
                    *existing = constraint;
                } else if *existing != constraint {
                    *existing = json!({"allOf": [existing, constraint]});
                }
            }
        }
        if !required.is_empty() {
            let existing = schema["required"].as_array().cloned().unwrap_or_default();
            required.retain(|name| !existing.contains(name));
            schema["required"] = json!([existing, required].concat());
        }
        if alternative && choices.len() > 1 {
            let description = text(&schema, "description");
            schema["description"] = json!(format!(
                "{description}\nChoose an argument shape ({key}): {}.",
                choices.join("; ")
            ));
        }
        if alternative
            && schema.get("additionalProperties").is_none()
            && !branches.is_empty()
            && branches
                .iter()
                .all(|branch| branch["additionalProperties"] == false)
        {
            schema["additionalProperties"] = json!(false);
        }
    }
    schema
}

pub(super) fn responses_messages(
    body: &Value,
    model_output_limit: Option<u64>,
) -> Result<(Value, ToolContext)> {
    let mut portable = body.clone();
    let mut searches = vec![];
    let mut client_tools = vec![];
    for tool in items(&body["tools"]) {
        if matches!(
            text(&tool, "type"),
            "web_search" | "web_search_preview" | "web_search_preview_2025_03_11"
        ) {
            if tool["external_web_access"] == false {
                return Err("Anthropic 原生搜索无法执行仅缓存搜索，请允许联网搜索后重试".into());
            }
            let mut native = json!({"type":"web_search_20250305","name":"web_search"});
            if let Some(domains) = tool["filters"].get("allowed_domains") {
                native["allowed_domains"] = domains.clone();
            }
            if let Some(location) = tool.get("user_location").filter(|v| v.is_object()) {
                let mut location = location.clone();
                location.as_object_mut().unwrap().remove("type");
                location["type"] = json!("approximate");
                native["user_location"] = location;
            }
            searches.push(native);
        } else {
            client_tools.push(tool);
        }
    }
    portable["tools"] = json!(client_tools);
    // A server search has no client tool output. Retain its visible action and
    // sources as assistant context when crossing protocols or continuing.
    portable["input"] = json!(items(&body["input"]).into_iter().map(|item| {
        if item["type"] == "web_search_call" {
            json!({"role":"assistant","content":format!("[Completed web search] {}", item["action"])})
        } else { item }
    }).collect::<Vec<_>>());
    let search_choice = matches!(
        text(&body["tool_choice"], "type"),
        "web_search" | "web_search_preview"
    );
    if search_choice {
        portable.as_object_mut().unwrap().remove("tool_choice");
    }
    let (mut chat, context) = responses_chat(&portable)?;
    if let Some(messages) = chat["messages"].as_array_mut() {
        repair_tool_history(messages);
    }
    let mut messages = vec![];
    let mut system = vec![];
    for message in items(&chat["messages"]) {
        let role = text(&message, "role");
        if role == "system" {
            system.push(parts_text(&message["content"]));
            continue;
        }
        let mut content = vec![];
        if role == "tool" {
            content.push(json!({"type":"tool_result","tool_use_id":message["tool_call_id"],"content":message["content"]}));
        } else {
            if let Some(s) = message["content"].as_str() {
                if !s.is_empty() {
                    content.push(json!({"type":"text","text":s}));
                }
            } else {
                for p in items(&message["content"]) {
                    if p["type"] == "text" {
                        content.push(p);
                    } else if p["type"] == "image_url" {
                        let url = text(&p["image_url"], "url");
                        let source = if url.starts_with("data:") {
                            let (kind, data) = url
                                .trim_start_matches("data:")
                                .split_once(";base64,")
                                .ok_or("无效图像格式")?;
                            json!({"type":"base64","media_type":kind,"data":data})
                        } else {
                            json!({"type":"url","url":url})
                        };
                        content.push(json!({"type":"image","source":source}));
                    }
                }
            }
            for call in items(&message["tool_calls"]) {
                let arguments = serde_json::from_str::<Value>(text(&call["function"], "arguments"))
                    .map_err(err)?;
                content.push(json!({"type":"tool_use","id":call["id"],"name":call["function"]["name"],"input":arguments}));
            }
        }
        if !content.is_empty() {
            let role = if role == "assistant" {
                "assistant"
            } else {
                "user"
            };
            if let Some(last) = messages
                .last_mut()
                .filter(|m: &&mut Value| m["role"] == role)
            {
                last["content"].as_array_mut().unwrap().extend(content);
            } else {
                messages.push(json!({"role":role,"content":content}));
            }
        }
    }
    if messages.first().is_some_and(|m| m["role"] != "user") {
        messages.insert(
            0,
            json!({"role":"user","content":[{"type":"text","text":"[Conversation resumed]"}]}),
        );
    }
    let mut out = json!({"model":body["model"],"messages":messages,"max_tokens":body["max_output_tokens"].as_u64().filter(|n|*n>0).unwrap_or_else(||model_output_limit.filter(|n|*n>0).unwrap_or(16384)),"stream":body["stream"]==true});
    if !system.is_empty() {
        out["system"] = json!(system.join("\n\n"));
    }
    let mut tools: Vec<_> = context
        .tools
        .iter()
        .map(|t| {
            let function = &t["function"];
            json!({
                "name": function["name"],
                "description": function["description"],
                "input_schema": plain_tool_schema(function["parameters"].clone())
            })
        })
        .collect();
    tools.extend(searches);
    if !tools.is_empty() {
        out["tools"] = json!(tools);
        if let Some(parallel) = body["parallel_tool_calls"].as_bool() {
            out["tool_choice"] = json!({"type":"auto","disable_parallel_tool_use":!parallel});
        }
        if let Some(choice) = chat.get("tool_choice") {
            let mut choice = match choice.as_str() {
                Some("required") => json!({"type":"any"}),
                Some("none") => json!({"type":"none"}),
                Some(_) => json!({"type":"auto"}),
                _ => json!({"type":"tool","name":choice["function"]["name"]}),
            };
            if choice["type"] != "none" {
                if let Some(parallel) = body["parallel_tool_calls"].as_bool() {
                    choice["disable_parallel_tool_use"] = json!(!parallel);
                }
            }
            out["tool_choice"] = choice;
        }
        if search_choice {
            out["tool_choice"] = json!({"type":"tool","name":"web_search"});
        } else if client_tools.is_empty() {
            if let Some(choice) = body["tool_choice"].as_str() {
                out["tool_choice"] =
                    json!({"type":match choice {"required"=>"any","none"=>"none",_=>"auto"}});
            }
        }
    }
    for key in ["temperature", "top_p"] {
        if let Some(v) = body.get(key) {
            out[key] = v.clone();
        }
    }
    if let Some(stops) = body.get("stop") {
        out["stop_sequences"] = if stops.is_array() {
            stops.clone()
        } else {
            json!([stops])
        };
    }
    prompt_cache::apply(&mut out);
    Ok((out, context))
}

pub(super) fn chat_response(value: &Value, context: &ToolContext) -> Value {
    let message = &value["choices"][0]["message"];
    let mut output = vec![];
    if let Some(reasoning) = message
        .get("reasoning_content")
        .or_else(|| message.get("reasoning"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        output.push(json!({"id":format!("rs_{}",millis()),"type":"reasoning","summary":[{"type":"summary_text","text":reasoning}]}));
    }
    if let Some(content) = message["content"].as_str().filter(|s| !s.is_empty()) {
        output.push(json!({"id":format!("msg_{}",millis()),"type":"message","status":"completed","role":"assistant","content":[{"type":"output_text","text":content,"annotations":[]}]}));
    }
    for call in items(&message["tool_calls"]) {
        let wire_name = text(&call["function"], "name");
        let spec = context.specs.get(wire_name);
        let custom = spec.is_some_and(|s| s["type"] == "custom");
        let args = text(&call["function"], "arguments");
        if spec.is_some_and(|s| s["type"] == "tool_search") {
            output.push(json!({"id":format!("ts_{}",text(&call,"id")),"type":"tool_search_call","status":"completed","execution":"client","call_id":call["id"],"arguments":serde_json::from_str::<Value>(args).unwrap_or(json!({}))}));
            continue;
        }
        let mut item = json!({"id":format!("{}_{}",if custom {"ctc"} else {"fc"},text(&call,"id")),"type":if custom{"custom_tool_call"}else{"function_call"},"status":"completed","call_id":call["id"],"name":spec.map(|s|s["name"].clone()).unwrap_or(json!(wire_name))});
        if custom {
            let parsed = serde_json::from_str::<Value>(args).ok();
            item["input"] = parsed
                .as_ref()
                .and_then(|v| v.get("input"))
                .cloned()
                .unwrap_or(json!(args));
        } else {
            item["arguments"] = json!(args);
        }
        if let Some(namespace) = spec
            .and_then(|s| s["namespace"].as_str())
            .filter(|s| !s.is_empty())
        {
            item["namespace"] = json!(namespace);
        }
        output.push(item);
    }
    let usage = converted_response_usage(value, "chat-completions");
    let incomplete_reason = match text(&value["choices"][0], "finish_reason") {
        "length" => Some("max_output_tokens"),
        "content_filter" => Some("content_filter"),
        _ => None,
    };
    json!({"id":format!("resp_{}",text(value,"id")),"object":"response","created_at":(millis()/1000)as u64,"status":if incomplete_reason.is_some(){"incomplete"}else{"completed"},"model":value["model"],"output":output,"usage":usage,"error":null,"incomplete_details":incomplete_reason.map(|reason|json!({"reason":reason})).unwrap_or(Value::Null)})
}

pub(super) fn finish_converted_item(item: &mut Value, wire: &str) {
    if matches!(wire, "chat-completions" | "anthropic-messages")
        && matches!(text(item, "type"), "reasoning" | "message")
    {
        if let Some(id) = item["id"].as_str().filter(|id| id.contains('_')) {
            item["id"] = json!(format!("local-{}", id.replace('_', "-")));
        }
    }
}

fn converted_response_usage(value: &Value, wire: &str) -> Value {
    if !value["usage"].is_object() {
        return Value::Null;
    }
    let normalized = super::trace_usage::normalize(value, wire);
    let mut input_details =
        json!({"cached_tokens":normalized["cacheReadTokens"].as_u64().unwrap_or(0)});
    for (source, target) in [
        ("cacheCreationTokens", "cache_write_tokens"),
        ("cacheCreation5mTokens", "cache_write_5m_tokens"),
        ("cacheCreation1hTokens", "cache_write_1h_tokens"),
    ] {
        if normalized[source].as_u64().is_some() {
            input_details[target] = normalized[source].clone();
        }
    }
    let raw = &value["usage"];
    let mut output_details = [
        "completion_tokens_details",
        "output_tokens_details",
        "output_token_details",
    ]
    .iter()
    .find_map(|k| raw.get(*k).filter(|v| v.is_object()))
    .cloned()
    .unwrap_or(json!({}));
    // Codex requires reasoning_tokens when details are present. Defaults here
    // are consumer compatibility only; billing uses the preserved upstream raw.
    output_details["reasoning_tokens"] = json!(normalized["reasoningTokens"].as_u64().unwrap_or(0));
    let total_tokens = if raw["usage_unreported"] == true {
        0
    } else {
        normalized["totalTokens"].as_u64().unwrap_or(0)
    };
    json!({"input_tokens":normalized["inputTotalTokens"].as_u64().unwrap_or(0),"output_tokens":normalized["outputTokens"].as_u64().unwrap_or(0),"total_tokens":total_tokens,"input_tokens_details":input_details,"output_tokens_details":output_details})
}

pub(super) fn messages_response(value: &Value, context: &ToolContext) -> Value {
    let mut content = String::new();
    let mut calls = vec![];
    let mut reasoning = String::new();
    let mut annotations = vec![];
    let mut searches = vec![];
    for part in items(&value["content"]) {
        if part["type"] == "text" {
            // Responses citation offsets use Unicode code points, not bytes.
            let start = content.chars().count();
            content.push_str(text(&part, "text"));
            let end = content.chars().count();
            for citation in items(&part["citations"]) {
                if citation["type"] == "web_search_result_location" {
                    annotations.push(json!({"type":"url_citation","start_index":start,"end_index":end,"url":citation["url"],"title":citation["title"]}));
                }
            }
        } else if part["type"] == "thinking" {
            reasoning.push_str(text(&part, "thinking"));
        } else if part["type"] == "tool_use" {
            calls.push(json!({"id":part["id"],"type":"function","function":{"name":part["name"],"arguments":part["input"].to_string()}}));
        } else if part["type"] == "server_tool_use" && part["name"] == "web_search" {
            searches.push(json!({"id":format!("ws_{}",text(&part,"id")),"type":"web_search_call","status":"completed","action":{"type":"search","query":part["input"]["query"]}}));
        } else if part["type"] == "web_search_tool_result" {
            let id = format!("ws_{}", text(&part, "tool_use_id"));
            if let Some(search) = searches.iter_mut().find(|search| search["id"] == id) {
                let sources: Vec<_> = items(&part["content"])
                    .iter()
                    .filter(|result| result["type"] == "web_search_result")
                    .map(|result| json!({"type":"url","url":result["url"]}))
                    .collect();
                search["action"]["sources"] = json!(sources);
                if part["content"]["type"] == "web_search_tool_result_error" {
                    search["status"] = json!("failed");
                }
            }
        }
    }
    let normalized_usage = converted_response_usage(value, "messages");
    let finish_reason = match text(value, "stop_reason") {
        "max_tokens" => "length",
        "refusal" => "content_filter",
        _ => "stop",
    };
    let mut result = chat_response(
        &json!({"id":value["id"],"model":value["model"],"choices":[{"message":{"content":content,"reasoning_content":reasoning,"tool_calls":calls},"finish_reason":finish_reason}]}),
        context,
    );
    result["usage"] = normalized_usage;
    if let Some(output) = result["output"].as_array_mut() {
        for item in output.iter_mut().filter(|item| item["type"] == "message") {
            item["content"][0]["annotations"] = json!(annotations);
        }
        searches.extend(std::mem::take(output));
        *output = searches;
    }
    result
}

pub(super) fn responses_message(value: &Value) -> Value {
    let mut content = vec![];
    let mut tool = false;
    for item in items(&value["output"]) {
        match text(&item, "type") {
            "message" => {
                for p in items(&item["content"]) {
                    if p["type"] == "output_text" {
                        content.push(json!({"type":"text","text":p["text"]}));
                    }
                }
            }
            "function_call" | "custom_tool_call" => {
                tool = true;
                let input = if item["type"] == "custom_tool_call" {
                    json!({"input":item["input"]})
                } else {
                    serde_json::from_str(text(&item, "arguments")).unwrap_or(json!({}))
                };
                content.push(json!({"type":"tool_use","id":item["call_id"],"name":item["name"],"input":input}));
            }
            _ => {}
        }
    }
    let normalized = super::trace_usage::normalize(value, "responses");
    let mut usage = if value["usage"].is_object() {
        let mut out = json!({
            "input_tokens": normalized["inputUncachedTokens"]
                .as_u64()
                .or_else(|| normalized["inputTotalTokens"].as_u64())
                .unwrap_or(0),
            "output_tokens": normalized["outputTokens"].as_u64().unwrap_or(0)
        });
        if let Some(read) = normalized["cacheReadTokens"].as_u64() {
            out["cache_read_input_tokens"] = json!(read);
        }
        if let Some(write) = normalized["cacheCreationTokens"].as_u64() {
            out["cache_creation_input_tokens"] = json!(write);
        }
        out
    } else {
        Value::Null
    };
    if normalized["cacheCreation5mTokens"].as_u64().is_some()
        || normalized["cacheCreation1hTokens"].as_u64().is_some()
    {
        usage["cache_creation"] = json!({"ephemeral_5m_input_tokens":normalized["cacheCreation5mTokens"],"ephemeral_1h_input_tokens":normalized["cacheCreation1hTokens"]});
    }
    if let Some(reasoning) = normalized["reasoningTokens"].as_u64() {
        usage["output_tokens_details"] = json!({"thinking_tokens":reasoning});
    }
    json!({"id":format!("msg_{}",text(value,"id")),"type":"message","role":"assistant","model":value["model"],"content":content,"stop_reason":if value["status"]=="incomplete"{"max_tokens"}else if tool{"tool_use"}else{"end_turn"},"stop_sequence":null,"usage":usage})
}

pub(super) fn response_sse(value: &Value) -> String {
    let mut output = String::new();
    let mut seq = 0;
    let mut emit = |event: &str, mut body: Value| {
        body["type"] = json!(event);
        body["sequence_number"] = json!(seq);
        seq += 1;
        output.push_str(&frame(event, body));
    };
    let mut initial = value.clone();
    initial["status"] = json!("in_progress");
    initial["output"] = json!([]);
    emit("response.created", json!({"response":initial}));
    emit("response.in_progress", json!({"response":initial}));
    for (index, item) in items(&value["output"]).iter().enumerate() {
        let mut start = item.clone();
        start["status"] = json!("in_progress");
        if item["type"] == "tool_search_call" {
            start["arguments"] = json!({});
        }
        emit(
            "response.output_item.added",
            json!({"output_index":index,"item":start}),
        );
        if item["type"] == "message" {
            for (part_index, part) in items(&item["content"]).iter().enumerate() {
                emit(
                    "response.content_part.added",
                    json!({"item_id":item["id"],"output_index":index,"content_index":part_index,"part":{"type":"output_text","text":"","annotations":[]}}),
                );
                emit(
                    "response.output_text.delta",
                    json!({"item_id":item["id"],"output_index":index,"content_index":part_index,"delta":part["text"]}),
                );
                emit(
                    "response.output_text.done",
                    json!({"item_id":item["id"],"output_index":index,"content_index":part_index,"text":part["text"]}),
                );
                emit(
                    "response.content_part.done",
                    json!({"item_id":item["id"],"output_index":index,"content_index":part_index,"part":part}),
                );
            }
        } else if item["type"] == "function_call" {
            emit(
                "response.function_call_arguments.delta",
                json!({"item_id":item["id"],"output_index":index,"delta":item["arguments"]}),
            );
            emit(
                "response.function_call_arguments.done",
                json!({"item_id":item["id"],"output_index":index,"arguments":item["arguments"]}),
            );
        }
        emit(
            "response.output_item.done",
            json!({"output_index":index,"item":item}),
        );
    }
    emit(
        if value["status"] == "incomplete" {
            "response.incomplete"
        } else {
            "response.completed"
        },
        json!({"response":value}),
    );
    output
}

pub(super) fn message_sse(value: &Value) -> String {
    let mut start = value.clone();
    start["content"] = json!([]);
    start["stop_reason"] = Value::Null;
    let mut out = frame(
        "message_start",
        json!({"type":"message_start","message":start}),
    );
    for (index, block) in items(&value["content"]).iter().enumerate() {
        let mut begin = block.clone();
        if block["type"] == "text" {
            begin["text"] = json!("");
        } else if block["type"] == "tool_use" {
            begin["input"] = json!({});
        }
        out.push_str(&frame(
            "content_block_start",
            json!({"type":"content_block_start","index":index,"content_block":begin}),
        ));
        let delta = if block["type"] == "tool_use" {
            json!({"type":"input_json_delta","partial_json":block["input"].to_string()})
        } else {
            json!({"type":"text_delta","text":block["text"]})
        };
        out.push_str(&frame(
            "content_block_delta",
            json!({"type":"content_block_delta","index":index,"delta":delta}),
        ));
        out.push_str(&frame(
            "content_block_stop",
            json!({"type":"content_block_stop","index":index}),
        ));
    }
    out.push_str(&frame("message_delta",json!({"type":"message_delta","delta":{"stop_reason":value["stop_reason"],"stop_sequence":null},"usage":{"output_tokens":value["usage"]["output_tokens"]}})));
    out.push_str(&frame("message_stop", json!({"type":"message_stop"})));
    out
}

fn merge_usage_value(target: &mut Value, update: &Value) {
    if let Some(fields) = update.as_object() {
        if !target.is_object() {
            *target = json!({});
        }
        for (key, value) in fields {
            merge_usage_value(&mut target[key], value);
        }
    } else {
        *target = update.clone();
    }
}

pub(super) fn is_sse_body(raw: &[u8]) -> bool {
    let raw = raw.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(raw);
    let at = raw
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(raw.len());
    raw[at..].starts_with(b"data:") || raw[at..].starts_with(b"event:")
}
fn restore_tool_identity(item: &mut Value, earlier: &Value) -> Result<()> {
    if !matches!(text(earlier, "type"), "function_call" | "custom_tool_call") {
        return Ok(());
    }
    if item["type"] != earlier["type"] {
        return Err("Responses 工具块的开始与结束事件类型不一致".into());
    }
    for key in ["id", "call_id", "name", "namespace"] {
        let previous = text(earlier, key);
        if previous.is_empty() {
            continue;
        }
        let final_value = text(item, key);
        if final_value.is_empty() {
            item[key] = earlier[key].clone();
        } else if final_value != previous {
            return Err("Responses 工具块的开始与结束事件标识不一致".into());
        }
    }
    Ok(())
}

pub(super) fn collapse_sse(raw: &str, wire: &str, model: &str) -> Result<Value> {
    if wire == "gemini" {
        let mut stream = super::gemini_outbound::Stream::default();
        for block in raw.replace("\r\n", "\n").split("\n\n") {
            let data = block
                .lines()
                .filter_map(|line| line.strip_prefix("data:").map(str::trim_start))
                .collect::<Vec<_>>()
                .join("\n");
            if data.is_empty() {
                continue;
            }
            let value: Value =
                serde_json::from_str(&data).map_err(|_| "Gemini SSE JSON 损坏，回复未完成")?;
            stream.push(&value)?;
        }
        return stream.finish();
    }
    let mut result = json!({"id":format!("native_{}",millis()),"model":model});
    let mut content = String::new();
    let mut reasoning = String::new();
    let mut refusal = String::new();
    let mut calls: BTreeMap<usize, Value> = BTreeMap::new();
    let mut blocks: BTreeMap<usize, Value> = BTreeMap::new();
    let mut finish = Value::Null;
    let mut stop_details = Value::Null;
    let mut usage = Value::Null;
    let mut parsed = false;
    let mut ended = false;
    let mut response_items: BTreeMap<usize, Value> = BTreeMap::new();
    let mut started_tools = BTreeMap::new();
    let mut pending_items = BTreeSet::new();
    let mut pending_tool_blocks = BTreeSet::new();
    for block in raw.replace("\r\n", "\n").split("\n\n") {
        let data = block
            .lines()
            .filter_map(|l| l.strip_prefix("data:").map(str::trim_start))
            .collect::<Vec<_>>()
            .join("\n");
        if data.is_empty() || data == "[DONE]" {
            continue;
        }
        let v: Value = serde_json::from_str(&data).map_err(|_| "上游 SSE JSON 损坏".to_string())?;
        parsed = true;
        if wire == "responses" {
            if v["type"] == "response.output_item.added" {
                if let Some(index) = v["output_index"].as_u64() {
                    let index = index as usize;
                    pending_items.insert(index);
                    if matches!(
                        text(&v["item"], "type"),
                        "function_call" | "custom_tool_call"
                    ) {
                        started_tools
                            .entry(index)
                            .or_insert_with(|| v["item"].clone());
                    }
                }
            }
            if v["type"] == "response.output_item.done" {
                let index = v["output_index"]
                    .as_u64()
                    .ok_or("Responses output_index 缺失")? as usize;
                if index > 4096 || !v["item"].is_object() {
                    return Err("无效 Responses output item".into());
                }
                let mut item = v["item"].clone();
                if let Some(start) = started_tools.get(&index) {
                    restore_tool_identity(&mut item, start)?;
                }
                response_items.insert(index, item);
                pending_items.remove(&index);
            }
            if ["response.completed", "response.incomplete"].contains(&text(&v, "type")) {
                let mut response = v["response"].clone();
                if response["output"].as_array().is_none_or(|a| a.is_empty())
                    && !pending_items.is_empty()
                {
                    return Err("Responses output item 未完整结束".into());
                }
                if response["output"].as_array().is_none_or(|a| a.is_empty())
                    && !response_items.is_empty()
                {
                    if response_items.keys().copied().ne(0..response_items.len()) {
                        return Err("Responses output item 顺序不完整".into());
                    }
                    response["output"] = json!(response_items.into_values().collect::<Vec<_>>());
                } else if let Some(items) = response.get_mut("output").and_then(Value::as_array_mut)
                {
                    for (index, item) in items.iter_mut().enumerate() {
                        if let Some(earlier) = response_items
                            .get(&index)
                            .or_else(|| started_tools.get(&index))
                        {
                            restore_tool_identity(item, earlier)?;
                        }
                    }
                }
                return Ok(response);
            }
            if v["type"] == "response.failed" || v["type"] == "error" {
                return Err("上游 Responses 失败".into());
            }
            continue;
        }
        if wire == "chat-completions" {
            if !v["model"].is_null() {
                result["model"] = v["model"].clone();
            }
            if !v["id"].is_null() {
                result["id"] = v["id"].clone();
            }
            if !v["usage"].is_null() {
                merge_usage_value(&mut usage, &v["usage"]);
            }
            let choice = &v["choices"][0];
            content.push_str(text(&choice["delta"], "content"));
            reasoning.push_str(text(&choice["delta"], "reasoning_content"));
            refusal.push_str(text(&choice["delta"], "refusal"));
            if !choice["finish_reason"].is_null() {
                finish = choice["finish_reason"].clone();
            }
            for call in items(&choice["delta"]["tool_calls"]) {
                let index = call["index"].as_u64().unwrap_or(0) as usize;
                let current = calls.entry(index).or_insert(
                    json!({"id":"","type":"function","function":{"name":"","arguments":""}}),
                );
                current["id"] = json!(append_tool_id(text(current, "id"), text(&call, "id")));
                for key in ["name", "arguments"] {
                    current["function"][key] = json!(format!(
                        "{}{}",
                        text(&current["function"], key),
                        text(&call["function"], key)
                    ));
                }
            }
        } else {
            match text(&v, "type") {
                "message_start" => {
                    result = v["message"].clone();
                    usage = result["usage"].clone();
                    if !result["stop_details"].is_null() {
                        stop_details = result["stop_details"].clone();
                    }
                }
                "content_block_start" => {
                    let index = v["index"].as_u64().unwrap_or(0) as usize;
                    if v["content_block"]["type"] == "tool_use" {
                        pending_tool_blocks.insert(index);
                    }
                    blocks.insert(index, v["content_block"].clone());
                }
                "content_block_stop" => {
                    pending_tool_blocks.remove(&(v["index"].as_u64().unwrap_or(0) as usize));
                }
                "content_block_delta" => {
                    let current = blocks
                        .entry(v["index"].as_u64().unwrap_or(0) as usize)
                        .or_insert(json!({"type":"text","text":""}));
                    let delta = &v["delta"];
                    if delta["type"] == "text_delta" {
                        current["text"] =
                            json!(format!("{}{}", text(current, "text"), text(delta, "text")));
                    } else if delta["type"] == "thinking_delta" {
                        current["thinking"] = json!(format!(
                            "{}{}",
                            text(current, "thinking"),
                            text(delta, "thinking")
                        ));
                    } else if delta["type"] == "input_json_delta" {
                        current["partial_json"] = json!(format!(
                            "{}{}",
                            text(current, "partial_json"),
                            text(delta, "partial_json")
                        ));
                    }
                }
                "message_delta" => {
                    if !v["delta"]["stop_reason"].is_null() {
                        finish = v["delta"]["stop_reason"].clone();
                    }
                    if !v["delta"]["stop_details"].is_null() {
                        stop_details = v["delta"]["stop_details"].clone();
                    }
                    if !v["delta"]["stop_sequence"].is_null() {
                        result["stop_sequence"] = v["delta"]["stop_sequence"].clone();
                    }
                    if !usage.is_object() {
                        usage = json!({});
                    }
                    for (k, value) in v["usage"].as_object().into_iter().flatten() {
                        merge_usage_value(&mut usage[k], value);
                    }
                }
                "message_stop" => ended = true,
                "error" => return Err("上游 Messages 流失败".into()),
                _ => {}
            }
        }
    }
    if !parsed {
        return Err("上游返回空或不可解析的流".into());
    }
    if wire == "responses" {
        return Err("上游 Responses 流未完成".into());
    }
    if wire == "chat-completions" {
        if ![
            "stop",
            "tool_calls",
            "length",
            "content_filter",
            "function_call",
        ]
        .contains(&finish.as_str().unwrap_or(""))
        {
            return Err("上游 Chat 流未完成，未将残缺回复标记为成功".into());
        }
        {
            for call in calls.values() {
                if text(call, "id").is_empty()
                    || text(&call["function"], "name").is_empty()
                    || serde_json::from_str::<Value>(text(&call["function"], "arguments")).is_err()
                {
                    return Err("工具调用未完整返回，未执行残缺工具".into());
                }
            }
        }
        let mut message = json!({"role":"assistant","content":content,"reasoning_content":reasoning,"tool_calls":calls.values().collect::<Vec<_>>()});
        if !refusal.is_empty() {
            message["refusal"] = json!(refusal);
        }
        result["choices"] = json!([{"message":message,"finish_reason":finish}]);
    } else {
        if !ended || finish.is_null() {
            return Err("上游 Messages 流未完成，未将残缺回复标记为成功".into());
        }
        if !pending_tool_blocks.is_empty() {
            return Err("上游 Messages 工具块未结束".into());
        }
        let mut values = vec![];
        for mut block in blocks.into_values() {
            if let Some(raw) = block.get("partial_json").and_then(Value::as_str) {
                if !raw.is_empty() {
                    block["input"] = serde_json::from_str(raw)
                        .map_err(|_| "工具参数 JSON 不完整".to_string())?;
                }
                block.as_object_mut().unwrap().remove("partial_json");
            }
            values.push(block);
        }
        result["content"] = json!(values);
        result["stop_reason"] = finish;
        if !stop_details.is_null() {
            result["stop_details"] = stop_details;
        }
    }
    result["usage"] = usage;
    Ok(result)
}

fn has_visible_output(value: &Value, wire: &str) -> bool {
    if wire == "anthropic-messages" {
        items(&value["content"]).iter().any(|part| {
            (part["type"] == "text" && !text(part, "text").trim().is_empty())
                || part["type"] == "tool_use"
        })
    } else if wire == "chat-completions" {
        let message = &value["choices"][0]["message"];
        !text(message, "content").trim().is_empty() || !items(&message["tool_calls"]).is_empty()
    } else {
        false
    }
}

pub(super) fn refusal_trace_error(value: &Value, wire: &str) -> Option<String> {
    if wire == "anthropic-messages" && text(value, "stop_reason") == "refusal" {
        let details = &value["stop_details"];
        let category = text(details, "category").trim();
        let explanation = text(details, "explanation").trim();
        let message = match (category.is_empty(), explanation.is_empty()) {
            (false, false) => format!("上游拒绝响应（refusal: {category}）：{explanation}"),
            (true, false) => format!("上游拒绝响应（refusal）：{explanation}"),
            (false, true) => format!("上游拒绝响应（refusal: {category}）"),
            (true, true) => "上游拒绝响应（stop_reason: refusal）".to_string(),
        };
        return Some(message);
    }
    if wire == "chat-completions" && text(&value["choices"][0], "finish_reason") == "content_filter"
    {
        let refusal = text(&value["choices"][0]["message"], "refusal").trim();
        let message = if refusal.is_empty() {
            "上游响应被内容过滤拦截（finish_reason: content_filter）".to_string()
        } else {
            format!("上游内容过滤拦截（content_filter）：{refusal}")
        };
        return Some(message);
    }
    None
}

pub(super) fn validate_response(value: &Value, wire: &str) -> Result<()> {
    if wire == "gemini" {
        return super::gemini_outbound::validate(value);
    }
    if value["error"].is_object() {
        return Err("上游返回错误，任务未完成".into());
    }
    if wire == "chat-completions" {
        let choice = &value["choices"][0];
        let finish_reason = text(choice, "finish_reason");
        if ![
            "stop",
            "tool_calls",
            "length",
            "content_filter",
            "function_call",
        ]
        .contains(&finish_reason)
        {
            return Err("上游回复未完成".into());
        }
        if finish_reason == "content_filter" && !has_visible_output(value, "chat-completions") {
            return Err(
                refusal_trace_error(value, "chat-completions").unwrap_or_else(|| {
                    "上游响应被内容过滤拦截（finish_reason: content_filter）".into()
                }),
            );
        }
        for call in items(&choice["message"]["tool_calls"]) {
            if matches!(finish_reason, "length" | "content_filter")
                || text(&call, "id").is_empty()
                || text(&call["function"], "name").is_empty()
                || !serde_json::from_str::<Value>(text(&call["function"], "arguments"))
                    .is_ok_and(|v| v.is_object())
            {
                return Err("工具调用未完整返回，未执行残缺工具".into());
            }
        }
    } else if wire == "anthropic-messages" {
        if value["stop_reason"].is_null() {
            return Err("上游回复未完成".into());
        }
        let stop_reason = text(value, "stop_reason");
        if stop_reason == "refusal" && !has_visible_output(value, "anthropic-messages") {
            return Err(refusal_trace_error(value, "anthropic-messages")
                .unwrap_or_else(|| "上游拒绝响应（stop_reason: refusal）".into()));
        }
        for part in items(&value["content"]) {
            if part["type"] == "tool_use"
                && (matches!(stop_reason, "max_tokens" | "refusal")
                    || text(&part, "id").is_empty()
                    || text(&part, "name").is_empty()
                    || !part["input"].is_object())
            {
                return Err("工具调用未完整返回".into());
            }
        }
    } else {
        for item in items(&value["output"]) {
            let kind = text(&item, "type");
            if value["status"] == "incomplete"
                && matches!(
                    kind,
                    "function_call" | "custom_tool_call" | "tool_search_call"
                )
            {
                return Err("上游 Responses 工具调用未完整返回".into());
            }
            if matches!(kind, "function_call" | "custom_tool_call") {
                if text(&item, "name").is_empty() || text(&item, "call_id").is_empty() {
                    return Err("上游 Responses 工具调用缺少名称或调用标识".into());
                }
                if kind == "function_call"
                    && !serde_json::from_str::<Value>(text(&item, "arguments"))
                        .is_ok_and(|v| v.is_object())
                {
                    return Err("工具参数 JSON 不完整".into());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod usage_tests {
    use super::*;

    #[test]
    fn converted_reasoning_retains_summary_without_a_remote_reference() {
        let upstream = json!({"id":"chat-1","model":"test","choices":[{"message":{"reasoning_content":"visible summary","content":"answer"},"finish_reason":"stop"}]});
        let mut response = chat_response(&upstream, &ToolContext::default());
        for item in response["output"].as_array_mut().unwrap() {
            assert!(item["id"].is_string());
            finish_converted_item(item, "chat-completions");
            assert!(!text(item, "id").contains('_'));
        }
        let thought = &response["output"][0];
        assert_eq!(thought["summary"][0]["text"], "visible summary");
        assert!(text(thought, "id").starts_with("local-"));
        assert_eq!(response["output"][1]["content"][0]["text"], "answer");
    }
    #[test]
    fn responses_search_goes_as_a_function_and_loads_only_found_tools() {
        let search = json!({"type":"tool_search","execution":"client","description":"Find tools","parameters":{"type":"object","properties":{"query":{"type":"string"}}}});
        let mut tools = vec![
            search,
            json!({"type":"function","name":"exec_command","parameters":{"type":"object"}}),
        ];
        for index in 0..570 {
            tools.push(json!({"type":"namespace","name":format!("mcp_{index}"),"tools":[{"type":"function","name":"run","defer_loading":true}]}));
        }
        let found = |id: &str, name: &str| {
            [
                json!({"type":"tool_search_call","call_id":id,"execution":"client","arguments":{"query":"calendar"}}),
                json!({"type":"tool_search_output","call_id":id,"execution":"client","tools":[{"type":"namespace","name":"calendar","tools":[{"type":"function","name":name,"defer_loading":true}]}]}),
            ]
        };
        let mut input = vec![json!({"role":"user","content":"calendar"})];
        input.extend(found("s1", "create_event"));
        input.extend(found("s2", "list_events"));
        let mut body = json!({"model":"fixture","tools":tools,"input":input});
        assert!(search_as_function(&mut body));
        let tools = body["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 3);
        assert_eq!(tools[0]["type"], "function");
        assert_eq!(tools[0]["name"], "tool_search");
        assert_eq!(tools[2]["name"], "calendar");
        assert_eq!(tools[2]["tools"].as_array().unwrap().len(), 2);
        assert!(!body.to_string().contains("defer_loading"));
        assert_eq!(body["input"][1]["type"], "function_call");
        assert_eq!(body["input"][1]["arguments"], "{\"query\":\"calendar\"}");
        assert_eq!(body["input"][2]["type"], "function_call_output");
        assert!(text(&body["input"][2], "output").contains("create_event"));

        // A compaction keeps the search history readable without loading tools.
        let mut compacted =
            json!({"model":"fixture","tools":[],"input":found("s1", "create_event")});
        assert!(!search_as_function(&mut compacted));
        assert_eq!(compacted["tools"], json!([]));
        assert_eq!(compacted["input"][0]["type"], "function_call");
        assert_eq!(compacted["input"][1]["type"], "function_call_output");

        let mut plain =
            json!({"model":"fixture","tools":[{"type":"function","name":"a"}],"input":"hi"});
        let before = plain.clone();
        assert!(!search_as_function(&mut plain));
        assert_eq!(plain, before);
    }
    #[test]
    fn restored_search_calls_survive_split_sse_and_json() {
        let call = json!({"type":"function_call","id":"fc_1","call_id":"s1","name":"tool_search","arguments":"{\"query\":\"mail\"}"});
        let text_delta = json!({"type":"response.output_text.delta","delta":"\"tool_search\" <b>"});
        let done = json!({"type":"response.output_item.done","output_index":0,"item":call});
        let completed = json!({"type":"response.completed","response":{"id":"r","status":"completed","output":[call]}});
        let raw = format!("event: response.output_item.done\ndata: {done}\n\ndata: {text_delta}\n\ndata: {completed}\n\n");
        for cut in 1..raw.len() {
            let mut tidy = SearchTidy::new(true);
            let mut out = tidy.write(&raw.as_bytes()[..cut]);
            out.extend(tidy.write(&raw.as_bytes()[cut..]));
            out.extend(tidy.finish());
            let out = String::from_utf8(out).unwrap();
            assert!(out.starts_with("event: response.output_item.done\n"));
            assert!(!out.contains("\"function_call\""), "{out}");
            assert_eq!(out.matches("\"tool_search_call\"").count(), 2);
            assert!(out.contains(&text_delta.to_string()));
        }
        let mut tidy = SearchTidy::new(false);
        let whole = json!({"id":"r","object":"response","status":"completed","output":[call]});
        assert!(tidy.write(whole.to_string().as_bytes()).is_empty());
        let restored: Value = serde_json::from_slice(&tidy.finish()).unwrap();
        let item = &restored["output"][0];
        assert_eq!(item["type"], "tool_search_call");
        assert_eq!(item["execution"], "client");
        assert_eq!(item["arguments"]["query"], "mail");
        assert!(item.get("name").is_none());
        let mut namespaced = json!({"item":{"type":"function_call","namespace":"plugin","name":"tool_search","arguments":"{}"}});
        assert!(!restore_search_calls(&mut namespaced));
    }
    #[test]
    fn custom_item_ids_match_the_responses_schema() {
        let (_, context) =
            responses_chat(&json!({"tools":[{"type":"custom","name":"edit"}]})).unwrap();
        let response = chat_response(
            &json!({"id":"one","choices":[{"message":{"tool_calls":[{"id":"invocation","function":{"name":"edit","arguments":"{\"input\":\"patch\"}"}}]}}]}),
            &context,
        );
        assert_eq!(response["output"][0]["id"], "ctc_invocation");
        assert_eq!(response["output"][0]["call_id"], "invocation");
    }

    #[test]
    fn native_web_search_keeps_domains_results_citations_and_continuation() {
        let body = json!({"model":"claude-opus-5-5","input":"search","tools":[{"type":"web_search","filters":{"allowed_domains":["example.test"]}},{"type":"function","name":"lookup"}]});
        let (native, context) = responses_messages(&body, None).unwrap();
        assert_eq!(
            native["tools"][1],
            json!({"type":"web_search_20250305","name":"web_search","allowed_domains":["example.test"],"cache_control":{"type":"ephemeral"}})
        );
        let raw = json!({"id":"native","content":[
            {"type":"server_tool_use","id":"search-one","name":"web_search","input":{"query":"test"}},
            {"type":"web_search_tool_result","tool_use_id":"search-one","content":[{"type":"web_search_result","url":"https://example.test","encrypted_content":"private-native-result"}]},
            {"type":"text","text":"中文 answer","citations":[{"type":"web_search_result_location","url":"https://example.test","title":"Source"}]}
        ],"stop_reason":"end_turn"});
        let converted = messages_response(&raw, &context);
        assert_eq!(converted["output"][0]["type"], "web_search_call");
        assert_eq!(
            converted["output"][0]["action"]["sources"][0]["url"],
            "https://example.test"
        );
        assert_eq!(
            converted["output"][1]["content"][0]["annotations"][0]["end_index"],
            9
        );
        assert!(!converted.to_string().contains("private-native-result"));
        let mut next = body.clone();
        next["input"] = converted["output"].clone();
        let history = responses_messages(&next, None).unwrap().0;
        assert_eq!(history["messages"][1]["role"], "assistant");
        assert!(history.to_string().contains("https://example.test"));
    }
    #[test]
    fn messages_empty_argument_delta_preserves_the_complete_initial_object() {
        let stream = |fragment: &str| {
            [
                json!({"type":"message_start","message":{"id":"fixture","model":"opus","content":[]}}),
                json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"call","name":"profile","input":{}}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":fragment}}),
                json!({"type":"content_block_stop","index":0}),
                json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
                json!({"type":"message_stop"}),
            ].iter().map(|v| format!("data: {v}\n\n")).collect::<String>()
        };
        let value = collapse_sse(&stream(""), "messages", "opus").unwrap();
        assert_eq!(value["content"][0]["input"], json!({}));
        validate_response(&value, "messages").unwrap();
        assert!(collapse_sse(&stream("{"), "messages", "opus").is_err());
    }
    #[test]
    fn client_search_round_trip_loads_only_returned_tools() {
        let parameters = json!({"type":"object","properties":{"paths":{"type":"array","items":{"type":"string"}}},"required":["paths"],"additionalProperties":false});
        let search = json!({"type":"tool_search","execution":"client","description":"Discover installed tools","parameters":parameters});
        let loaded = json!({"type":"namespace","name":"plugin","tools":[{"type":"function","name":"read","defer_loading":true,"parameters":{"type":"object","properties":{"path":{"type":"string"}}}}]});
        let mut tools = vec![search.clone()];
        for index in 0..551 {
            tools.push(json!({"type":"function","name":format!("deferred_{index}"),"defer_loading":true,"parameters":{"type":"object","properties":{}}}));
        }
        let input = json!([
            {"type":"tool_search_call","execution":"client","call_id":"search-1","arguments":{"paths":["plugin.read"]}},
            {"type":"tool_search_output","execution":"client","call_id":"search-1","tools":[loaded.clone()]},
            {"type":"function_call","namespace":"plugin","name":"read","call_id":"read-1","arguments":"{\"path\":\"fixture\"}"},
            {"type":"function_call_output","call_id":"read-1","output":"fixture contents"}
        ]);
        let (chat, context) =
            responses_chat(&json!({"model":"fixture","tools":tools,"input":input})).unwrap();
        assert_eq!(context.tools.len(), 2);
        assert_eq!(chat["tools"][0]["function"]["parameters"], parameters);
        assert_eq!(chat["messages"][0]["tool_calls"][0]["id"], "search-1");
        assert_eq!(
            chat["messages"][0]["tool_calls"][0]["function"]["arguments"],
            "{\"paths\":[\"plugin.read\"]}"
        );
        assert_eq!(chat["messages"][1]["tool_call_id"], "search-1");
        assert_eq!(
            chat["messages"][2]["tool_calls"][0]["function"]["name"],
            "plugin__read"
        );
        let response = chat_response(
            &json!({"id":"fixture","choices":[{"message":{"tool_calls":[{"id":"search-2","function":{"name":"tool_search","arguments":"{\"paths\":[\"plugin.read\"]}"}}]}}]}),
            &context,
        );
        let call = &response["output"][0];
        assert_eq!(call["type"], "tool_search_call");
        assert_eq!(call["execution"], "client");
        assert!(call["arguments"].is_object());
        assert!(call.get("name").is_none());
        let stream = response_sse(&response);
        assert!(stream.contains("response.output_item.done"));
        assert!(!stream.contains("function_call_arguments"));
        let (compacted, _) =
            responses_chat(&json!({"model":"fixture","input":input,"tools":[]})).unwrap();
        assert!(compacted.get("tools").is_none());
        assert_eq!(compacted["messages"][1]["tool_call_id"], "search-1");
        assert_eq!(
            compacted["messages"][2]["tool_calls"][0]["function"]["name"],
            "plugin__read"
        );
        assert!(responses_chat(&json!({"model":"fixture","input":"hello","tools":[{"type":"tool_search","execution":"server"}]})).is_err());
    }
    #[test]
    fn gemini_collapse_requires_real_terminal_and_preserves_max_tokens() {
        let chunk = json!({"responseId":"fixture","modelVersion":"synthetic-gemini","candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"你好"}]}}]});
        let first = format!("data: {chunk}\r\n\r\n");
        assert!(collapse_sse(&first, "gemini", "synthetic-gemini").is_err());
        let terminal = json!({"candidates":[{"index":0,"finishReason":"MAX_TOKENS"}]});
        let raw = format!("{first}data: {terminal}\n\n");
        let upstream = collapse_sse(&raw, "gemini", "synthetic-gemini").unwrap();
        validate_response(&upstream, "gemini").unwrap();
        let response =
            super::super::gemini_outbound::response(&upstream, &ToolContext::default()).unwrap();
        assert_eq!(response["status"], "incomplete");
        assert_eq!(responses_message(&response)["stop_reason"], "max_tokens");
        assert!(collapse_sse(
            &format!("{first}data: {{\"error\":{{\"message\":\"synthetic\"}}}}\n\n"),
            "gemini",
            "synthetic-gemini"
        )
        .is_err());
        assert!(collapse_sse(
            &format!("{first}data: {{broken\n\n"),
            "gemini",
            "synthetic-gemini"
        )
        .is_err());
    }
    #[test]
    fn incomplete_responses_tools_do_not_become_messages_tool_use_completion() {
        let response = json!({"id":"fixture","status":"incomplete","output":[{"type":"function_call","call_id":"call-one","name":"lookup","arguments":"{\"id\":1}"}]});
        assert_eq!(responses_message(&response)["stop_reason"], "max_tokens");
        let mut completed = response;
        completed["status"] = json!("completed");
        assert_eq!(responses_message(&completed)["stop_reason"], "tool_use");
    }

    #[test]
    fn messages_default_budget_respects_known_model_limit() {
        let mut body = json!({"model":"fixture","input":"hello"});
        for (limit, expected) in [(None, 16384), (Some(4096), 4096), (Some(128000), 128000)] {
            assert_eq!(
                responses_messages(&body, limit).unwrap().0["max_tokens"],
                expected
            );
        }
        body["max_output_tokens"] = json!(16000);
        assert_eq!(
            responses_messages(&body, Some(4096)).unwrap().0["max_tokens"],
            16000
        );
    }
    #[test]
    fn explicit_parallel_policy_survives_messages_conversion() {
        for parallel in [false, true] {
            for choice in [
                json!("auto"),
                json!("required"),
                json!({"type":"function","name":"read"}),
            ] {
                let body = json!({"model":"fixture","input":"hello","parallel_tool_calls":parallel,"tools":[{"type":"function","name":"read","parameters":{"type":"object"}}],"tool_choice":choice});
                let (converted, _) = responses_messages(&body, None).unwrap();
                assert_eq!(
                    converted["tool_choice"]["disable_parallel_tool_use"],
                    !parallel
                );
                let restored = messages_responses(&converted).unwrap();
                assert_eq!(restored["parallel_tool_calls"], parallel);
                assert_eq!(restored["tool_choice"], body["tool_choice"]);
            }
        }
        let body = json!({"model":"fixture","input":"hello","tools":[{"type":"function","name":"read","parameters":{"type":"object"}}]});
        let (converted, _) = responses_messages(&body, None).unwrap();
        assert!(converted.get("tool_choice").is_none());
    }

    #[test]
    fn repeated_chat_tool_ids_preserve_the_original_call_and_arguments() {
        let chunks = [
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_fixture","function":{"name":"exec_command","arguments":"{"}}]}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_fixture","function":{"name":"","arguments":"\"cmd\":\"read\"}"}}]}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"","function":{"arguments":null}}]},"finish_reason":"tool_calls"}]}),
        ];
        let raw = chunks
            .iter()
            .map(|v| format!("data: {v}\n\n"))
            .collect::<String>()
            + "data: [DONE]\n\n";
        let response = collapse_sse(&raw, "chat-completions", "fixture").unwrap();
        let call = &response["choices"][0]["message"]["tool_calls"][0];
        assert_eq!(call["id"], "call_fixture");
        assert_eq!(call["function"]["arguments"], "{\"cmd\":\"read\"}");
        assert_eq!(append_tool_id("call_", "fixture"), "call_fixture");
    }
    #[test]
    fn tool_result_images_preserve_requested_detail_in_chat() {
        for detail in ["low", "high", "auto"] {
            let image = json!({"type":"input_image","image_url":"data:image/png;base64,fixture","detail":detail});
            let body = json!({"model":"fixture","input":[
                {"type":"function_call","call_id":"call_fixture","name":"read_image","arguments":"{}"},
                {"type":"function_call_output","call_id":"call_fixture","output":[{"type":"input_text","text":"image result"},image]}
            ]});
            let (chat, _) = responses_chat(&body).unwrap();
            assert_eq!(chat["messages"][1]["tool_call_id"], "call_fixture");
            assert_eq!(chat["messages"][1]["content"], "image result");
            assert_eq!(
                chat["messages"][2]["content"][0]["text"],
                "Image output of tool call call_fixture:"
            );
            assert_eq!(
                chat["messages"][2]["content"][1]["image_url"]["url"],
                image["image_url"]
            );
            assert_eq!(
                chat["messages"][2]["content"][1]["image_url"]["detail"],
                detail
            );
        }
    }

    #[test]
    fn parallel_tool_images_keep_every_result_next_to_its_call() {
        let image = |id: &str| json!({"type":"function_call_output","call_id":id,"output":[{"type":"input_image","image_url":"data:image/png;base64,aGVsbG8=","detail":"original"}]});
        let body = json!({"model":"claude-opus-5-5","input":[
            {"role":"user","content":"look"},
            {"type":"function_call","call_id":"a","name":"view_image","arguments":"{}"},
            {"type":"function_call","call_id":"b","name":"view_image","arguments":"{}"},
            {"type":"function_call","call_id":"c","name":"view_image","arguments":"{}"},
            image("a"), image("b"), image("c"),
            {"role":"user","content":"continue"}
        ]});
        let (chat, _) = responses_chat(&body).unwrap();
        let roles: Vec<_> = items(&chat["messages"])
            .iter()
            .map(|m| text(m, "role").to_owned())
            .collect();
        assert_eq!(
            roles,
            ["user", "assistant", "tool", "tool", "tool", "user", "user"]
        );
        assert_eq!(chat["messages"][5]["content"].as_array().unwrap().len(), 6);

        let (messages, _) = responses_messages(&body, None).unwrap();
        let turns = items(&messages["messages"]);
        assert_eq!(turns.len(), 3);
        let results = items(&turns[2]["content"]);
        let kinds: Vec<_> = results.iter().map(|p| text(p, "type").to_owned()).collect();
        assert_eq!(&kinds[..3], ["tool_result", "tool_result", "tool_result"]);
        assert_eq!(results.iter().filter(|p| p["type"] == "image").count(), 3);
    }

    #[test]
    fn opaque_agent_message_content_is_dropped_for_other_providers() {
        let body = json!({"model":"claude-opus-5-5","input":[
            {"role":"user","content":"start"},
            {"type":"agent_message","author":"/root/gateway","recipient":"/root","content":[
                {"type":"input_text","text":"Message from gateway"},
                {"type":"encrypted_content","encrypted_content":"official-only"}
            ]}
        ]});
        let mut body = body;
        body["input"].as_array_mut().unwrap().extend([
            json!({"type":"function_call","call_id":"m1","name":"mcp","arguments":"{}"}),
            json!({"type":"function_call_output","call_id":"m1","output":[
                {"type":"input_text","text":"tool text"},
                {"type":"encrypted_content","encrypted_content":"mcp-secret"}
            ]}),
        ]);
        let (messages, _) = responses_messages(&body, None).unwrap();
        let raw = messages.to_string();
        assert!(!raw.contains("official-only") && !raw.contains("mcp-secret"));
        assert!(raw.contains("Message from gateway") && raw.contains("tool text"));
    }

    #[test]
    fn output_without_call_id_becomes_user_context_not_a_tool_result() {
        let body = json!({"model":"claude-opus-5-5","input":[
            {"role":"user","content":"start"},
            {"type":"function_call","call_id":"a","name":"exec","arguments":"{}"},
            {"type":"function_call_output","call_id":"a","output":"done"},
            {"type":"function_call_output","name":"send_message_to_thread","output":"delegated note"}
        ]});
        let (messages, _) = responses_messages(&body, None).unwrap();
        let raw = messages.to_string();
        assert!(!raw.contains("\"tool_use_id\":null"));
        let last = items(&messages["messages"]).pop().unwrap();
        assert_eq!(last["role"], "user");
        assert_eq!(last["content"][0]["tool_use_id"], "a");
        assert_eq!(last["content"][1]["text"], "delegated note");
    }

    // Replays a real client history exported to XWX_REPLAY_HISTORY. Every
    // tool_use must be answered by the next message and every id must exist.
    #[test]
    #[ignore]
    fn replay_real_history_keeps_messages_tool_pairs_valid() {
        let path = std::env::var("XWX_REPLAY_HISTORY").unwrap();
        let raw: Value = serde_json::from_str(
            std::fs::read_to_string(&path)
                .unwrap()
                .trim_start_matches('\u{feff}'),
        )
        .unwrap();
        // A copied Trace record also needs its content database; the log path
        // is the record path with ".failed.json" replaced by ".jsonl".
        let body = if let Some(refs) = raw["_traceContent"]["refs"].as_object() {
            use std::io::Read;
            let db = rusqlite::Connection::open(path.replace(".failed.json", ".content.sqlite"))
                .unwrap();
            let mut record = raw.clone();
            for (pointer, hash) in refs {
                let compressed: Vec<u8> = db
                    .query_row(
                        "SELECT zstd FROM content WHERE hash=?1",
                        [hash.as_str().unwrap()],
                        |row| row.get(0),
                    )
                    .unwrap();
                let mut bytes = vec![];
                zstd::stream::read::Decoder::new(compressed.as_slice())
                    .unwrap()
                    .read_to_end(&mut bytes)
                    .unwrap();
                *record.pointer_mut(pointer).unwrap() = serde_json::from_slice(&bytes).unwrap();
            }
            record["request"]["body"].clone()
        } else {
            raw
        };
        let (out, _) = responses_messages(&body, None).unwrap();
        let turns = items(&out["messages"]);
        for (index, turn) in turns.iter().enumerate() {
            for part in items(&turn["content"]) {
                if part["type"] == "tool_result" {
                    assert!(part["tool_use_id"].is_string(), "message {index}");
                }
                if part["type"] == "tool_use" {
                    let id = &part["id"];
                    let next = turns.get(index + 1).expect("missing result turn");
                    // Results must lead the next message, before any text or image.
                    let leading: Vec<_> = items(&next["content"])
                        .into_iter()
                        .take_while(|p| p["type"] == "tool_result")
                        .collect();
                    assert!(
                        leading.iter().any(|p| p["tool_use_id"] == *id),
                        "message {index} {id}"
                    );
                }
            }
        }
        println!("checked {} messages", turns.len());
    }

    #[test]
    fn additive_and_ttl_usage_reaches_client_without_double_counting() {
        let value = json!({"id":"fixture","model":"fixture","choices":[{"message":{"content":"once"},"finish_reason":"stop"}],"usage":{"prompt_tokens":20,"completion_tokens":5,"cache_read_input_tokens":60,"cache_creation_input_tokens":20,"cache_creation":{"ephemeral_5m_input_tokens":8,"ephemeral_1h_input_tokens":12},"prompt_tokens_details":{"cached_tokens":60},"completion_tokens_details":{"reasoning_tokens":3}}});
        let response = chat_response(&value, &ToolContext::default());
        assert_eq!(response["usage"]["input_tokens"], 100);
        assert_eq!(
            response["usage"]["input_tokens_details"]["cache_write_tokens"],
            20
        );
        assert_eq!(
            response["usage"]["input_tokens_details"]["cache_write_5m_tokens"],
            8
        );
        assert_eq!(
            response["usage"]["input_tokens_details"]["cache_write_1h_tokens"],
            12
        );
        let message = responses_message(&response);
        assert_eq!(message["usage"]["input_tokens"], 20);
        assert_eq!(message["usage"]["cache_creation_input_tokens"], 20);
        assert_eq!(
            message["usage"]["cache_creation"]["ephemeral_1h_input_tokens"],
            12
        );
        let restored = messages_response(&message, &ToolContext::default());
        assert_eq!(restored["usage"]["input_tokens"], 100);
        assert_eq!(restored["usage"]["total_tokens"], 105);
    }

    #[test]
    fn cumulative_stream_usage_merges_nested_details_without_summing() {
        let raw = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"fixture\",\"usage\":{\"input_tokens\":20,\"output_tokens\":1,\"cache_read_input_tokens\":60,\"cache_creation_input_tokens\":20,\"cache_creation\":{\"ephemeral_5m_input_tokens\":8,\"ephemeral_1h_input_tokens\":12}}}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":5,\"cache_creation\":{\"ephemeral_1h_input_tokens\":12}}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
        let value = collapse_sse(raw, "anthropic-messages", "fixture").unwrap();
        let normalized = super::super::trace_usage::normalize(&value, "messages");
        assert_eq!(normalized["cacheCreation5mTokens"], 8);
        assert_eq!(normalized["cacheCreation1hTokens"], 12);
        assert_eq!(normalized["outputTokens"], 5);
        assert_eq!(normalized["totalTokens"], 105);
    }
    #[test]
    fn converted_usage_is_consumable_without_replaying_completed_output() {
        let mut response = json!({"id":"fixture","model":"fixture","choices":[{"message":{"content":"once"},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":4}});
        let context = ToolContext::default();
        let converted = chat_response(&response, &context);
        assert_eq!(
            converted["usage"]["output_tokens_details"]["reasoning_tokens"],
            0
        );
        assert_eq!(
            converted["usage"]["input_tokens_details"]["cached_tokens"],
            0
        );
        response["usage"]["completion_tokens_details"] =
            json!({"reasoning_tokens":3,"accepted_prediction_tokens":1});
        let converted = chat_response(&response, &context);
        assert_eq!(
            converted["usage"]["output_tokens_details"]["reasoning_tokens"],
            3
        );
        assert_eq!(
            converted["usage"]["output_tokens_details"]["accepted_prediction_tokens"],
            1
        );
        assert_eq!(converted["usage"]["total_tokens"], 14);
        let partial_responses = json!({"id":"resp_1","model":"fixture","status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"ok"}]}],"usage":{"input_tokens":120,"output_tokens":8,"total_tokens":128}});
        let msg = responses_message(&partial_responses);
        assert_eq!(msg["usage"]["input_tokens"], 120);
        assert_eq!(msg["usage"]["output_tokens"], 8);
        assert!(msg["usage"].get("cache_read_input_tokens").is_none());
        assert!(msg["usage"].get("cache_creation_input_tokens").is_none());
        for usage in [
            json!({"input_tokens":0,"output_tokens":0,"credit":0.29,"usage_unreported":true}),
            json!({"input_tokens":0,"output_tokens":0,"credit":0.29,"usage_unreported":true,"context_usage_percentage":2.2463,"context_window":1000000}),
        ] {
            let unreported_kiro = json!({"id":"msg_1","model":"claude-opus-5.5","stop_reason":"end_turn","content":[{"type":"text","text":"ok"}],"usage":usage});
            let kiro_converted = messages_response(&unreported_kiro, &context);
            assert_eq!(kiro_converted["usage"]["input_tokens"], 0);
            assert_eq!(kiro_converted["usage"]["output_tokens"], 0);
            assert_eq!(kiro_converted["usage"]["total_tokens"], 0);
            assert_eq!(
                kiro_converted["usage"]["input_tokens_details"]["cached_tokens"],
                0
            );
        }
    }

    #[test]
    fn anthropic_refusal_sse_preserves_stop_details_and_fails_validation() {
        let raw = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_refusal_demo\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-opus-5-5\",\"content\":[],\"stop_reason\":null,\"stop_sequence\":null,\"stop_details\":null,\"usage\":{\"input_tokens\":100,\"output_tokens\":0}}}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"refusal\",\"stop_sequence\":null,\"stop_details\":{\"type\":\"refusal\",\"category\":\"reasoning_extraction\",\"explanation\":\"This request was blocked as it seems to violate Anthropic's Terms of Service.\"}},\"usage\":{\"output_tokens\":0}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );
        let collapsed = collapse_sse(raw, "anthropic-messages", "claude-opus-5-5").unwrap();
        assert_eq!(collapsed["stop_reason"], "refusal");
        assert_eq!(
            collapsed["stop_details"]["category"],
            "reasoning_extraction"
        );
        assert_eq!(
            collapsed["stop_details"]["explanation"],
            "This request was blocked as it seems to violate Anthropic's Terms of Service."
        );
        let error = validate_response(&collapsed, "anthropic-messages").unwrap_err();
        assert!(error.contains("reasoning_extraction"), "error={error}");
        assert!(error.contains("Terms of Service"), "error={error}");

        // Refusal without stop_details must still fail instead of becoming completed.
        let bare = json!({"id":"msg_bare","model":"claude-opus-5-5","content":[],"stop_reason":"refusal","usage":{"input_tokens":10,"output_tokens":0}});
        let bare_err = validate_response(&bare, "anthropic-messages").unwrap_err();
        assert!(bare_err.contains("refusal"), "bare_err={bare_err}");
    }

    #[test]
    fn anthropic_refusal_with_partial_text_marks_response_incomplete_content_filter() {
        let partial = json!({
            "id": "msg_partial_refusal",
            "model": "claude-opus-5-5",
            "content": [{"type": "text", "text": "Partial answer before filter"}],
            "stop_reason": "refusal",
            "stop_details": {"type": "refusal", "category": "safety", "explanation": "Blocked mid-stream"},
            "usage": {"input_tokens": 50, "output_tokens": 8}
        });
        assert!(validate_response(&partial, "anthropic-messages").is_ok());
        let converted = messages_response(&partial, &ToolContext::default());
        assert_eq!(converted["status"], "incomplete");
        assert_eq!(converted["incomplete_details"]["reason"], "content_filter");
        let trace_err = refusal_trace_error(&partial, "anthropic-messages").unwrap();
        assert!(trace_err.contains("safety"));
        assert!(trace_err.contains("Blocked mid-stream"));
    }

    #[test]
    fn chat_completions_content_filter_empty_fails_and_partial_marks_incomplete() {
        let empty_filtered = json!({
            "id": "chatcmpl_filter",
            "model": "gpt-5",
            "choices": [{
                "message": {"role": "assistant", "content": "", "refusal": "Policy violation"},
                "finish_reason": "content_filter"
            }]
        });
        let err = validate_response(&empty_filtered, "chat-completions").unwrap_err();
        assert!(err.contains("content_filter"), "err={err}");
        assert!(err.contains("Policy violation"), "err={err}");

        let partial_filtered = json!({
            "id": "chatcmpl_partial",
            "model": "gpt-5",
            "choices": [{
                "message": {"role": "assistant", "content": "Hello"},
                "finish_reason": "content_filter"
            }]
        });
        assert!(validate_response(&partial_filtered, "chat-completions").is_ok());
        let converted = chat_response(&partial_filtered, &ToolContext::default());
        assert_eq!(converted["status"], "incomplete");
        assert_eq!(converted["incomplete_details"]["reason"], "content_filter");
    }
}
