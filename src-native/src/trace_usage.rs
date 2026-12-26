//! Provider counters stay distinct from their wire format. In particular,
//! Providers can send additive Anthropic counters on a Chat Completions route.
use serde_json::{json, Value};

fn first(values: &[&Value]) -> Option<u64> {
    let valid: Vec<u64> = values
        .iter()
        .filter_map(|v| {
            v.as_u64().or_else(|| {
                v.as_str().and_then(|s| {
                    let s = s.trim();
                    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
                        s.parse().ok()
                    } else {
                        None
                    }
                })
            })
        })
        .filter(|v| *v <= 9_007_199_254_740_991)
        .collect();
    valid
        .iter()
        .copied()
        .find(|v| *v > 0)
        .or_else(|| valid.first().copied())
}
fn add(a: u64, b: u64) -> Option<u64> {
    a.checked_add(b).filter(|v| *v <= 9_007_199_254_740_991)
}
fn positive(primary: Option<u64>, mirror: Option<u64>) -> Option<u64> {
    if primary.unwrap_or(0) > 0 {
        primary
    } else {
        mirror.or(primary)
    }
}
fn kiro_context_total(u: &Value) -> Option<u64> {
    let pct = u["context_usage_percentage"]
        .as_f64()
        .filter(|n| n.is_finite() && *n > 0.0)?;
    let window = first(&[&u["context_window"]]).filter(|&n| n > 0)?;
    let raw = (window as f64) * pct / 100.0;
    if !raw.is_finite() || raw <= 0.0 || raw > 9_007_199_254_740_991.0 {
        return None;
    }
    let total = raw.round() as u64;
    (total > 0 && total <= 9_007_199_254_740_991).then_some(total)
}
pub(super) fn normalize(value: &Value, wire: &str) -> Value {
    normalize_for_request(value, wire, &Value::Null)
}
fn gemini(value: &Value, request: &Value) -> Value {
    // Gemini's total is prompt + tool-use prompt + candidates + thoughts.
    // Prompt already includes cached tokens; thoughts are part of billed output.
    // Stored evidence wraps the same native object as `usage`.
    let raw = if value["usageMetadata"].is_object() {
        &value["usageMetadata"]
    } else {
        &value["usage"]
    };
    if ![
        "promptTokenCount",
        "candidatesTokenCount",
        "thoughtsTokenCount",
        "toolUsePromptTokenCount",
        "cachedContentTokenCount",
        "totalTokenCount",
    ]
    .iter()
    .any(|key| raw.get(*key).is_some())
    {
        // No usage was received (for example, failure before HTTP headers).
        // A free implicit cache write is not evidence of a known zero charge.
        return json!({"incompleteFields":["input","cacheRead","cacheWrite","output","total"]});
    }
    let mut invalid = vec![];
    let mut counter = |key: &str, field: &'static str| {
        let supplied = raw.get(key);
        let count = supplied
            .and_then(Value::as_u64)
            .filter(|n| *n <= 9_007_199_254_740_991);
        if supplied.is_some() && count.is_none() {
            invalid.push(field);
        }
        count
    };
    let prompt = counter("promptTokenCount", "input");
    let candidates = counter("candidatesTokenCount", "output");
    let mut thoughts = counter("thoughtsTokenCount", "reasoning");
    let mut tool_prompt = counter("toolUsePromptTokenCount", "toolUsePrompt");
    let mut defaults = vec![];
    // The field is omitted when no cached prefix was used.
    let read = if raw.get("cachedContentTokenCount").is_none() && prompt.is_some() {
        defaults.push("cacheRead");
        Some(0)
    } else {
        counter("cachedContentTokenCount", "cacheRead")
    };
    let explicit_total = counter("totalTokenCount", "total");
    let mut derived = vec![];
    // Missing counters are unknown. Derive only a unique nonnegative solution,
    // never replace a present invalid/null counter or assume thinking is free.
    if let Some(rest) = prompt
        .zip(candidates)
        .and_then(|(p, c)| add(p, c))
        .zip(explicit_total)
        .and_then(|(base, total)| total.checked_sub(base))
    {
        if thoughts.is_none() && raw.get("thoughtsTokenCount").is_none() {
            if let Some(count) = tool_prompt.and_then(|t| rest.checked_sub(t)) {
                thoughts = Some(count);
                derived.push("reasoning");
            }
        }
        if tool_prompt.is_none() && raw.get("toolUsePromptTokenCount").is_none() {
            if let Some(count) = thoughts.and_then(|t| rest.checked_sub(t)) {
                tool_prompt = Some(count);
                derived.push("toolUsePrompt");
            }
        }
        if rest == 0
            && thoughts.is_none()
            && tool_prompt.is_none()
            && raw.get("thoughtsTokenCount").is_none()
            && raw.get("toolUsePromptTokenCount").is_none()
        {
            thoughts = Some(0);
            tool_prompt = Some(0);
            derived.extend(["reasoning", "toolUsePrompt"]);
        }
    }
    let input = prompt.zip(tool_prompt).and_then(|(p, t)| add(p, t));
    let output = candidates.zip(thoughts).and_then(|(c, t)| add(c, t));
    if prompt.zip(tool_prompt).is_some() && input.is_none() {
        invalid.push("input");
    }
    if candidates.zip(thoughts).is_some() && output.is_none() {
        invalid.push("output");
    }
    let computed_total = input.zip(output).and_then(|(i, o)| add(i, o));
    if input.zip(output).is_some() && computed_total.is_none() {
        invalid.push("total");
    }
    let minimum_total = [prompt, candidates, thoughts, tool_prompt]
        .into_iter()
        .flatten()
        .try_fold(0, add);
    if explicit_total
        .zip(computed_total)
        .is_some_and(|(a, b)| a != b)
        || minimum_total.is_none()
        || minimum_total
            .zip(explicit_total)
            .is_some_and(|(minimum, total)| minimum > total)
    {
        invalid.push("total");
    }
    if read.zip(prompt).is_some_and(|(cache, p)| cache > p) {
        invalid.push("cacheRead");
    }
    let uncached = input.zip(read).and_then(|(i, r)| {
        if read.zip(prompt).is_some_and(|(cache, p)| cache > p) {
            None
        } else {
            i.checked_sub(r)
        }
    });
    let total = if raw.get("totalTokenCount").is_some() {
        explicit_total
    } else {
        if computed_total.is_some() {
            derived.push("total");
        }
        computed_total
    };
    // generateContent never writes cache tokens: implicit caching is free and
    // explicit caches are created by cachedContents. Only a request that names
    // an explicit cache keeps storage cost unknown.
    let explicit_cache = request.get("cachedContent").is_some_and(|v| !v.is_null());
    let mut missing = if explicit_cache {
        vec!["cacheWrite"]
    } else {
        vec![]
    };
    for (field, known) in [
        ("input", uncached.is_some()),
        ("cacheRead", read.is_some()),
        ("output", output.is_some()),
        ("reasoning", thoughts.is_some()),
        ("toolUsePrompt", tool_prompt.is_some()),
        ("total", total.is_some()),
    ] {
        if !known {
            missing.push(field);
        }
    }
    invalid.sort_unstable();
    invalid.dedup();
    let mut normalized = json!({"inputTokens":input,"inputUncachedTokens":uncached,"inputTotalTokens":input,"outputTokens":output,"cacheReadTokens":read,"cacheCreationTokens":if explicit_cache { Value::Null } else { json!(0) },"cacheCreation5mTokens":null,"cacheCreation1hTokens":null,"reasoningTokens":thoughts,"toolUsePromptTokens":tool_prompt,"totalTokens":total,"inputIncludesCache":true,"incompleteFields":missing});
    if !explicit_cache {
        defaults.push("cacheWrite");
    }
    if !defaults.is_empty() {
        normalized["optionalDefaults"] = json!(defaults);
    }
    if !invalid.is_empty() {
        normalized["invalidFields"] = json!(invalid);
    }
    if !derived.is_empty() {
        normalized["derivedFields"] = json!(derived);
    }
    normalized
}
pub(super) fn normalize_for_request(value: &Value, wire: &str, request: &Value) -> Value {
    if wire == "gemini" {
        return gemini(value, request);
    }
    let u = &value["usage"];
    if !u.is_object() {
        return json!({"incompleteFields":["input","cacheRead","cacheWrite","output","total"]});
    }
    let details = [
        "prompt_tokens_details",
        "input_tokens_details",
        "input_token_details",
    ]
    .iter()
    .find_map(|k| u.get(*k).filter(|v| v.is_object()))
    .unwrap_or(&Value::Null);
    let output_details = [
        "completion_tokens_details",
        "output_tokens_details",
        "output_token_details",
    ]
    .iter()
    .find_map(|k| u.get(*k).filter(|v| v.is_object()))
    .unwrap_or(&Value::Null);
    let creation = &u["cache_creation"];
    let mut input = first(&[
        &u["input_tokens"],
        &u["prompt_tokens"],
        &u["input"],
        &u["prompt"],
    ]);
    let mut output = first(&[
        &u["output_tokens"],
        &u["completion_tokens"],
        &u["output"],
        &u["completion"],
    ]);
    let mut five = first(&[
        &creation["ephemeral_5m_input_tokens"],
        &details["cache_write_5m_tokens"],
        &u["claude_cache_creation_5_m_tokens"],
    ]);
    let mut hour = first(&[
        &creation["ephemeral_1h_input_tokens"],
        &details["cache_write_1h_tokens"],
        &u["claude_cache_creation_1_h_tokens"],
    ]);
    let split = five.zip(hour).and_then(|(a, b)| add(a, b));
    // A lone TTL counter is sufficient only when an explicit write total lets
    // us derive its complement. Never call an omitted hour counter zero.
    let top_write = first(&[
        &u["cache_creation_input_tokens"],
        &u["cache_creation_tokens"],
        &u["cacheCreationTokens"],
        &creation["input_tokens"],
        &creation["tokens"],
    ])
    .or(split);
    let detail_write = first(&[
        &details["cache_creation_tokens"],
        &details["cache_creation_input_tokens"],
        &details["cache_write_tokens"],
    ]);
    let additive = ["messages", "anthropic-messages"].contains(&wire)
        || u.get("cache_creation_input_tokens").is_some()
        || u.get("cache_creation_tokens").is_some()
        || creation.is_object();
    let detail_read = first(&[
        &details["cached_tokens"],
        &details["cache_read_tokens"],
        &details["cache_read_input_tokens"],
    ]);
    let top_read = first(&[
        &u["cache_read_input_tokens"],
        &u["cache_read_tokens"],
        &u["cacheReadTokens"],
        &u["prompt_cache_hit_tokens"],
        &u["cached_tokens"],
    ]);
    let mut read = if additive {
        positive(top_read, detail_read)
    } else {
        positive(detail_read, top_read)
    };
    let mut write = if additive {
        positive(top_write, detail_write)
    } else {
        positive(detail_write, top_write)
    };
    let supplied = |values: &[&Value]| values.iter().any(|v| !v.is_null());
    let usage_unreported = u["usage_unreported"] == true
        || u["cache_unknown"] == true
        || (["messages", "anthropic-messages"].contains(&wire)
            && u["credit"].is_number()
            && read.is_none()
            && write.is_none());
    if usage_unreported {
        if let Some(total) = kiro_context_total(u) {
            return json!({
                "totalTokens": total,
                "incompleteFields": ["input", "cacheRead", "cacheWrite", "output"]
            });
        }
        return json!({"incompleteFields":["input","cacheRead","cacheWrite","output","total"]});
    }
    let optional = [
        "chat-completions",
        "openai-chat-completions",
        "messages",
        "anthropic-messages",
    ]
    .contains(&wire)
        && (input.is_some() || output.is_some());
    // Qwen native Responses publishes complete Chat-shaped billing details.
    // Its omitted write counter follows that optional schema, not OpenAI's
    // required write schema. Validate every detail and the outer totals first.
    let chat_billing_details = ["responses", "openai-responses"].contains(&wire)
        && input.is_some()
        && output.is_some()
        && read.is_some()
        && u["x_details"].as_array().is_some_and(|parts| {
            !parts.is_empty()
                && parts.iter().all(|part| {
                    part["x_billing_type"] == "response_api"
                        && [
                            &part["input_tokens"],
                            &part["output_tokens"],
                            &part["prompt_tokens_details"]["cached_tokens"],
                        ]
                        .iter()
                        .all(|value| value.as_u64().is_some_and(|n| n <= 9_007_199_254_740_991))
                        && [
                            "cache_write_tokens",
                            "cache_creation_tokens",
                            "cache_creation_input_tokens",
                            "cacheCreationTokens",
                            "cache_creation",
                            "cache_write_5m_tokens",
                            "cache_write_1h_tokens",
                            "claude_cache_creation_5_m_tokens",
                            "claude_cache_creation_1_h_tokens",
                        ]
                        .iter()
                        .all(|key| {
                            part.get(*key).is_none()
                                && part["prompt_tokens_details"].get(*key).is_none()
                        })
                })
                && parts
                    .iter()
                    .try_fold(0, |sum, p| add(sum, p["input_tokens"].as_u64()?))
                    == input
                && parts
                    .iter()
                    .try_fold(0, |sum, p| add(sum, p["output_tokens"].as_u64()?))
                    == output
                && parts.iter().try_fold(0, |sum, p| {
                    add(sum, p["prompt_tokens_details"]["cached_tokens"].as_u64()?)
                }) == read
        });
    let mut defaults = vec![];
    let mut derived = vec![];
    if optional
        && read.is_none()
        && !supplied(&[
            &details["cached_tokens"],
            &details["cache_read_tokens"],
            &details["cache_read_input_tokens"],
            &u["cache_read_input_tokens"],
            &u["cache_read_tokens"],
            &u["cacheReadTokens"],
            &u["prompt_cache_hit_tokens"],
            &u["cached_tokens"],
        ])
    {
        read = Some(0);
        defaults.push("cacheRead");
    }
    if (optional || chat_billing_details)
        && write.is_none()
        && !supplied(&[
            &u["cache_creation_input_tokens"],
            &u["cache_creation_tokens"],
            &u["cacheCreationTokens"],
            &creation["input_tokens"],
            &creation["tokens"],
            &details["cache_creation_tokens"],
            &details["cache_creation_input_tokens"],
            &details["cache_write_tokens"],
            &creation["ephemeral_5m_input_tokens"],
            &creation["ephemeral_1h_input_tokens"],
            &details["cache_write_5m_tokens"],
            &details["cache_write_1h_tokens"],
            &u["claude_cache_creation_5_m_tokens"],
            &u["claude_cache_creation_1_h_tokens"],
        ])
    {
        write = Some(0);
        defaults.push("cacheWrite");
    }
    if let Some(total) = write {
        if five.is_none() {
            five = hour.and_then(|h| total.checked_sub(h));
        }
        if hour.is_none() {
            hour = five.and_then(|f| total.checked_sub(f));
        }
    }
    fn hour_requested(value: &Value) -> bool {
        value["cache_control"]["ttl"] == "1h"
            || match value {
                Value::Object(fields) => fields.values().any(hour_requested),
                Value::Array(values) => values.iter().any(hour_requested),
                _ => false,
            }
    }
    if additive
        && write.is_some_and(|n| n > 0)
        && five.is_none()
        && hour.is_none()
        && request.is_object()
        && !hour_requested(request)
    {
        five = write;
        hour = Some(0);
        derived.push("cacheWriteTtl");
    }
    let cache = add(read.unwrap_or(0), write.unwrap_or(0));
    let explicit_total = first(&[&u["total_tokens"], &u["total"]]);
    if let Some((total, cache)) = explicit_total
        .zip(cache)
        .filter(|_| read.is_some() && write.is_some())
    {
        if let Some(known_output) = output.filter(|_| {
            input.is_none()
                && !supplied(&[
                    &u["input_tokens"],
                    &u["prompt_tokens"],
                    &u["input"],
                    &u["prompt"],
                ])
        }) {
            input = total
                .checked_sub(known_output)
                .and_then(|n| n.checked_sub(if additive { cache } else { 0 }));
            if input.is_some() {
                derived.push("input");
            }
        }
        if let Some(known_input) = input.filter(|_| {
            output.is_none()
                && !supplied(&[
                    &u["output_tokens"],
                    &u["completion_tokens"],
                    &u["output"],
                    &u["completion"],
                ])
        }) {
            output = total
                .checked_sub(known_input)
                .and_then(|n| n.checked_sub(if additive { cache } else { 0 }));
            if output.is_some() {
                derived.push("output");
            }
        }
    }
    let uncached = if additive {
        input
    } else {
        input.zip(cache).and_then(|(i, c)| i.checked_sub(c))
    };
    let input_total = if additive {
        input.zip(cache).and_then(|(i, c)| add(i, c))
    } else {
        input
    };
    let total = explicit_total.or_else(|| input_total.zip(output).and_then(|(i, o)| add(i, o)));
    let reasoning = first(&[
        &u["reasoning_tokens"],
        &output_details["reasoning_tokens"],
        &output_details["reasoning"],
        &output_details["thinking_tokens"],
        &u["thinking_tokens"],
    ]);
    let mut missing = vec![];
    if uncached.is_none() {
        missing.push("input");
    }
    if read.is_none() {
        missing.push("cacheRead");
    }
    if write.is_none() {
        missing.push("cacheWrite");
    }
    if output.is_none() {
        missing.push("output");
    }
    if total.is_none() {
        missing.push("total");
    }
    let mut normalized = json!({"inputTokens":input,"inputUncachedTokens":uncached,"inputTotalTokens":input_total,"outputTokens":output,"cacheReadTokens":read,"cacheCreationTokens":write,"cacheCreation5mTokens":five,"cacheCreation1hTokens":hour,"reasoningTokens":reasoning,"totalTokens":total,"inputIncludesCache":!additive,"incompleteFields":missing});
    if !defaults.is_empty() {
        normalized["optionalDefaults"] = json!(defaults);
    }
    if !derived.is_empty() {
        normalized["derivedFields"] = json!(derived);
    }
    if five
        .zip(hour)
        .zip(write)
        .is_some_and(|((f, h), w)| f.checked_add(h) != Some(w))
    {
        normalized["invalidFields"] = json!(["cacheWriteTtl"]);
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gemini_usage_keeps_cache_and_thoughts_distinct_without_double_counting() {
        let value = json!({"usageMetadata":{"promptTokenCount":100,"cachedContentTokenCount":40,"candidatesTokenCount":20,"thoughtsTokenCount":10,"toolUsePromptTokenCount":5,"totalTokenCount":135}});
        let got = normalize(&value, "gemini");
        for (key, n) in [
            ("inputTokens", 105),
            ("inputTotalTokens", 105),
            ("inputUncachedTokens", 65),
            ("outputTokens", 30),
            ("reasoningTokens", 10),
            ("cacheReadTokens", 40),
            ("toolUsePromptTokens", 5),
            ("totalTokens", 135),
        ] {
            assert_eq!(got[key], json!(n), "{key}");
        }
        assert_eq!(got["incompleteFields"], json!([]));
        assert_eq!(got["cacheCreationTokens"], 0);
        assert_eq!(got["optionalDefaults"], json!(["cacheWrite"]));
        assert!(got["invalidFields"].is_null());
        let explicit = normalize_for_request(
            &value,
            "gemini",
            &json!({"cachedContent":"cachedContents/fixture"}),
        );
        assert_eq!(explicit["incompleteFields"], json!(["cacheWrite"]));
        assert!(explicit["cacheCreationTokens"].is_null());
        let stored = normalize(
            &json!({"usage":{"promptTokenCount":10,"candidatesTokenCount":2,"totalTokenCount":12}}),
            "gemini",
        );
        assert_eq!(stored["cacheReadTokens"], 0);
        assert_eq!(stored["inputUncachedTokens"], 10);
        assert_eq!(
            stored["optionalDefaults"],
            json!(["cacheRead", "cacheWrite"])
        );
    }
    #[test]
    fn gemini_missing_counters_are_derived_only_when_uniquely_determined() {
        let got = normalize(
            &json!({"usageMetadata":{"promptTokenCount":100,"cachedContentTokenCount":0,"candidatesTokenCount":20,"thoughtsTokenCount":10,"totalTokenCount":130}}),
            "gemini",
        );
        assert_eq!(got["toolUsePromptTokens"], 0);
        assert_eq!(got["outputTokens"], 30);
        assert_eq!(got["derivedFields"], json!(["toolUsePrompt"]));
        let got = normalize(
            &json!({"usageMetadata":{"promptTokenCount":100,"cachedContentTokenCount":0,"candidatesTokenCount":20,"totalTokenCount":130}}),
            "gemini",
        );
        assert!(got["toolUsePromptTokens"].is_null());
        assert!(got["reasoningTokens"].is_null());
        assert!(got["outputTokens"].is_null());
        assert_eq!(got["totalTokens"], 130);
        let got = normalize(
            &json!({"usageMetadata":{"promptTokenCount":100,"cachedContentTokenCount":0,"candidatesTokenCount":20,"totalTokenCount":120}}),
            "gemini",
        );
        assert_eq!(got["reasoningTokens"], 0);
        assert_eq!(got["toolUsePromptTokens"], 0);
        assert_eq!(got["outputTokens"], 20);
        let got = normalize(
            &json!({"usageMetadata":{"promptTokenCount":100,"cachedContentTokenCount":0,"candidatesTokenCount":20,"thoughtsTokenCount":10,"toolUsePromptTokenCount":5}}),
            "gemini",
        );
        assert_eq!(got["totalTokens"], 135);
        assert_eq!(got["derivedFields"], json!(["total"]));
    }
    #[test]
    fn gemini_invalid_or_inconsistent_usage_cannot_be_replaced_with_zero() {
        let raw = json!({"promptTokenCount":100,"cachedContentTokenCount":0,"candidatesTokenCount":20,"thoughtsTokenCount":10,"toolUsePromptTokenCount":0,"totalTokenCount":130});
        for bad in [
            json!(null),
            json!(-1),
            json!(1.5),
            json!("10"),
            json!(9007199254740992u64),
        ] {
            let mut value = raw.clone();
            value["thoughtsTokenCount"] = bad;
            let got = normalize(&json!({"usageMetadata":value}), "gemini");
            assert!(got["reasoningTokens"].is_null());
            assert!(got["outputTokens"].is_null());
            assert!(got["invalidFields"]
                .as_array()
                .unwrap()
                .contains(&json!("reasoning")));
        }
        let mut wrong = raw.clone();
        wrong["totalTokenCount"] = json!(1);
        assert!(
            normalize(&json!({"usageMetadata":wrong}), "gemini")["invalidFields"]
                .as_array()
                .unwrap()
                .contains(&json!("total"))
        );
        let mut wrong = raw;
        wrong["cachedContentTokenCount"] = json!(101);
        let got = normalize(&json!({"usageMetadata":wrong}), "gemini");
        assert!(got["inputUncachedTokens"].is_null());
        assert!(got["invalidFields"]
            .as_array()
            .unwrap()
            .contains(&json!("cacheRead")));
        let got = normalize(
            &json!({"usage":{"input_tokens":1,"output_tokens":1}}),
            "gemini",
        );
        assert!(got["inputTokens"].is_null());
        assert!(got["outputTokens"].is_null());
        assert!(got["totalTokens"].is_null());
    }
    #[test]
    fn shared_usage_corpus() {
        let cases: Vec<Value> = serde_json::from_str(include_str!(
            "../../tools/shared-core/trace-usage-cases.json"
        ))
        .unwrap();
        for case in cases {
            let got = normalize_for_request(
                &json!({"usage":case["raw"]}),
                case["wire"].as_str().unwrap(),
                &case["request"],
            );
            for (key, expected) in case["expected"].as_object().unwrap() {
                assert_eq!(&got[key], expected, "{} / {}", case["name"], key);
            }
        }
    }
    #[test]
    fn unreported_kiro_usage_stays_unknown_without_estimates() {
        for raw in [
            json!({"input_tokens":0,"output_tokens":0,"credit":0.29,"usage_unreported":true}),
            json!({"input_tokens":12975,"output_tokens":33,"credit":0.29}),
        ] {
            let got = normalize(&json!({"usage":raw}), "anthropic-messages");
            assert!(got["inputTotalTokens"].is_null());
            assert!(got["outputTokens"].is_null());
            assert!(got["totalTokens"].is_null());
            assert!(got["cacheReadTokens"].is_null());
            assert!(got["cacheCreationTokens"].is_null());
            assert_eq!(
                got["incompleteFields"],
                json!(["input", "cacheRead", "cacheWrite", "output", "total"])
            );
        }
        let reported = normalize(
            &json!({"usage":{"input_tokens":200,"output_tokens":33,"cache_read_input_tokens":12775,"cache_creation_input_tokens":0,"credit":0.14}}),
            "anthropic-messages",
        );
        assert_eq!(reported["cacheReadTokens"], 12775);
        assert_eq!(reported["inputTotalTokens"], 12975);
        assert_eq!(reported["incompleteFields"], json!([]));
    }
    #[test]
    fn unreported_kiro_usage_derives_only_total_tokens_from_context_window() {
        let got = normalize(
            &json!({"usage":{"input_tokens":0,"output_tokens":0,"credit":0.306,"usage_unreported":true,"context_usage_percentage":2.2463,"context_window":1000000}}),
            "anthropic-messages",
        );
        assert_eq!(got["totalTokens"], 22463);
        assert!(got["inputTotalTokens"].is_null());
        assert!(got["inputUncachedTokens"].is_null());
        assert!(got["outputTokens"].is_null());
        assert!(got["cacheReadTokens"].is_null());
        assert!(got["cacheCreationTokens"].is_null());
        assert_eq!(
            got["incompleteFields"],
            json!(["input", "cacheRead", "cacheWrite", "output"])
        );
        for missing in [
            json!({"input_tokens":0,"output_tokens":0,"credit":0.29,"usage_unreported":true,"context_usage_percentage":2.2463}),
            json!({"input_tokens":0,"output_tokens":0,"credit":0.29,"usage_unreported":true,"context_usage_percentage":0.0,"context_window":1000000}),
            json!({"input_tokens":0,"output_tokens":0,"credit":0.29,"usage_unreported":true,"context_usage_percentage":-1.0,"context_window":1000000}),
            json!({"input_tokens":0,"output_tokens":0,"credit":0.29,"usage_unreported":true,"context_usage_percentage":2.2463,"context_window":0}),
        ] {
            let empty = normalize(&json!({"usage":missing}), "anthropic-messages");
            assert!(empty["totalTokens"].is_null());
            assert_eq!(
                empty["incompleteFields"],
                json!(["input", "cacheRead", "cacheWrite", "output", "total"])
            );
        }
    }
}
