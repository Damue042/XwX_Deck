//! Cache stable prefixes on requests translated to Anthropic Messages.
use serde_json::{json, Value};

pub(super) fn apply(body: &mut Value) {
    // Native caller marks (including automatic caching and TTLs) are caller-owned.
    fn marked(value: &Value) -> bool {
        match value {
            Value::Object(fields) => {
                fields.contains_key("cache_control") || fields.values().any(marked)
            }
            Value::Array(values) => values.iter().any(marked),
            _ => false,
        }
    }
    if marked(body) {
        return;
    }
    fn mark(value: &mut Value) {
        value["cache_control"] = json!({"type":"ephemeral"});
    }
    if let Some(last) = body["tools"].as_array_mut().and_then(|a| a.last_mut()) {
        mark(last);
    }
    if let Some(system) = body["system"].as_str() {
        body["system"] = json!([{"type":"text","text":system}]);
    }
    if let Some(last) = body["system"].as_array_mut().and_then(|a| a.last_mut()) {
        mark(last);
    }
    let Some(messages) = body["messages"].as_array_mut() else {
        return;
    };
    fn mark_message(message: &mut Value) {
        if let Some(block) = message["content"].as_array_mut().and_then(|parts| {
            parts
                .iter_mut()
                .rev()
                .find(|p| !matches!(p["type"].as_str(), Some("thinking" | "redacted_thinking")))
        }) {
            mark(block);
        }
    }
    // The next turn can read this full prefix, including the latest tool results.
    if let Some(last) = messages.last_mut() {
        mark_message(last);
    }
    // Keep an older anchor for tool turns beyond Anthropic's 20-block lookback.
    if let Some(prior) = messages
        .iter_mut()
        .rev()
        .filter(|m| m["role"] == "user")
        .nth(1)
    {
        mark_message(prior);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_stable_prefix_and_tool_results_without_changing_content() {
        let mut body = json!({"system":"fixed","tools":[{"name":"read"}],"messages":[
            {"role":"user","content":[{"type":"text","text":"first"}]},
            {"role":"assistant","content":[{"type":"tool_use","id":"call"}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"call","content":"result"}]}
        ]});
        apply(&mut body);
        for pointer in [
            "/tools/0",
            "/system/0",
            "/messages/0/content/0",
            "/messages/2/content/0",
        ] {
            assert_eq!(
                body.pointer(pointer).unwrap()["cache_control"],
                json!({"type":"ephemeral"})
            );
        }
        assert_eq!(body["messages"][2]["content"][0]["content"], "result");
        let once = body.clone();
        apply(&mut body);
        assert_eq!(body, once);
    }

    #[test]
    fn preserves_existing_cache_policy_and_never_marks_thinking() {
        let mut body = json!({"cache_control":{"type":"ephemeral","ttl":"1h"},"system":"fixed"});
        let original = body.clone();
        apply(&mut body);
        assert_eq!(body, original);
        let mut body = json!({"messages":[{"role":"assistant","content":[{"type":"text","text":"answer"},{"type":"thinking","thinking":"private"}]}]});
        apply(&mut body);
        assert!(body["messages"][0]["content"][0]["cache_control"].is_object());
        assert!(body["messages"][0]["content"][1]["cache_control"].is_null());
    }
}
