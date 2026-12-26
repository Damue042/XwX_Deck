//! Connection-scoped catalogs retain identity and endpoint membership;
//! capabilities retain their own provenance across cache and client publication.
use super::*;
use std::collections::BTreeMap;
use std::sync::OnceLock;
#[path = "catalog_compatibility.rs"]
mod compatibility;
#[path = "catalog_metadata.rs"]
pub(super) mod metadata;

const FIELDS: &[&str] = &[
    "contextWindow",
    "maxOutputTokens",
    "vision",
    "reasoning",
    "toolCalling",
    "structuredOutput",
    "interleavedThinking",
    "inputModalities",
];
const CATALOG_TIMEOUT: Duration = Duration::from_secs(12);

async fn send_catalog_page(
    request: reqwest::RequestBuilder,
    kind: &str,
    retry_transient: bool,
) -> Result<reqwest::Response> {
    let retry = retry_transient.then(|| request.try_clone()).flatten();
    let started = std::time::Instant::now();
    let mut result = request.send().await;
    if let Some(retry) = retry {
        let transient = match &result {
            Ok(response) => matches!(response.status().as_u16(), 502..=504),
            Err(error) => error.is_request() && !error.is_timeout() && !error.is_builder(),
        };
        let delay = Duration::from_millis(200);
        if transient && started.elapsed() + delay < CATALOG_TIMEOUT {
            tokio::time::sleep(delay).await;
            let remaining = CATALOG_TIMEOUT.saturating_sub(started.elapsed());
            if !remaining.is_zero() {
                result = retry.timeout(remaining).send().await;
            }
        }
    }
    result.map_err(|error| {
        let reason = if error.is_timeout() {
            "目录请求超时"
        } else if error.is_builder() {
            "目录请求构造失败"
        } else {
            "目录网络请求失败"
        };
        if kind.is_empty() {
            reason.into()
        } else {
            format!("{kind} {reason}")
        }
    })
}
// The model's service capacity and Codex's current operational default are
// different facts. Never hard-code the client's default for future models.
fn codex_window(entry: &Value, native: Option<&Value>) -> u64 {
    let capacity = entry["contextWindow"]
        .as_u64()
        .filter(|n| *n > 0 && entry["capabilitySources"]["contextWindow"] != "fallback");
    let recommended = entry["recommendedContextWindow"]
        .as_u64()
        .filter(|n| *n > 0);
    let live = entry["nativeCodexContextWindow"]
        .as_u64()
        .filter(|n| *n > 0);
    if let Some(window) = recommended.or(live).or_else(|| {
        native
            .and_then(|row| row["context_window"].as_u64())
            .filter(|n| *n > 0)
    }) {
        return capacity.map_or(window, |limit| window.min(limit));
    }
    let id = normalize_id(text(entry, "id"));
    let gpt = id.rsplit('/').next().unwrap_or(&id).starts_with("gpt-");
    capacity.map_or(262144, |limit| if gpt { limit.min(262144) } else { limit })
}

fn ensure_codex_instructions(row: &mut Value) {
    if row["base_instructions"].is_string()
        || row["model_messages"]["instructions_template"].is_string()
    {
        return;
    }
    row["base_instructions"] = json!("You are a coding agent. Follow the user instructions, use the provided tools carefully, and report the completed result clearly.");
}
// Native caches can contain partial rows. Complete structural client fields
// without replacing native policies or claiming service capabilities.
fn complete_codex_structure(row: &mut Value) {
    for (key, value) in json!({
        "shell_type":"shell_command",
        "apply_patch_tool_type":"freeform",
        "truncation_policy":{"mode":"tokens","limit":10000},
        "experimental_supported_tools":[],
        "supported_reasoning_levels":[]
    })
    .as_object()
    .unwrap()
    {
        if row.get(key).is_none() {
            row[key] = value.clone();
        }
    }
    ensure_codex_instructions(row);
}
const REASONING_LEVELS: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];
// DeepSeek's Responses contract exposes none/low/high/max. models.dev records
// the effort tiers but models the thinking toggle separately, so Codex needs
// the documented levels completed. Only the official service gets this
// treatment: resellers that serve DeepSeek models publish their own tier sets.
const DEEPSEEK_REASONING_LEVELS: &[&str] = &["none", "low", "high", "max"];
fn official_deepseek(provider: &Provider) -> bool {
    reqwest::Url::parse(provider.base_url.trim())
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .is_some_and(|host| host.eq_ignore_ascii_case("api.deepseek.com"))
}
// Codex falls back to "none" when a model has levels but no default. Pick the
// declared default, else the nearest enabled tier to medium, so a model that
// cannot disable thinking never receives an unsupported "none".
fn default_reasoning_level(levels: &Value, declared: Option<&str>) -> Option<String> {
    let efforts: Vec<&str> = levels
        .as_array()?
        .iter()
        .filter_map(|level| level["effort"].as_str())
        .collect();
    if let Some(default) = declared.filter(|default| efforts.contains(default)) {
        return Some(default.to_owned());
    }
    ["medium", "high", "low", "xhigh", "max", "minimal"]
        .into_iter()
        .find(|wanted| efforts.contains(wanted))
        .map(str::to_owned)
}
fn codex_reasoning_levels(row: &Value, provider: &Provider) -> Vec<Value> {
    let mut levels: Vec<String> = row["reasoningLevels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    // An explicit service declaration, including an empty list, stays authoritative.
    let declared_by_service =
        row["capabilitySources"]["reasoningLevels"].as_str() == Some("provider");
    if official_deepseek(provider) && row["reasoning"] == true && !declared_by_service {
        for tier in DEEPSEEK_REASONING_LEVELS {
            if !levels.iter().any(|level| level.as_str() == *tier) {
                levels.push((*tier).to_owned());
            }
        }
        levels.sort_by_key(|level| {
            REASONING_LEVELS
                .iter()
                .position(|known| *known == level.as_str())
                .unwrap_or(usize::MAX)
        });
        levels.dedup();
    }
    levels
        .into_iter()
        .filter(|level| REASONING_LEVELS.contains(&level.as_str()))
        .map(|level| {
            json!({
                "effort": level,
                "description": format!("{level} reasoning effort")
            })
        })
        .collect()
}
fn gemini_reasoning_controls(row: &Value) -> (Vec<&'static str>, Option<String>) {
    let model = text(row, "id");
    let mut levels = super::gemini_outbound::thinking_levels(model).to_vec();
    // Explicit endpoint restrictions remain authoritative. Reference metadata
    // cannot expand the bridge's supported controls to unknown model variants.
    if row["reasoning"] == false && row["capabilitySources"]["reasoning"] != "fallback" {
        levels.clear();
    }
    if row["capabilitySources"]["reasoningLevels"] == "provider" {
        if let Some(declared) = row["reasoningLevels"].as_array() {
            levels.retain(|level| declared.iter().any(|value| value == *level));
        }
    }
    let default = row["defaultReasoningLevel"]
        .as_str()
        .filter(|default| levels.contains(default))
        .or_else(|| {
            super::gemini_outbound::default_thinking_level(model)
                .filter(|default| levels.contains(default))
        })
        .or_else(|| levels.first().copied())
        .map(str::to_owned);
    (levels, default)
}
pub(super) fn with_service_metadata(mut entry: Value, raw: &Value) -> Value {
    metadata::attach(&mut entry, raw);
    entry
}
fn normalize_id(id: &str) -> String {
    id.trim().trim_start_matches("models/").to_lowercase()
}
// Official records use the base model ID. Service directories may add a build
// or date suffix, so compare the same canonical identity used by the shared
// registry instead of requiring the raw IDs to match.
pub(super) fn official_model_key(id: &str) -> String {
    let id = normalize_id(id);
    let bare = id.rsplit('/').next().unwrap_or(&id);
    let mut base = bare;
    if let Some((prefix, day)) = base.rsplit_once('-') {
        if day.len() == 2 && day.chars().all(|c| c.is_ascii_digit()) {
            if let Some((month_prefix, month)) = prefix.rsplit_once('-') {
                if month.len() == 2 && month.chars().all(|c| c.is_ascii_digit()) {
                    if let Some((year_prefix, year)) = month_prefix.rsplit_once('-') {
                        if year.len() == 4 && year.chars().all(|c| c.is_ascii_digit()) {
                            base = year_prefix;
                        }
                    }
                }
            }
        }
    }
    if let Some((prefix, suffix)) = bare.rsplit_once('-') {
        if base == bare
            && (4..=8).contains(&suffix.len())
            && suffix.chars().all(|c| c.is_ascii_digit())
        {
            base = prefix;
        }
    }
    if let Some(prefix) = base.strip_suffix("-ga") {
        base = prefix;
    }
    base.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}
pub(super) fn connection_root(base: &str) -> &str {
    let base = base.trim().trim_end_matches('/');
    ["/anthropic/v1", "/gemini/v1beta", "/v1"]
        .iter()
        .find_map(|suffix| base.strip_suffix(suffix))
        .unwrap_or(base)
}
pub(super) fn identity(p: &Provider) -> String {
    storage::digest(
        format!(
            "{}\0{}",
            connection_root(&p.base_url),
            p.bearer_token.trim()
        )
        .as_bytes(),
    )
}
fn protocols(row: &Value) -> Vec<Value> {
    fn parse(value: &Value, relay_endpoint_types: bool) -> Vec<Value> {
        let mut out = vec![];
        for raw in value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let normalized = raw
                .trim()
                .trim_end_matches('/')
                .to_ascii_lowercase()
                .replace('_', "-");
            let name = match normalized.as_str() {
                "responses" | "openai-responses" | "/responses" | "/v1/responses" => {
                    "openai-responses"
                }
                "chat"
                | "chat-completions"
                | "chat-completion"
                | "/chat/completions"
                | "/v1/chat/completions" => "chat-completions",
                "messages" | "anthropic" | "anthropic-messages" | "/messages" | "/v1/messages" => {
                    "anthropic-messages"
                }
                "gemini" | "generate-content" | "generatecontent" => "gemini",
                // New API style relays list Chat as the plain "openai" endpoint type.
                "openai" if relay_endpoint_types => "chat-completions",
                _ => continue,
            };
            let value = json!(name);
            if !out.contains(&value) {
                out.push(value);
            }
        }
        out
    }
    // Native endpoints describe paths served without a relay conversion.
    let native = parse(&row["native_endpoints"], false);
    if !native.is_empty() {
        return native;
    }
    let mut out = vec![];
    for key in [
        "protocols",
        "supported_endpoint_types",
        "supported_endpoints",
        "endpoint_types",
    ] {
        for value in parse(&row[key], key == "endpoint_types") {
            if !out.contains(&value) {
                out.push(value);
            }
        }
    }
    if out.is_empty() {
        out = match text(row, "type_target") {
            "openai" => vec![json!("openai-responses"), json!("chat-completions")],
            "anthropic" => vec![json!("anthropic-messages")],
            // PipeLLM declares its Gemini target through its Chat converter.
            "gemini" => vec![json!("chat-completions")],
            _ => vec![],
        };
    }
    out
}

/// Responses support does not imply `/responses/compact`; only an explicit
/// flag or listed compact endpoint counts.
fn responses_compact(row: &Value) -> Option<bool> {
    for key in ["supports_responses_compact", "responses_compact"] {
        if let Some(value) = row[key].as_bool() {
            return Some(value);
        }
    }
    let listed = [
        "native_endpoints",
        "supported_endpoints",
        "supported_endpoint_types",
        "endpoint_types",
    ]
    .iter()
    .flat_map(|key| row[*key].as_array().into_iter().flatten())
    .filter_map(Value::as_str)
    .any(|value| {
        let value = value.trim().trim_end_matches('/').to_ascii_lowercase();
        value.ends_with("/responses/compact") || value == "responses_compact"
    });
    listed.then_some(true)
}

/// Whether this provider model explicitly offers the native compact endpoint.
pub(super) fn supports_responses_compact(root: &Path, p: &Provider, model: &str) -> bool {
    cached_entry(root, p, model).is_some_and(|entry| entry["responsesCompact"] == true)
}

pub(super) fn official_protocol_registry() -> &'static Value {
    static REGISTRY: OnceLock<Value> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        crate::embedded_assets::official_models()
            .ok()
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or(Value::Null)
    })
}

fn official_entry(id: &str, unqualified_only: bool) -> Option<&'static Value> {
    // These records are embedded and immutable for the lifetime of the app.
    // Keep first-record precedence separately for each original match rule.
    type Index = [std::collections::HashMap<String, usize>; 3];
    static INDEX: OnceLock<Index> = OnceLock::new();
    let rows = official_protocol_registry().as_array()?;
    let index = INDEX.get_or_init(|| {
        let mut maps: Index = std::array::from_fn(|_| std::collections::HashMap::new());
        for (position, row) in rows.iter().enumerate() {
            let name = text(row, "modelId");
            maps[0].entry(normalize_id(name)).or_insert(position);
            maps[1].entry(official_model_key(name)).or_insert(position);
            if !name.contains('/') {
                maps[2].entry(official_model_key(name)).or_insert(position);
            }
        }
        maps
    });
    index[0]
        .get(&normalize_id(id))
        .or_else(|| index[if unqualified_only { 2 } else { 1 }].get(&official_model_key(id)))
        .map(|position| &rows[*position])
}
// Rules are evaluated for the live service directory, not only the bundled
// models.dev snapshot. New IDs inherit their family contract immediately.
pub(super) fn published_protocols(id: &str) -> Option<Value> {
    official_protocol_registry().as_array()?;
    let normalized = normalize_id(id);
    if let Some(row) = official_entry(id, true) {
        return Some(row["protocols"].clone());
    }
    static RULES: OnceLock<Value> = OnceLock::new();
    let table = RULES.get_or_init(|| {
        serde_json::from_str(include_str!("../../assets/model-protocols.json"))
            .unwrap_or(Value::Null)
    });
    let bare = normalized.rsplit('/').next().unwrap_or(&normalized);
    let owner = [
        ("gpt-", "openai"),
        ("chatgpt-", "openai"),
        ("codex-", "openai"),
        ("claude-", "anthropic"),
        ("kimi-", "moonshotai"),
        ("moonshot-", "moonshotai"),
        ("qwen", "alibaba"),
        ("glm-", "zhipuai"),
        ("deepseek-", "deepseek"),
        ("minimax-", "minimax"),
        ("grok-", "xai"),
    ]
    .into_iter()
    .find_map(|(prefix, owner)| bare.starts_with(prefix).then_some(owner))?;
    let matcher = |rule: &&Value| {
        rule["providers"]
            .as_array()
            .is_some_and(|a| a.iter().any(|p| p == owner))
            && ["exact", "prefix", "contains"].into_iter().any(|kind| {
                rule[kind].as_array().is_some_and(|a| {
                    a.iter().filter_map(Value::as_str).any(|value| match kind {
                        "exact" => bare == value,
                        "prefix" => bare.starts_with(value),
                        _ => bare.contains(value),
                    })
                })
            })
    };
    table["modelRules"]
        .as_array()
        .and_then(|a| a.iter().find(matcher))
        .map(|r| r["protocols"].clone())
        .or_else(|| {
            table["providerDefaults"]
                .as_array()?
                .iter()
                .find(|r| r["providerId"] == owner)
                .map(|r| r["protocols"].clone())
        })
}
fn is_generic_vendor(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    if !trimmed.is_ascii() {
        return false;
    }
    let key: String = trimmed
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    matches!(
        key.as_str(),
        "" | "system"
            | "custom"
            | "default"
            | "user"
            | "unknown"
            | "other"
            | "organizationowner"
            | "openaiinternal"
            | "oneapi"
            | "newapi"
            | "litellm"
            | "sub2api"
            | "relay"
            | "proxy"
            | "gateway"
            | "openrouter"
            | "together"
            | "togetherai"
            | "fireworks"
            | "fireworksai"
            | "siliconflow"
            | "groq"
            | "cerebras"
    )
}

fn canonical_known_vendor(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    match trimmed {
        "智谱" | "智谱AI" | "智谱清言" => return Some("智谱"),
        "千问" | "通义千问" | "通义" | "阿里云" => return Some("千问"),
        "豆包" | "字节" | "字节跳动" => return Some("豆包"),
        "小米" => return Some("小米"),
        "阶跃星辰" => return Some("StepFun"),
        "腾讯" | "混元" | "腾讯混元" => return Some("Tencent"),
        "月之暗面" => return Some("Kimi"),
        "深度求索" => return Some("DeepSeek"),
        "百度" | "文心" | "文心一言" => return Some("Baidu"),
        "零一万物" => return Some("01.AI"),
        "百灵" => return Some("Bailing"),
        "百川" => return Some("Baichuan"),
        "书生" => return Some("InternLM"),
        _ => {}
    }
    let key: String = trimmed
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    match key.as_str() {
        "anthropic" | "claude" => Some("Anthropic"),
        "openai" => Some("OpenAI"),
        "google" | "googlevertex" | "googledeepmind" | "gemini" => Some("Google"),
        "deepseek" => Some("DeepSeek"),
        "xai" | "grok" => Some("xAI"),
        "kimi" | "moonshot" | "moonshotai" | "moonshotaicn" => Some("Kimi"),
        "minimax" | "minimaxcn" => Some("MiniMax"),
        "zhipu" | "zhipuai" | "zai" | "bigmodel" | "glm" => Some("智谱"),
        "qwen" | "alibaba" | "alibabacn" | "alibabacloud" | "dashscope" | "tongyi" => Some("千问"),
        "doubao" | "volcengine" | "volcenginecn" | "bytedance" | "bytedanceseed" => Some("豆包"),
        "xiaomi" | "mimo" => Some("小米"),
        "amazon" | "amazonnova" => Some("Amazon"),
        "microsoft" | "msft" => Some("Microsoft"),
        "ibm" | "ibmgranite" => Some("IBM"),
        "baidu" | "ernie" => Some("Baidu"),
        "01ai" | "zerooneai" => Some("01.AI"),
        "mistral" | "mistralai" => Some("Mistral"),
        "cohere" => Some("Cohere"),
        "meta" | "metallama" => Some("Meta"),
        "stepfun" | "stepfunai" => Some("StepFun"),
        "tencent" | "hunyuan" => Some("Tencent"),
        "nvidia" => Some("NVIDIA"),
        "perplexity" => Some("Perplexity"),
        "longcat" | "meituan" => Some("LongCat"),
        "ai21" | "ai21labs" => Some("AI21"),
        "inception" | "inceptionlabs" => Some("Inception"),
        "bailing" | "inclusionai" => Some("Bailing"),
        "nousresearch" => Some("NousResearch"),
        "upstage" => Some("Upstage"),
        "reka" | "rekaai" => Some("Reka"),
        "liquid" | "liquidai" => Some("Liquid"),
        "writer" => Some("Writer"),
        "allenai" => Some("AllenAI"),
        "aionlabs" => Some("AionLabs"),
        "arcee" | "arceeai" => Some("Arcee"),
        "sakana" | "sakanaai" => Some("Sakana"),
        "poolside" => Some("Poolside"),
        "thinkingmachines" => Some("ThinkingMachines"),
        "morph" => Some("Morph"),
        "relace" => Some("Relace"),
        "perceptron" => Some("Perceptron"),
        "baichuan" => Some("Baichuan"),
        "internlm" => Some("InternLM"),
        _ => None,
    }
}

fn infer_vendor_from_id(id: &str) -> Option<&'static str> {
    let normalized = normalize_id(id);
    if normalized.is_empty() {
        return None;
    }
    let mut bare = normalized.rsplit('/').next().unwrap_or(&normalized);
    for prefix in [
        "us.",
        "eu.",
        "ap.",
        "global.",
        "anthropic.",
        "amazon.",
        "meta.",
        "mistral.",
        "cohere.",
        "deepseek.",
        "google.",
        "openai.",
        "qwen.",
        "moonshot.",
        "zhipu.",
        "minimax.",
    ] {
        if let Some(rest) = bare.strip_prefix(prefix) {
            bare = rest;
        }
    }
    let is_openai_o_series = bare.starts_with('o')
        && bare.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
        && matches!(bare.as_bytes().get(2), None | Some(b'-' | b'.' | b'_'));
    let by_family = if bare.starts_with("claude") {
        Some("Anthropic")
    } else if bare.starts_with("gpt-")
        || bare == "gpt"
        || bare.starts_with("gpt4")
        || bare.starts_with("gpt5")
        || bare.starts_with("gpt6")
        || bare.starts_with("chatgpt")
        || bare.starts_with("codex")
        || is_openai_o_series
        || bare.starts_with("text-embedding-3")
        || bare.starts_with("text-embedding-ada")
        || bare.starts_with("davinci")
        || bare.starts_with("babbage")
        || bare.starts_with("whisper")
        || bare.starts_with("dall-e")
        || bare.starts_with("sora")
    {
        Some("OpenAI")
    } else if bare.starts_with("gemini")
        || bare.starts_with("gemma")
        || bare.starts_with("imagen")
        || bare.starts_with("veo")
    {
        Some("Google")
    } else if bare.starts_with("deepseek") {
        Some("DeepSeek")
    } else if bare.starts_with("grok") {
        Some("xAI")
    } else if bare.starts_with("kimi") || bare.starts_with("moonshot") {
        Some("Kimi")
    } else if bare.starts_with("minimax") || bare.starts_with("abab") {
        Some("MiniMax")
    } else if bare.starts_with("glm-")
        || bare == "glm"
        || bare.starts_with("glm4")
        || bare.starts_with("glm5")
        || bare.starts_with("chatglm")
        || bare.starts_with("codegeex")
        || bare.starts_with("cogview")
        || bare.starts_with("cogvideo")
    {
        Some("智谱")
    } else if bare.starts_with("qwen")
        || bare.starts_with("qwq")
        || bare.starts_with("qvq")
        || bare.starts_with("wanx")
        || bare.starts_with("wan2")
        || bare == "gui-plus"
        || bare.starts_with("gui-plus-")
        || matches!(
            bare,
            "text-embedding-v1" | "text-embedding-v2" | "text-embedding-v3" | "text-embedding-v4"
        )
    {
        Some("千问")
    } else if bare.starts_with("doubao")
        || bare.starts_with("seed-")
        || bare.starts_with("seed1")
        || bare.starts_with("seed2")
    {
        Some("豆包")
    } else if bare == "mimo" || bare.starts_with("mimo-") || bare.starts_with("mimo_") {
        Some("小米")
    } else if bare.starts_with("amazon-") || bare.starts_with("nova-") || bare.starts_with("titan-")
    {
        Some("Amazon")
    } else if bare.starts_with("phi-")
        || bare.starts_with("phi3")
        || bare.starts_with("phi4")
        || bare.starts_with("wizardlm-")
    {
        Some("Microsoft")
    } else if bare.starts_with("granite-") {
        Some("IBM")
    } else if bare.starts_with("ernie-") {
        Some("Baidu")
    } else if bare.starts_with("yi-") {
        Some("01.AI")
    } else if [
        "mistral",
        "codestral",
        "devstral",
        "magistral",
        "mixtral",
        "ministral",
        "pixtral",
        "voxtral",
        "open-mistral",
        "open-mixtral",
    ]
    .iter()
    .any(|prefix| bare.starts_with(prefix))
    {
        Some("Mistral")
    } else if bare.starts_with("command-") || bare.starts_with("c4ai-command") {
        Some("Cohere")
    } else if bare.starts_with("llama") || bare.starts_with("meta-llama") {
        Some("Meta")
    } else if bare.starts_with("step-") || bare.starts_with("stepaudio-") {
        Some("StepFun")
    } else if bare.starts_with("hunyuan") {
        Some("Tencent")
    } else if bare.starts_with("nemotron") {
        Some("NVIDIA")
    } else if bare == "sonar" || bare.starts_with("sonar-") {
        Some("Perplexity")
    } else if bare.starts_with("longcat") {
        Some("LongCat")
    } else if bare.starts_with("jamba-") {
        Some("AI21")
    } else if bare.starts_with("mercury-") {
        Some("Inception")
    } else if bare.starts_with("ling-") || bare.starts_with("ring-") {
        Some("Bailing")
    } else if bare.starts_with("hermes-") {
        Some("NousResearch")
    } else if bare.starts_with("solar-") {
        Some("Upstage")
    } else if bare.starts_with("reka-") {
        Some("Reka")
    } else if bare.starts_with("lfm-") {
        Some("Liquid")
    } else if bare.starts_with("palmyra-") {
        Some("Writer")
    } else if bare.starts_with("olmo-") || bare.starts_with("molmo-") {
        Some("AllenAI")
    } else if bare.starts_with("aion-") {
        Some("AionLabs")
    } else if bare.starts_with("sakana-") {
        Some("Sakana")
    } else if bare.starts_with("laguna-") {
        Some("Poolside")
    } else if bare == "inkling" || bare.starts_with("inkling-") {
        Some("ThinkingMachines")
    } else if bare.starts_with("morph-") {
        Some("Morph")
    } else if bare.starts_with("relace-") {
        Some("Relace")
    } else if bare.starts_with("perceptron-") {
        Some("Perceptron")
    } else if bare.starts_with("baichuan") {
        Some("Baichuan")
    } else if bare.starts_with("internlm") {
        Some("InternLM")
    } else {
        None
    };
    by_family.or_else(|| {
        normalized
            .split_once('/')
            .and_then(|(namespace, _)| canonical_known_vendor(namespace))
    })
}

pub(super) fn provider_fallback_vendor(p: &Provider) -> String {
    let sub = p.subscription_account_id.as_str();
    if !sub.is_empty() {
        return if sub.starts_with("cursor-") {
            "Cursor 订阅"
        } else if sub.starts_with("kiro-") {
            "Kiro 订阅"
        } else if sub.starts_with("claude-subscription-") {
            "Claude 订阅"
        } else if sub.starts_with("copilot-") {
            "GitHub Copilot 订阅"
        } else if sub.starts_with("grok-") {
            "Grok 订阅"
        } else if sub.starts_with("official-chatgpt") {
            "ChatGPT 官方登录"
        } else {
            "ChatGPT API 授权"
        }
        .into();
    }
    p.display_name.trim().to_owned()
}

pub(super) fn resolve_official_vendor(id: &str, fallback: &str) -> String {
    infer_vendor_from_id(id)
        .map(str::to_owned)
        .unwrap_or_else(|| fallback.to_owned())
}

fn extract_row_vendor(row: &Value, id: &str, p: &Provider) -> String {
    for pointer in ["/vendor", "/capabilities/vendor"] {
        if let Some(raw) = row
            .pointer(pointer)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !is_generic_vendor(s))
        {
            return canonical_known_vendor(raw)
                .map(str::to_owned)
                .unwrap_or_else(|| raw.to_owned());
        }
    }
    if let Some(inferred) = infer_vendor_from_id(id) {
        return inferred.to_owned();
    }
    let aggregator = extension::automatic_adapter(&p.adapter);
    for pointer in ["/provider", "/provider_name", "/organization", "/owned_by"] {
        if let Some(raw) = row
            .pointer(pointer)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !is_generic_vendor(s))
        {
            if let Some(canonical) = canonical_known_vendor(raw) {
                return canonical.to_owned();
            }
            if !aggregator {
                return raw.to_owned();
            }
        }
    }
    provider_fallback_vendor(p)
}

fn resolve_entry_vendor(
    entry: &mut Value,
    reference_owner: Option<&str>,
    fallback_vendor: Option<&str>,
    force_provider_fallback: bool,
) {
    let current = entry["vendor"].as_str().map(str::trim).unwrap_or("");
    if matches!(current, "已配置" | "导入配置") {
        return;
    }
    if let Some(inferred) = infer_vendor_from_id(text(entry, "id")) {
        if entry["vendor"].as_str() != Some(inferred) {
            entry["vendor"] = json!(inferred);
        }
        return;
    }
    if let Some(canonical) = canonical_known_vendor(current) {
        if entry["vendor"].as_str() != Some(canonical) {
            entry["vendor"] = json!(canonical);
        }
        return;
    }
    if let Some(inferred) = reference_owner.and_then(canonical_known_vendor) {
        entry["vendor"] = json!(inferred);
        return;
    }
    if let Some(fallback) = fallback_vendor.map(str::trim).filter(|s| !s.is_empty()) {
        if (current.is_empty() || is_generic_vendor(current) || force_provider_fallback)
            && entry["vendor"].as_str() != Some(fallback)
        {
            entry["vendor"] = json!(fallback);
        }
    }
}

#[cfg(test)]
fn remote_capability(remote: &Value, source: &str, id: &str) -> Value {
    model_metadata::resolve(remote, source, id)
}
#[cfg(test)]
fn enrich(entry: Value, remote: &Value) -> Value {
    let id = text(&entry, "id");
    let models = remote_capability(remote, "modelsDev", id);
    let reference_owner = model_metadata::resolve_owner(remote, id);
    enrich_with_capabilities(entry, remote, models, reference_owner, None, false)
}

fn endpoint_clients(kind: &str) -> Value {
    let mut clients = extension::catalog_clients(kind);
    if kind == "gemini" {
        if let Some(values) = clients.as_array_mut() {
            for client in ["codex", "claude"] {
                if !values.iter().any(|value| value == client) {
                    values.push(json!(client));
                }
            }
        }
    }
    clients
}

#[cfg(test)]
fn enrich_models(entries: impl IntoIterator<Item = Value>, remote: &Value) -> Vec<Value> {
    enrich_models_with_fallback(entries, remote, None, false)
}

fn enrich_models_for_provider(
    p: &Provider,
    entries: impl IntoIterator<Item = Value>,
    remote: &Value,
) -> Vec<Value> {
    let fallback = provider_fallback_vendor(p);
    let force_provider_fallback =
        !p.subscription_account_id.is_empty() || extension::automatic_adapter(&p.adapter);
    enrich_models_with_fallback(
        entries,
        remote,
        (!fallback.is_empty()).then_some(fallback.as_str()),
        force_provider_fallback,
    )
}

fn enrich_models_with_fallback(
    entries: impl IntoIterator<Item = Value>,
    remote: &Value,
    fallback_vendor: Option<&str>,
    force_provider_fallback: bool,
) -> Vec<Value> {
    let index = model_metadata::ReferenceIndex::new(remote);
    entries
        .into_iter()
        .map(|entry| {
            let id = text(&entry, "id");
            let models = index.capability(id);
            let reference_owner = index.owner(id);
            enrich_with_capabilities(
                entry,
                remote,
                models,
                reference_owner,
                fallback_vendor,
                force_provider_fallback,
            )
        })
        .collect()
}

fn enrich_with_capabilities(
    mut entry: Value,
    remote: &Value,
    models: Value,
    reference_owner: Option<&str>,
    fallback_vendor: Option<&str>,
    force_provider_fallback: bool,
) -> Value {
    resolve_entry_vendor(
        &mut entry,
        reference_owner,
        fallback_vendor,
        force_provider_fallback,
    );
    // Older Gemini-only caches predate the Responses bridge. Upgrade only the
    // previously assigned client set, never an explicit empty/foreign set.
    if entry["catalogEndpoints"] == json!(["gemini"]) && entry["clients"] == json!(["excel"]) {
        entry["clients"] = endpoint_clients("gemini");
    }
    // Imported model IDs and older caches may predate client membership.
    // Keep explicit memberships, including an intentionally empty list.
    if !entry["clients"].is_array() {
        let kind = entry["catalogEndpoints"]
            .as_array()
            .and_then(|endpoints| endpoints.first())
            .and_then(Value::as_str)
            .unwrap_or("");
        entry["clients"] = endpoint_clients(kind);
    }
    let id = text(&entry, "id").to_owned();
    let official = official_entry(&id, false).cloned().unwrap_or(Value::Null);
    // Relay directories determine availability and endpoints. Their raw
    // capabilities remain audit/filter data, never client capability defaults.
    let native = entry["nativeCapabilities"].clone();
    let candidates = [("models.dev", &models), ("codex", &native)];
    let mut sources = serde_json::Map::new();
    let mut missing = vec![];
    for key in FIELDS {
        let cached_source = entry["capabilitySources"][*key]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let cached_value = entry.get(*key).cloned();
        let resolved = candidates.into_iter().find_map(|(source, cap)| {
            cap.get(*key)
                .or_else(|| {
                    if source == cached_source
                        && !(source == "models.dev" && remote["modelsDev"].is_array())
                        && ["models.dev"].contains(&cached_source.as_str())
                    {
                        cached_value.as_ref()
                    } else {
                        None
                    }
                })
                .filter(|v| {
                    if ["contextWindow", "maxOutputTokens"].contains(key) {
                        v.as_u64().is_some_and(|n| n > 0)
                    } else if *key == "inputModalities" {
                        v.as_array()
                            .is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string))
                    } else {
                        v.is_boolean()
                    }
                })
                .map(|v| (source, v.clone()))
        });
        if let Some((source, v)) = resolved {
            entry[*key] = v;
            sources.insert((*key).into(), json!(source));
        } else {
            entry[*key] = match *key {
                "contextWindow" => json!(262144),
                "maxOutputTokens" => json!(8192),
                "toolCalling" => json!(true),
                "vision" | "inputModalities" => Value::Null,
                _ => json!(false),
            };
            sources.insert((*key).into(), json!("fallback"));
            missing.push(*key);
            if ["vision", "inputModalities"].contains(key) {
                entry.as_object_mut().unwrap().remove(*key);
            }
        }
    }
    let vision = entry["vision"] == true;
    let text_only = entry["vision"] == false;
    if let Some(modalities) = entry
        .get_mut("inputModalities")
        .and_then(Value::as_array_mut)
    {
        if vision && !modalities.iter().any(|v| v == "image") {
            modalities.push(json!("image"));
        }
        if text_only {
            modalities.retain(|v| ![json!("image"), json!("pdf"), json!("video")].contains(v));
        }
        if modalities.is_empty() {
            modalities.push(json!("text"));
        }
    }
    if sources["inputModalities"] == "fallback" && vision {
        entry["inputModalities"] = json!(["text", "image"]);
        sources.insert("inputModalities".into(), sources["vision"].clone());
        missing.retain(|key| *key != "inputModalities");
    }
    // Optional facts keep their source and stay absent when unconfirmed.
    for key in [
        "maxInputTokens",
        "recommendedContextWindow",
        "outputModalities",
        "temperature",
        "reasoningOptions",
        "interleavedField",
        "maxReasoningTokens",
        "adaptiveThinking",
        "minThinkingBudget",
        "maxThinkingBudget",
        "streaming",
    ] {
        entry.as_object_mut().unwrap().remove(key);
        if let Some((source, value)) = candidates
            .into_iter()
            .find_map(|(source, cap)| cap.get(key).map(|value| (source, value)))
        {
            entry[key] = value.clone();
            sources.insert(key.into(), json!(source));
        }
    }
    entry.as_object_mut().unwrap().remove("reasoningLevels");
    entry
        .as_object_mut()
        .unwrap()
        .remove("defaultReasoningLevel");
    for (key, field) in [
        ("levels", "reasoningLevels"),
        ("defaultLevel", "defaultReasoningLevel"),
    ] {
        if entry["reasoning"] != true {
            continue;
        }
        if let Some((source, value)) = candidates
            .into_iter()
            .find_map(|(source, capability)| capability.get(key).map(|value| (source, value)))
        {
            entry[field] = value.clone();
            sources.insert(field.into(), json!(source));
        }
    }
    entry.as_object_mut().unwrap().remove("officialProtocols");
    if entry["protocolsDeclared"] != true
        && entry["catalogEndpoints"]
            .as_array()
            .is_some_and(|a| a.is_empty() || a.iter().any(|v| v == "openai"))
    {
        let published_protocols =
            published_protocols(&id).unwrap_or_else(|| official["protocols"].clone());
        let published = published_protocols.as_array().map(|protocols| {
            protocols
                .iter()
                .filter(|p| {
                    **p == "openai-responses"
                        || **p == "chat-completions"
                        || **p == "anthropic-messages"
                })
                .cloned()
                .collect::<Vec<_>>()
        });
        if let Some(published) = published.filter(|p| !p.is_empty()) {
            entry["officialProtocols"] = json!(published);
        }
    }
    entry["capabilitySources"] = Value::Object(sources);
    entry["missingCapabilities"] = json!(missing);
    entry
}
fn merge(entries: impl IntoIterator<Item = Value>) -> Vec<Value> {
    let mut merged = BTreeMap::<String, Value>::new();
    for entry in entries {
        let id = text(&entry, "id").to_owned();
        if id.is_empty() {
            continue;
        }
        if let Some(old) = merged.get_mut(&id) {
            if entry["protocolsDeclared"] == true && old["protocolsDeclared"] != true {
                old["protocols"] = json!([]);
            }
            for field in ["protocols", "catalogEndpoints", "clients"] {
                if field == "protocols"
                    && old["protocolsDeclared"] == true
                    && entry["protocolsDeclared"] != true
                {
                    continue;
                }
                let mut values = old[field].as_array().cloned().unwrap_or_default();
                for v in entry[field].as_array().into_iter().flatten() {
                    if !values.contains(v) {
                        values.push(v.clone());
                    }
                }
                old[field] = json!(values);
            }
            if entry["protocolsDeclared"] == true {
                old["protocolsDeclared"] = json!(true);
            }
            let old_vendor = text(old, "vendor");
            let new_vendor = text(&entry, "vendor");
            if !new_vendor.is_empty()
                && (old_vendor.is_empty()
                    || (canonical_known_vendor(old_vendor).is_none()
                        && canonical_known_vendor(new_vendor).is_some()))
            {
                old["vendor"] = entry["vendor"].clone();
            }
            if let Some(cap) = entry["providerCapabilities"].as_object() {
                if !old["providerCapabilities"].is_object() {
                    old["providerCapabilities"] = json!({});
                }
                for (key, value) in cap {
                    old["providerCapabilities"]
                        .as_object_mut()
                        .unwrap()
                        .entry(key.clone())
                        .or_insert_with(|| value.clone());
                }
            }
            // A shutdown record must not be revived by another endpoint.
            for key in [
                "lifecycleStatus",
                "displayName",
                "modelVersion",
                "modelKind",
                "created",
                "domain",
                "taskTypes",
                "providerFeatures",
                "providerPrice",
                "responsesCompact",
            ] {
                if !entry[key].is_null()
                    && (old[key].is_null()
                        || key == "lifecycleStatus" && metadata::unavailable(&entry))
                {
                    old[key] = entry[key].clone();
                }
            }
        } else {
            merged.insert(id, entry);
        }
    }
    merged.into_values().collect()
}

fn find_native_model<'a>(native: &'a Value, id: &str) -> Option<&'a Value> {
    let rows = native["models"].as_array()?;
    rows.iter()
        .find(|row| row["slug"].as_str() == Some(id))
        .or_else(|| {
            let bare = id.rsplit('/').next().unwrap_or(id);
            rows.iter().find(|row| {
                row["slug"]
                    .as_str()
                    .is_some_and(|slug| slug.eq_ignore_ascii_case(bare))
            })
        })
}

pub(super) struct Catalog {
    pub root: PathBuf,
    pub codex_home: PathBuf,
    pub imported: Value,
    pub selected: String,
    pub trace_enabled: bool,
    pub defer_publication: bool,
}
impl Catalog {
    fn client_defaults(&self, p: &Provider, mut entries: Vec<Value>) -> Vec<Value> {
        let native = read(&self.codex_home.join("models_cache.json"))
            .ok()
            .flatten()
            .and_then(|source| serde_json::from_str::<Value>(&source).ok())
            .unwrap_or(Value::Null);
        for entry in &mut entries {
            if model_wire(p, Some(entry), "responses") == "gemini" {
                let (levels, default) = gemini_reasoning_controls(entry);
                entry["reasoningLevels"] = json!(levels);
                entry
                    .as_object_mut()
                    .unwrap()
                    .remove("defaultReasoningLevel");
                if let Some(default) = default {
                    entry["defaultReasoningLevel"] = json!(default);
                }
            }
            let exact = find_native_model(&native, text(entry, "id"));
            entry["codexContextWindow"] = json!(codex_window(entry, exact));
            entry["codexCompatibility"] = compatibility::gateway_resolve(
                entry,
                exact,
                &entry_wire(p, Some(entry), "responses"),
                self.trace_enabled,
            );
            entry["codexContextWindowSource"] = json!(if entry["recommendedContextWindow"]
                .as_u64()
                .is_some_and(|n| n > 0)
            {
                entry["capabilitySources"]["recommendedContextWindow"]
                    .as_str()
                    .unwrap_or("models.dev")
            } else if entry["nativeCodexContextWindow"]
                .as_u64()
                .is_some_and(|n| n > 0)
                || exact.is_some_and(|row| row["context_window"].as_u64().is_some_and(|n| n > 0))
            {
                "codex"
            } else {
                "fallback"
            });
        }
        entries
    }
    pub(super) fn enrich_subscription(&self, p: &Provider, entries: Value) -> Result<Value> {
        let remote = model_metadata::cached_capabilities(&self.root)?;
        let rows = enrich_models_for_provider(
            p,
            entries
                .as_array()
                .ok_or("订阅模型目录格式无效")?
                .iter()
                .cloned(),
            &remote,
        );
        Ok(json!(self.client_defaults(p, rows)))
    }
    fn cache_path(&self, p: &Provider) -> PathBuf {
        self.root.join(format!(
            "provider-{}-models.json",
            &storage::digest(p.id.as_bytes())[..24]
        ))
    }
    pub(super) fn local_catalog(&self, p: &Provider) -> Result<Value> {
        let path = self.cache_path(p);
        let remote = model_metadata::cached_capabilities(&self.root)?;
        if let Some(source) = read(&path)? {
            let cached: Value = serde_json::from_str(&source)
                .map_err(|_| "模型缓存损坏，原文件已保留".to_string())?;
            if cached["connectionId"] == identity(p) && cached["adapter"] == p.adapter {
                let entries = cached["entries"]
                    .as_array()
                    .cloned()
                    .ok_or("模型缓存目录格式无效")?;
                let entries =
                    self.client_defaults(p, enrich_models_for_provider(p, entries, &remote));
                return super::retired_models::overlay(&self.root, p, json!(entries));
            }
        }
        if let Some(cached) = extension::cached_catalog(&self.root, p)? {
            let entries = cached.as_array().cloned().ok_or("模型目录格式无效")?;
            let entries = self.client_defaults(p, enrich_models_for_provider(p, entries, &remote));
            return Ok(json!(entries));
        }
        let imported = self.imported.get(&p.id).and_then(Value::as_array);
        let entries = imported.into_iter().flatten().filter_map(Value::as_str).map(|id|json!({"id":id,"vendor":"导入配置","catalogEndpoints":[],"protocols":[if p.codex_api_format=="responses"{"openai-responses"}else{&p.codex_api_format}],"protocolsDeclared":false}));
        let entries = self.client_defaults(p, enrich_models_for_provider(p, entries, &remote));
        super::retired_models::overlay(&self.root, p, json!(entries))
    }
    pub(super) async fn connection_catalog(&self, p: &Provider, network: bool) -> Result<Value> {
        let cached = self.local_catalog(p)?;
        let remote = model_metadata::cached_capabilities(&self.root)?;
        if !network && cached.as_array().is_some_and(|a| !a.is_empty()) {
            let entries = cached.as_array().unwrap();
            self.publish_catalog(p, entries)?;
            return Ok(json!(entries));
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(CATALOG_TIMEOUT)
            .build()
            .map_err(err)?;
        let endpoints = extension::catalog_endpoints(p).unwrap_or_else(|| {
            if p.adapter == "gemini" {
                return vec![(
                    "gemini",
                    format!("{}/models", p.base_url.trim_end_matches('/')),
                    "models",
                )];
            }
            vec![(
                "",
                format!("{}/models", Pilot::api_root(&p.base_url)),
                "data",
            )]
        });
        let requests=endpoints.iter().map(|(kind,url,collection)|{let client=&client;async move {
            let base_url = reqwest::Url::parse(url).map_err(|_| "模型目录地址无效".to_string())?;
            let mut page_url = base_url.clone();
            let mut seen = std::collections::HashSet::new();
            let mut result = vec![];
            let mut total_bytes = 0usize;
            let mut pages = 0usize;
            loop {
            pages += 1;
            let mut request=client.get(page_url.clone()).header("accept","application/json").header("X-Magpie-Prices","1");
            if !p.bearer_token.is_empty(){request=if p.adapter=="gemini" {request.header("x-goog-api-key",&p.bearer_token)}else if p.adapter=="anthropic-messages" {request.header("x-api-key",&p.bearer_token).header("anthropic-version","2023-06-01")}else{request.bearer_auth(&p.bearer_token)};}
            let response=send_catalog_page(request, kind, extension::automatic_adapter(&p.adapter)).await?;
            let status=response.status();if !status.is_success(){return Err(format!("{kind} HTTP {}",status.as_u16()));}
            let bytes=response.bytes().await.map_err(err)?;if bytes.len()>8*1024*1024{return Err("模型目录超过 8 MB".into());}
            let body:Value=serde_json::from_slice(&bytes).map_err(|_|"模型目录 JSON 无效".to_string())?;
            total_bytes += bytes.len();
            if total_bytes > 8 * 1024 * 1024 { return Err("模型目录分页总量超过 8 MB".into()); }
            let rows=body[*collection].as_array().ok_or("模型目录格式无效")?;
            if result.len() + rows.len() > 10000 { return Err("模型目录超过条目上限".into()); }
            let page=rows.iter().filter_map(|r|r["id"].as_str().or_else(||r["name"].as_str()).map(|id| {
                let id=if *kind=="gemini"{id.strip_prefix("models/").unwrap_or(id)}else{id};let declared=protocols(r);
                let defaults=match *kind {"anthropic"=>json!(["anthropic-messages"]),"gemini"=>json!(["gemini"]),"openai"=>json!(["openai-responses","chat-completions"]),_=>json!([if p.codex_api_format=="responses"{"openai-responses"}else{p.codex_api_format.as_str()}])};
                let vendor = extract_row_vendor(r, id, p);
                let mut entry = json!({"id":id,"vendor":vendor,"protocols":if declared.is_empty(){defaults}else{json!(declared)},"protocolsDeclared":!declared.is_empty(),"catalogEndpoints":if kind.is_empty(){json!([])}else{json!([kind])},"clients":endpoint_clients(kind)});
                if *kind == "gemini" {
                    // Google lists embedding/image models at the same endpoint.
                    // An explicit method list must actually offer generation.
                    if r["supportedGenerationMethods"].as_array().is_some_and(|methods| !methods.iter().any(|method| method == "generateContent" || method == "streamGenerateContent")) {
                        entry["clients"] = json!([]);
                    }
                }
                metadata::attach(&mut entry,r);
                if let Some(compact) = responses_compact(r) { entry["responsesCompact"] = json!(compact); }
                entry
            })).collect::<Vec<_>>();
            result.extend(page);
            if *kind != "gemini" { break; }
            let token = match body.get("nextPageToken") {
                None | Some(Value::Null) => break,
                Some(Value::String(token)) if token.is_empty() => break,
                Some(Value::String(token)) if token.len() <= 4096 => token,
                _ => return Err("模型目录分页标识无效".into()),
            };
            if pages >= 16 || !seen.insert(token.clone()) { return Err("模型目录分页未完成，原缓存保留".into()); }
            // A page token can change only the query of the same trusted endpoint.
            // It can never introduce a new origin/path or receive copied credentials.
            page_url = base_url.clone();
            page_url.query_pairs_mut().append_pair("pageToken", token);
            }
            Ok::<_,String>(result)
        }});
        let results = futures_util::future::join_all(requests).await;
        let mut entries = vec![];
        let mut successes = 0;
        let mut errors = vec![];
        for result in results {
            match result {
                Ok(rows) => {
                    successes += 1;
                    entries.extend(rows);
                }
                Err(e) => {
                    if !extension::optional_catalog_error(p, &e) {
                        errors.push(e);
                    }
                }
            }
        }
        if successes == 0 || !errors.is_empty() {
            return Err(if errors.is_empty() {
                "模型列表接口不存在，请核对服务地址".into()
            } else {
                format!("模型列表刷新失败：{}", errors.join("；"))
            });
        }
        let entries = enrich_models_for_provider(p, merge(entries), &remote);
        let entries = self.client_defaults(p, entries);
        let entries = super::retired_models::overlay(&self.root, p, json!(entries))?;
        self.publish_catalog(p, entries.as_array().unwrap())?;
        Ok(entries)
    }
    pub(super) fn publish_catalog(&self, p: &Provider, entries: &[Value]) -> Result<()> {
        if self.defer_publication {
            return Ok(());
        }
        write(&self.cache_path(p),&json!({"version":3,"connectionId":identity(p),"baseUrl":p.base_url,"adapter":p.adapter,"entries":entries}).to_string())?;
        if self.selected == p.id && publishes_codex_catalog(p) {
            self.publish_codex_catalog(p, entries, self.trace_enabled)?;
        }
        Ok(())
    }
    pub(super) fn publish_codex_catalog(
        &self,
        p: &Provider,
        entries: &[Value],
        trace_enabled: bool,
    ) -> Result<()> {
        let mut rows = entries.to_vec();
        if !p.codex_model.is_empty() && !rows.iter().any(|r| r["id"] == p.codex_model) {
            let remote = model_metadata::cached_capabilities(&self.root)?;
            rows.extend(enrich_models_for_provider(
                p,
                [json!({"id":p.codex_model,"vendor":provider_fallback_vendor(p)})],
                &remote,
            ));
        }
        let rows = super::retired_models::overlay(&self.root, p, json!(rows))?;
        let rows = rows.as_array().unwrap();
        let native = read(&self.codex_home.join("models_cache.json"))?
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .unwrap_or(Value::Null);
        let models=rows.iter().enumerate().filter(|(_,r)|!metadata::unavailable(r)&&!metadata::non_conversational(r)&&r["clients"].as_array().is_some_and(|clients| clients.iter().any(|client| client == "codex")))
        .map(|(i,r)|{
            let exact=find_native_model(&native, text(r, "id"));
            let context=codex_window(r, exact);let vision=if r["capabilitySources"]["vision"]=="fallback"{exact.is_some_and(|e|e["supports_image_detail_original"]==true)}else{r["vision"]==true};
            let mut row=exact.cloned().unwrap_or_else(||json!({"shell_type":"shell_command","base_instructions":"You are a coding agent. Follow the user instructions, use the provided tools carefully, and report the completed result clearly.","apply_patch_tool_type":"freeform","default_verbosity":"medium","truncation_policy":{"mode":"tokens","limit":10000},"experimental_supported_tools":[]}));
            row["slug"]=r["id"].clone();row["display_name"]=r["id"].clone();row["description"]=r["vendor"].clone();row["visibility"]=json!("list");row["supported_in_api"]=json!(true);row["priority"]=json!(i);
            row["context_window"]=json!(context);row["max_context_window"]=json!(r["contextWindow"].as_u64().unwrap_or(context).max(context));row.as_object_mut().unwrap().remove("auto_compact_token_limit");for (key,value) in compatibility::gateway_resolve(r,exact,&entry_wire(p,Some(r),"responses"),trace_enabled)["values"].as_object().unwrap() {row[key]=value.clone();}
            let wire = model_wire(p, Some(r), "responses");
            row["input_modalities"]=if vision{json!(["text","image"])}else{json!(["text"])};row["supports_image_detail_original"]=json!(vision && wire != "chat-completions");
            let gemini = wire == "gemini";
            if gemini {
                let (levels, _) = gemini_reasoning_controls(r);
                row["supported_reasoning_levels"] = json!(levels.into_iter().map(|effort| json!({"effort":effort,"description":format!("{effort} reasoning effort")})).collect::<Vec<_>>());
            } else if exact.is_none() || r["reasoningLevels"].is_array() || (r["reasoning"] == false && r["capabilitySources"]["reasoning"] != "fallback") {
                row["supported_reasoning_levels"] = json!(codex_reasoning_levels(r, p));
            }
            let gemini_default = if gemini { gemini_reasoning_controls(r).1 } else { None };
            let default = if gemini { gemini_default.as_deref() } else { r["defaultReasoningLevel"].as_str().or_else(|| exact.and_then(|native| native["default_reasoning_level"].as_str())) };
            row.as_object_mut().unwrap().remove("default_reasoning_level");
            if let Some(default) = default_reasoning_level(&row["supported_reasoning_levels"], default) {
                row["default_reasoning_level"] = json!(default);
            }
            if gemini {
                row["supports_reasoning_summary_parameter"] = json!(false);
                // Codex 0.144 gates the whole reasoning object on this legacy
                // field. Enable effort transport without requesting summaries;
                // Codex 0.155 uses the separate parameter capability above.
                row["supports_reasoning_summaries"] = json!(!gemini_reasoning_controls(r).0.is_empty());
                row["default_reasoning_summary"] = json!("none");
            } else if exact.is_none() || r["capabilitySources"]["reasoning"] != "fallback" {
                row["supports_reasoning_summary_parameter"]=json!(r["reasoning"]==true);row["default_reasoning_summary"]=json!(if r["reasoning"]==true{"auto"}else{"none"});
            }
            for key in ["comp_hash","max_output_tokens","supports_websockets","availability_nux","multi_agent_version","tool_mode","upgrade","use_responses_lite"] {row.as_object_mut().unwrap().remove(key);}
            // Older Codex builds (for example the 0.144 custom harness on
            // Windows) reject a catalog row without this key even when the
            // service does not summarize reasoning. Preserve a native value
            // and otherwise publish an explicit false rather than omitting it.
            if row.get("supports_reasoning_summaries").is_none() {
                row["supports_reasoning_summaries"] = json!(false);
            }
            if row.get("supports_parallel_tool_calls").is_none() {
                row["supports_parallel_tool_calls"] = json!(false);
            }
            complete_codex_structure(&mut row);
            row
        }).collect::<Vec<_>>();
        let path = self.codex_home.join(crate::edition::config::CATALOG_FILE);
        write(&path, &json!({"models":models}).to_string())
    }
}

impl Pilot {
    pub(super) fn catalog_context(&self) -> Catalog {
        Catalog {
            root: self.root.clone(),
            codex_home: self.codex_home(),
            imported: self
                .settings
                .other
                .get("importedProviderModels")
                .cloned()
                .unwrap_or(Value::Null),
            selected: self.settings.selected["codex"]
                .as_str()
                .unwrap_or("")
                .into(),
            defer_publication: false,
            trace_enabled: self.active(),
        }
    }
    pub(super) fn local_catalog(&self, p: &Provider) -> Result<Value> {
        self.catalog_context().local_catalog(p)
    }
    pub(super) async fn connection_catalog(&self, p: &Provider, network: bool) -> Result<Value> {
        self.catalog_context().connection_catalog(p, network).await
    }
    pub(super) fn publish_codex_catalog(
        &self,
        p: &Provider,
        entries: &[Value],
        trace_enabled: bool,
    ) -> Result<()> {
        self.catalog_context()
            .publish_codex_catalog(p, entries, trace_enabled)
    }
    pub fn catalog_job(&self, method: &str, args: &[Value]) -> Result<Option<CatalogJob>> {
        let input = args.first().cloned().unwrap_or(Value::Null);
        if method == "fetchModels"
            && input.get("expectedProviderId").is_some()
            && input["expectedProviderId"] != self.settings.selected["codex"]
        {
            return Err("连接已切换，请重新加载模型目录".into());
        }
        let provider = if method == "fetchProviderModels" {
            Some(
                self.settings
                    .connections
                    .iter()
                    .find(|p| p.id == text(&input, "providerId"))
                    .ok_or("连接已删除，请重新加载")?,
            )
        } else {
            self.selected()
        };
        let official = if method == "fetchModels" && provider.is_none() {
            Some(self.official_catalog_context(input["refresh"] == true)?)
        } else {
            None
        };
        if official.is_none() && provider.is_none() {
            return Ok(None);
        }
        let mut context = self.catalog_context();
        context.defer_publication = true;
        Ok(Some(CatalogJob {
            generation: self.catalog_generation,
            repair_generation: self.catalog_repair_generation,
            context,
            provider: provider.cloned(),
            official,
            subscription: provider
                .filter(|p| !p.subscription_account_id.is_empty())
                .map(|_| self.subscriptions.clone()),
            refresh: input["refresh"] == true,
            client_scoped: method == "fetchModels",
            selected: self.settings.selected["codex"].clone(),
        }))
    }
    pub fn finish_catalog(&mut self, job: &CatalogJob, entries: Value) -> Result<Value> {
        if job.repair_generation != self.catalog_repair_generation {
            return Err("模型缓存已修复，未应用修复前的迟到目录；请重新加载".into());
        }
        if let Some(official) = &job.official {
            let current = self.official_catalog_context(job.refresh)?;
            if self.settings.selected["codex"] != job.selected
                || serde_json::to_value(&current.provider).map_err(err)?
                    != serde_json::to_value(&official.provider).map_err(err)?
            {
                return Err("连接或模型已更改，未应用迟到的官方目录；请重新加载".into());
            }
            return Ok(entries);
        }
        let provider = job.provider.as_ref().ok_or("连接已删除，未应用迟到目录")?;
        let current = self
            .settings
            .connections
            .iter()
            .find(|p| p.id == provider.id)
            .ok_or("连接已删除，未应用迟到目录")?;
        if serde_json::to_value(current).map_err(err)?
            != serde_json::to_value(provider).map_err(err)?
            || job.client_scoped && self.settings.selected["codex"] != job.selected
        {
            return Err("连接已更改，未应用迟到目录；请重新加载".into());
        }
        if job.subscription.is_some() {
            let enriched = self
                .catalog_context()
                .enrich_subscription(current, entries)?;
            if publishes_codex_catalog(current) {
                let rows = enriched.as_array().map(Vec::as_slice).unwrap_or(&[]);
                self.catalog_context().publish_catalog(current, rows)?;
            }
            return Ok(enriched);
        }
        // A reference-data refresh is not a user cache repair. Keep validated
        // service facts, but consume the current reference and native defaults.
        let entries = if job.generation != self.catalog_generation {
            let remote = model_metadata::cached_capabilities(&self.root)?;
            let rows = enrich_models_for_provider(
                current,
                entries
                    .as_array()
                    .ok_or("模型目录格式无效")?
                    .iter()
                    .cloned(),
                &remote,
            );
            json!(self.catalog_context().client_defaults(current, rows))
        } else {
            entries
        };
        self.catalog_context().publish_catalog(
            current,
            entries.as_array().map(Vec::as_slice).unwrap_or(&[]),
        )?;
        let vscode_selected = self
            .settings
            .other
            .get("clientRoutes")
            .and_then(|routes| routes.get("vscode"))
            .is_some_and(|route| route["providerId"] == current.id);
        // Endpoint changes update generated direct configuration only while
        // Trace is inactive. Each writer preserves external edits and the
        // user's selected service/model remains in the application registry.
        if !self.active() {
            if self.settings.selected["codex"] == current.id {
                self.refresh_codex_direct()?;
            }
            if self.settings.selected["claude"] == current.id {
                self.write_claude_direct(false)?;
                self.refresh_desktop_selection()?;
            }
            if vscode_selected {
                self.write_vscode_direct(false)?;
            }
        }
        Ok(entries)
    }
}
pub struct CatalogJob {
    generation: u64,
    repair_generation: u64,
    context: Catalog,
    provider: Option<Provider>,
    official: Option<clients::OfficialCatalog>,
    subscription: Option<subscriptions::Accounts>,
    refresh: bool,
    client_scoped: bool,
    selected: Value,
}
impl CatalogJob {
    pub async fn execute(&self) -> Result<Value> {
        if let Some(official) = &self.official {
            return official.execute().await;
        }
        if let Some(accounts) = &self.subscription {
            let entries = accounts
                .model_catalog(self.provider.as_ref().ok_or("连接已删除")?)
                .await?;
            return self
                .context
                .enrich_subscription(self.provider.as_ref().ok_or("连接已删除")?, entries);
        }
        self.context
            .connection_catalog(self.provider.as_ref().ok_or("连接已删除")?, self.refresh)
            .await
    }
}

struct CachedProviderCatalog {
    len: u64,
    modified: Option<std::time::SystemTime>,
    digest: String,
    connection_id: String,
    adapter: String,
    entries: Vec<Value>,
    by_id: std::collections::HashMap<String, usize>,
}

fn provider_catalog_cache(
) -> &'static std::sync::RwLock<std::collections::HashMap<PathBuf, Arc<CachedProviderCatalog>>> {
    static CACHE: std::sync::OnceLock<
        std::sync::RwLock<std::collections::HashMap<PathBuf, Arc<CachedProviderCatalog>>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::RwLock::new(std::collections::HashMap::new()))
}

pub(super) fn cached_provider_entry(
    root: &Path,
    p: &Provider,
    model: &str,
    require_adapter: bool,
) -> Option<Value> {
    let path = root.join(format!(
        "provider-{}-models.json",
        &storage::digest(p.id.as_bytes())[..24]
    ));
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return None;
    }
    let len = meta.len();
    let modified = meta.modified().ok();
    let stable_mtime = modified
        .and_then(|t| std::time::SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age > std::time::Duration::from_secs(1));
    let cache_lock = provider_catalog_cache();
    let cached = if stable_mtime {
        cache_lock.read().ok().and_then(|map| {
            map.get(&path)
                .filter(|c| c.len == len && c.modified == modified)
                .cloned()
        })
    } else {
        None
    };
    let catalog = match cached {
        Some(hit) => hit,
        None => {
            let source = read(&path).ok()??;
            let hash = storage::digest(source.as_bytes());
            if let Some(hit) = cache_lock
                .read()
                .ok()
                .and_then(|map| map.get(&path).filter(|c| c.digest == hash).cloned())
            {
                hit
            } else {
                let value: Value = serde_json::from_str(&source).ok()?;
                let entries = value["entries"].as_array().cloned().unwrap_or_default();
                let mut by_id = std::collections::HashMap::with_capacity(entries.len());
                for (idx, row) in entries.iter().enumerate() {
                    if let Some(id) = row["id"].as_str() {
                        by_id.entry(id.to_owned()).or_insert(idx);
                    }
                }
                let arc = Arc::new(CachedProviderCatalog {
                    len,
                    modified,
                    digest: hash,
                    connection_id: text(&value, "connectionId").to_owned(),
                    adapter: text(&value, "adapter").to_owned(),
                    entries,
                    by_id,
                });
                if let Ok(mut map) = cache_lock.write() {
                    if map.len() >= 64 {
                        map.clear();
                    }
                    map.insert(path, Arc::clone(&arc));
                }
                arc
            }
        }
    };
    if catalog.connection_id != identity(p) || (require_adapter && catalog.adapter != p.adapter) {
        return None;
    }
    catalog
        .by_id
        .get(model)
        .and_then(|&idx| catalog.entries.get(idx))
        .cloned()
}

fn cached_entry(root: &Path, p: &Provider, model: &str) -> Option<Value> {
    cached_provider_entry(root, p, model, false)
}

pub(super) fn output_limit(root: &Path, p: &Provider, model: &str) -> Option<u64> {
    // Read the current reference first: a provider catalog can still contain
    // yesterday's limit while metadata has already refreshed.
    if let Ok(remote) = model_metadata::cached_capabilities_arc(root) {
        if let Some(limit) = model_metadata::resolve(&remote, "modelsDev", model)["maxOutputTokens"]
            .as_u64()
            .filter(|limit| *limit > 0)
        {
            return Some(limit);
        }
    }
    if let Some(entry) = cached_entry(root, p, model) {
        if ["codex", "models.dev"].contains(
            &entry["capabilitySources"]["maxOutputTokens"]
                .as_str()
                .unwrap_or(""),
        ) {
            if let Some(limit) = entry["maxOutputTokens"].as_u64().filter(|limit| *limit > 0) {
                return Some(limit);
            }
        }
    }
    None
}

pub(super) fn wire(root: &Path, p: &Provider, model: Option<&str>, incoming: &str) -> String {
    let entry = model.and_then(|model| cached_entry(root, p, model));
    entry_wire(p, entry.as_ref(), incoming)
}

/// Shared by ordinary API and subscription routes. Endpoint order from the
/// service is not a preference: keep the client's native wire when available,
/// then prefer Responses and Messages over a Chat bridge.
pub(super) fn preferred_wire(protocols: &Value, incoming: &str) -> Option<&'static str> {
    let supported = |protocol: &str| {
        protocols
            .as_array()
            .is_some_and(|values| values.iter().any(|value| value == protocol))
    };
    if incoming == "anthropic-messages" && supported("anthropic-messages") {
        Some("anthropic-messages")
    } else if supported("openai-responses") {
        Some("responses")
    } else if supported("anthropic-messages") {
        Some("anthropic-messages")
    } else if supported("chat-completions") {
        Some("chat-completions")
    } else if supported("gemini") {
        Some("gemini")
    } else {
        None
    }
}

fn entry_wire(p: &Provider, entry: Option<&Value>, incoming: &str) -> String {
    let default = if p.codex_api_format.is_empty() {
        "responses"
    } else {
        p.codex_api_format.as_str()
    };
    if let Some(e) = entry {
        if e["protocolsDeclared"] != true {
            if e["catalogEndpoints"] == json!(["gemini"]) {
                return "gemini".into();
            }
            if e["catalogEndpoints"].as_array().is_some_and(|a| {
                !a.is_empty()
                    && !a.iter().any(|v| v == "openai")
                    && a.iter().any(|v| v == "anthropic")
            }) {
                return "anthropic-messages".into();
            }
            return preferred_wire(&e["officialProtocols"], incoming)
                .unwrap_or(default)
                .into();
        }
        return preferred_wire(&e["protocols"], incoming)
            .unwrap_or(default)
            .into();
    }
    default.into()
}

// Explicit adapters and automatic per-model routing follow the same rule as
// resolve_wire. Use the supplied catalog row so publication never reads a stale cache.
fn model_wire(p: &Provider, entry: Option<&Value>, incoming: &str) -> String {
    if p.adapter == "auto" || extension::automatic_adapter(&p.adapter) {
        entry_wire(p, entry, incoming)
    } else {
        p.adapter.clone()
    }
}

#[cfg(test)]
mod client_contract_tests {
    use super::*;
    #[test]
    fn relay_endpoint_types_declare_chat_only_models() {
        assert_eq!(
            protocols(&json!({"endpoint_types":["openai"]})),
            [json!("chat-completions")]
        );
        assert_eq!(
            protocols(&json!({"endpoint_types":["openai","openai_responses","anthropic"]})),
            [
                json!("chat-completions"),
                json!("openai-responses"),
                json!("anthropic-messages")
            ]
        );
        assert!(protocols(&json!({"endpoint_types":["openai_embeddings"]})).is_empty());
    }
    #[test]
    fn responses_support_does_not_declare_native_compact() {
        // A relay row may list Responses without listing compact.
        assert_eq!(
            responses_compact(&json!({"endpoint_types":["openai","openai_responses","anthropic"]})),
            None
        );
        assert_eq!(
            responses_compact(&json!({"supported_endpoints":["/responses"]})),
            None
        );
        assert_eq!(
            responses_compact(&json!({"supported_endpoints":["/v1/responses/compact/"]})),
            Some(true)
        );
        assert_eq!(
            responses_compact(&json!({"supports_responses_compact":false})),
            Some(false)
        );
    }
    #[test]
    fn reasoning_default_prefers_declared_then_nearest_enabled_tier() {
        let levels = |efforts: &[&str]| {
            json!(efforts
                .iter()
                .map(|effort| json!({"effort":effort}))
                .collect::<Vec<_>>())
        };
        assert_eq!(
            default_reasoning_level(&levels(&["low", "high", "max"]), None).as_deref(),
            Some("high")
        );
        assert_eq!(
            default_reasoning_level(&levels(&["none", "low", "medium"]), None).as_deref(),
            Some("medium")
        );
        assert_eq!(
            default_reasoning_level(&levels(&["low", "high"]), Some("low")).as_deref(),
            Some("low")
        );
        assert_eq!(default_reasoning_level(&levels(&["none"]), None), None);
        assert_eq!(default_reasoning_level(&levels(&[]), None), None);
    }
    #[test]
    fn official_index_preserves_first_exact_and_canonical_records() {
        let rows = official_protocol_registry().as_array().unwrap();
        let mut queries = vec!["missing-official-fixture".to_owned(), "".to_owned()];
        for row in rows {
            let id = text(row, "modelId");
            queries.extend([
                id.to_owned(),
                id.to_uppercase(),
                format!("models/{id}"),
                format!("{id}-20260101"),
                format!("{id}-ga"),
            ]);
        }
        for query in queries {
            for unqualified_only in [false, true] {
                let expected = rows
                    .iter()
                    .find(|row| normalize_id(text(row, "modelId")) == normalize_id(&query))
                    .or_else(|| {
                        rows.iter().find(|row| {
                            (!unqualified_only || !text(row, "modelId").contains('/'))
                                && official_model_key(text(row, "modelId"))
                                    == official_model_key(&query)
                        })
                    });
                assert_eq!(
                    official_entry(&query, unqualified_only),
                    expected,
                    "{query}, unqualified: {unqualified_only}"
                );
            }
        }
    }
    #[test]
    fn indexed_enrichment_preserves_provider_facts_and_reference_removal() {
        let entries = vec![
            json!({"id":"model","providerCapabilities":{"contextWindow":500000,"vision":false}}),
            json!({"id":"alias","capabilitySources":{"contextWindow":"models.dev"},"contextWindow":100000}),
            json!({"id":"missing"}),
        ];
        for remote in [
            json!({"modelsDev":[{"modelId":"model","canonicalModelId":"owner/model","aliases":["alias"],"capability":{"contextWindow":900000,"vision":true}}]}),
            json!({"modelsDev":[]}),
            Value::Null,
        ] {
            let expected: Vec<_> = entries
                .iter()
                .cloned()
                .map(|entry| enrich(entry, &remote))
                .collect();
            assert_eq!(enrich_models(entries.clone(), &remote), expected);
        }
    }
    #[test]
    fn imported_and_cached_entries_have_client_membership() {
        let imported = enrich(json!({"id":"imported-fixture"}), &Value::Null);
        assert!(imported["clients"]
            .as_array()
            .unwrap()
            .contains(&json!("codex")));
        for clients in [json!([]), json!(["claude"])] {
            let entry = enrich(
                json!({"id":"cached-fixture","clients":clients}),
                &Value::Null,
            );
            assert_eq!(entry["clients"], clients);
        }
    }
    #[test]
    fn protocol_order_matches_both_client_contracts() {
        let cases: Value =
            serde_json::from_str(include_str!("../../src/shared/protocol-routing-cases.json"))
                .unwrap();
        for case in cases.as_array().unwrap() {
            let mut protocols = case["protocols"].as_array().unwrap().clone();
            for _ in 0..2 {
                let entry = json!({"protocolsDeclared":true,"protocols":protocols});
                for (client, incoming) in [("codex", "responses"), ("claude", "anthropic-messages")]
                {
                    assert_eq!(
                        entry_wire(&Provider::default(), Some(&entry), incoming),
                        case[client].as_str().unwrap(),
                        "{} {client}",
                        case["name"]
                    );
                }
                protocols.reverse();
            }
        }
        assert_eq!(preferred_wire(&json!([]), "responses"), None);
        assert_eq!(preferred_wire(&json!(["unknown"]), "responses"), None);
    }
    #[test]
    fn gemini_membership_merges_endpoints_and_upgrades_only_owned_old_membership() {
        for reverse in [false, true] {
            let mut entries = vec![
                json!({"id":"same-model","protocols":["gemini"],"catalogEndpoints":["gemini"],"clients":["excel"]}),
                json!({"id":"same-model","protocols":["openai-responses"],"catalogEndpoints":["openai"],"clients":["codex","claude"]}),
            ];
            if reverse {
                entries.reverse();
            }
            let rows = merge(entries);
            assert_eq!(rows.len(), 1);
            for client in ["codex", "claude", "excel"] {
                assert!(rows[0]["clients"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(client)));
            }
        }
        let legacy = enrich(
            json!({"id":"old","protocols":["gemini"],"catalogEndpoints":["gemini"],"clients":["excel"]}),
            &Value::Null,
        );
        for client in ["codex", "claude"] {
            assert!(legacy["clients"]
                .as_array()
                .unwrap()
                .contains(&json!(client)));
        }
        let excluded = enrich(
            json!({"id":"old","protocols":["gemini"],"catalogEndpoints":["gemini"],"clients":[]}),
            &Value::Null,
        );
        assert_eq!(excluded["clients"], json!([]));
        assert_eq!(
            entry_wire(&Provider::default(), Some(&legacy), "responses"),
            "gemini"
        );
    }
    #[test]
    fn gemini_effort_catalog_matches_model_controls_and_preserves_other_protocols() {
        let p = Provider {
            adapter: "auto".into(),
            ..Provider::default()
        };
        let root = std::env::temp_dir().join(format!(
            "xwx-effort-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let home = root.join("codex");
        std::fs::create_dir_all(&home).unwrap();
        let catalog = Catalog {
            root: root.clone(),
            codex_home: home.clone(),
            imported: Value::Null,
            selected: String::new(),
            trace_enabled: true,
            defer_publication: false,
        };
        let mut rows = vec![
            json!({"id":"gemini-3.1-pro-preview","protocols":["gemini"],"clients":["codex"],"reasoning":true}),
            json!({"id":"gemini-4-argon","protocols":["gemini"],"clients":["codex"],"reasoning":true,"reasoningLevels":["none","medium","high","max"],"defaultReasoningLevel":"none"}),
            json!({"id":"gemini-unknown","protocols":["gemini"],"clients":["codex"],"reasoning":true,"reasoningLevels":["high"]}),
            json!({"id":"gpt-fixture","protocols":["openai-responses"],"clients":["codex"],"reasoning":true,"reasoningLevels":["low","high"],"defaultReasoningLevel":"high"}),
            json!({"id":"claude-fixture","protocols":["anthropic-messages"],"clients":["codex"],"reasoning":true,"reasoningLevels":["low","medium","high","max"],"defaultReasoningLevel":"max"}),
        ];
        for row in &mut rows {
            row["protocolsDeclared"] = json!(true);
        }
        for _ in 0..2 {
            let rows = catalog.client_defaults(&p, rows.clone());
            assert_eq!(rows[0]["reasoningLevels"], json!(["low", "medium", "high"]));
            assert_eq!(rows[1]["reasoningLevels"], json!(["low", "medium", "high"]));
            assert_eq!(rows[2]["reasoningLevels"], json!([]));
            catalog.publish_codex_catalog(&p, &rows, true).unwrap();
            let value: Value = serde_json::from_str(
                &std::fs::read_to_string(home.join(crate::edition::config::CATALOG_FILE)).unwrap(),
            )
            .unwrap();
            for (index, expected) in [
                (0, json!(["low", "medium", "high"])),
                (1, json!(["low", "medium", "high"])),
                (2, json!([])),
                (3, json!(["low", "high"])),
                (4, json!(["low", "medium", "high", "max"])),
            ] {
                let published = &value["models"][index];
                let levels = published["supported_reasoning_levels"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v["effort"].clone())
                    .collect::<Vec<_>>();
                assert_eq!(json!(levels), expected);
            }
            assert_eq!(value["models"][0]["default_reasoning_level"], "high");
            assert_eq!(value["models"][1]["default_reasoning_level"], "medium");
            assert_eq!(value["models"][0]["supports_reasoning_summaries"], true);
            assert_eq!(
                value["models"][0]["supports_reasoning_summary_parameter"],
                false
            );
            assert_eq!(value["models"][0]["default_reasoning_summary"], "none");
            assert_eq!(value["models"][3]["default_reasoning_level"], "high");
            assert_eq!(value["models"][4]["default_reasoning_level"], "max");
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn gemini_effort_endpoint_restrictions_and_defaults_remain_authoritative() {
        for (declared, expected, default) in [
            (json!([]), json!([]), None),
            (json!(["high"]), json!(["high"]), Some("high")),
            (json!(["none", "low", "max"]), json!(["low"]), Some("low")),
        ] {
            let row = json!({"id":"gemini-4-argon","reasoning":true,"reasoningLevels":declared,"defaultReasoningLevel":"none","capabilitySources":{"reasoningLevels":"provider"}});
            let (levels, selected) = gemini_reasoning_controls(&row);
            assert_eq!(json!(levels), expected);
            assert_eq!(selected.as_deref(), default);
        }
        assert!(gemini_reasoning_controls(&json!({"id":"gemini-4-argon","reasoning":false,"capabilitySources":{"reasoning":"provider"}})).0.is_empty());
        assert_eq!(gemini_reasoning_controls(&json!({"id":"gemini-4-argon","reasoning":false,"capabilitySources":{"reasoning":"fallback"}})).0, ["low","medium","high"]);
    }
    #[test]
    fn gemini_publication_requires_gateway_and_does_not_advertise_effort_controls() {
        let root = std::env::temp_dir().join(format!(
            "xwx-gemini-catalog-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let home = root.join("codex");
        std::fs::create_dir_all(&home).unwrap();
        let catalog = Catalog {
            root: root.clone(),
            codex_home: home.clone(),
            imported: Value::Null,
            selected: String::new(),
            trace_enabled: false,
            defer_publication: false,
        };
        let p = Provider {
            id: "fixture".into(),
            adapter: "auto".into(),
            codex_api_format: "responses".into(),
            ..Provider::default()
        };
        let rows = vec![
            json!({"id":"gemini-native-fixture","protocols":["gemini"],"protocolsDeclared":true,"catalogEndpoints":["gemini"],"clients":["codex","claude"],"reasoning":true,"reasoningLevels":["medium","high"],"defaultReasoningLevel":"medium"}),
            json!({"id":"native-responses-fixture","protocols":["openai-responses"],"protocolsDeclared":true,"clients":["codex"]}),
            json!({"id":"excluded","protocols":["gemini"],"protocolsDeclared":true,"clients":[]}),
        ];
        let path = home.join(crate::edition::config::CATALOG_FILE);
        let native_cache = home.join("models_cache.json");
        std::fs::write(&native_cache, json!({"models":[{"slug":"gemini-native-fixture","supports_reasoning_summaries":true,"supports_reasoning_summary_parameter":true,"supported_reasoning_levels":[{"effort":"high"}],"default_reasoning_level":"high"}]}).to_string()).unwrap();
        for trace in [false, true, false] {
            catalog.publish_codex_catalog(&p, &rows, trace).unwrap();
            let value: Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let models = value["models"].as_array().unwrap();
            assert_eq!(models.len(), 2);
            assert!(models
                .iter()
                .any(|row| row["slug"] == "native-responses-fixture"));
            if trace {
                let gemini = models
                    .iter()
                    .find(|row| row["slug"] == "gemini-native-fixture")
                    .unwrap();
                assert_eq!(gemini["supported_reasoning_levels"], json!([]));
                assert!(gemini.get("default_reasoning_level").is_none());
                assert_eq!(gemini["supports_reasoning_summary_parameter"], false);
                assert_eq!(gemini["supports_reasoning_summaries"], false);
            }
        }
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(native_cache).unwrap();
        std::fs::remove_dir(home).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    #[tokio::test]
    async fn gemini_catalog_reads_native_pages_without_leaking_bearer_credentials() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let requests = Arc::new(AtomicUsize::new(0));
        let observed = requests.clone();
        let app = axum::Router::new().route("/proxy/v1beta/models", axum::routing::get(move |uri:axum::http::Uri, headers:axum::http::HeaderMap| {
            let observed = observed.clone();
            async move {
                assert_eq!(headers.get("x-goog-api-key").unwrap(), "synthetic-gemini-only");
                assert!(headers.get("authorization").is_none());
                let page = observed.fetch_add(1, Ordering::SeqCst);
                let body = if page == 0 {
                    assert!(uri.query().is_none());
                    json!({"models":[
                        {"name":"models/first-fixture","supportedGenerationMethods":["generateContent"]},
                        {"name":"models/embedding-fixture","supportedGenerationMethods":["embedContent"]}
                    ],"nextPageToken":"next/one?"})
                } else {
                    assert_eq!(uri.query(), Some("pageToken=next%2Fone%3F"));
                    json!({"models":[{"name":"models/second-fixture","supportedGenerationMethods":["generateContent","streamGenerateContent"]}]})
                };
                Response::builder().header("content-type", "application/json").body(Body::from(body.to_string())).unwrap()
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let root = std::env::temp_dir().join(format!(
            "xwx-gemini-directory-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let catalog = Catalog {
            root: root.clone(),
            codex_home: root.join("codex"),
            imported: Value::Null,
            selected: String::new(),
            trace_enabled: false,
            defer_publication: false,
        };
        let p = Provider {
            id: "native-directory-fixture".into(),
            base_url: format!("http://{addr}/proxy/v1beta"),
            bearer_token: "synthetic-gemini-only".into(),
            adapter: "gemini".into(),
            codex_api_format: "gemini".into(),
            ..Provider::default()
        };
        let result = catalog.connection_catalog(&p, true).await;
        server.abort();
        let entries = result.unwrap();
        assert_eq!(requests.load(Ordering::SeqCst), 2);
        let rows = entries.as_array().unwrap();
        assert_eq!(rows.len(), 3);
        for id in ["first-fixture", "second-fixture"] {
            let row = rows.iter().find(|row| row["id"] == id).unwrap();
            assert_eq!(row["protocols"], json!(["gemini"]));
            for client in ["codex", "claude"] {
                assert!(row["clients"].as_array().unwrap().contains(&json!(client)));
            }
            assert_eq!(row["reasoningLevels"], json!([]));
        }
        assert_eq!(
            rows.iter()
                .find(|row| row["id"] == "embedding-fixture")
                .unwrap()["clients"],
            json!([])
        );
        std::fs::remove_file(catalog.cache_path(&p)).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    #[test]
    fn instruction_templates_survive_client_publication() {
        let mut template = json!({"model_messages":{"instructions_template":"current native instructions","permissions":{"fixture":true}}});
        let original = template.clone();
        ensure_codex_instructions(&mut template);
        assert_eq!(template, original);
        let mut legacy = json!({"base_instructions":"retained legacy instructions"});
        ensure_codex_instructions(&mut legacy);
        assert_eq!(legacy["base_instructions"], "retained legacy instructions");
        let mut absent = json!({"slug":"codex-auto-review"});
        ensure_codex_instructions(&mut absent);
        assert!(absent["base_instructions"].is_string());
    }
    #[test]
    fn partial_native_rows_keep_policies_and_receive_required_structure() {
        let mut row = json!({"slug":"fixture","shell_type":"disabled","experimental_supported_tools":["native-tool"],"model_messages":{"instructions_template":"native template"}});
        complete_codex_structure(&mut row);
        assert_eq!(row["shell_type"], "disabled");
        assert_eq!(row["experimental_supported_tools"], json!(["native-tool"]));
        assert_eq!(
            row["model_messages"]["instructions_template"],
            "native template"
        );
        assert!(row.get("base_instructions").is_none());
        assert_eq!(row["truncation_policy"]["mode"], "tokens");
        assert_eq!(row["supported_reasoning_levels"], json!([]));
        let mut partial = json!({"slug":"partial","context_window":32768});
        complete_codex_structure(&mut partial);
        assert_eq!(partial["shell_type"], "shell_command");
        assert_eq!(partial["context_window"], 32768);
        assert!(partial["base_instructions"].is_string());
    }
    #[test]
    fn official_protocols_survive_an_empty_openai_directory() {
        let entry = enrich(
            json!({
                "id":"kimi-k3",
                "catalogEndpoints":[],
                "protocolsDeclared":false
            }),
            &json!({"modelsDev":[]}),
        );
        assert!(entry["officialProtocols"]
            .as_array()
            .is_some_and(|p| p.contains(&json!("openai-responses"))));
        assert!(entry["officialProtocols"]
            .as_array()
            .is_some_and(|p| p.contains(&json!("anthropic-messages"))));
        assert_eq!(
            entry_wire(
                &Provider {
                    codex_api_format: "responses".into(),
                    ..Provider::default()
                },
                Some(&entry),
                "responses"
            ),
            "responses"
        );
        assert_eq!(
            entry_wire(
                &Provider {
                    codex_api_format: "responses".into(),
                    ..Provider::default()
                },
                Some(&entry),
                "anthropic-messages"
            ),
            "anthropic-messages"
        );
        assert_eq!(
            entry_wire(
                &Provider {
                    codex_api_format: "chat-completions".into(),
                    ..Provider::default()
                },
                Some(&entry),
                "responses"
            ),
            "responses"
        );
        let flash = enrich(
            json!({
                "id":"deepseek-flash",
                "catalogEndpoints":[],
                "protocolsDeclared":false
            }),
            &json!({"modelsDev":[]}),
        );
        assert!(flash["officialProtocols"]
            .as_array()
            .is_some_and(|p| p.contains(&json!("openai-responses"))));
        assert_eq!(
            entry_wire(
                &Provider {
                    codex_api_format: "responses".into(),
                    ..Provider::default()
                },
                Some(&flash),
                "responses"
            ),
            "responses"
        );
        let k27 = json!({
            "id":"kimi-k2.7-code",
            "catalogEndpoints":[],
            "protocolsDeclared":false,
            "officialProtocols":["chat-completions","anthropic-messages"]
        });
        assert_eq!(
            entry_wire(
                &Provider {
                    codex_api_format: "responses".into(),
                    ..Provider::default()
                },
                Some(&k27),
                "responses"
            ),
            "anthropic-messages"
        );
        assert_eq!(
            entry_wire(
                &Provider {
                    codex_api_format: "responses".into(),
                    ..Provider::default()
                },
                Some(&k27),
                "anthropic-messages"
            ),
            "anthropic-messages"
        );
    }
    #[test]
    fn official_protocol_table_covers_current_provider_models() {
        let official = official_protocol_registry();
        let protocols = |id: &str| -> Vec<String> {
            official
                .as_array()
                .and_then(|rows| rows.iter().find(|row| row["modelId"] == id))
                .and_then(|row| row["protocols"].as_array())
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default()
        };
        assert!(protocols("qwen3.8-max")
            .iter()
            .any(|p| p == "openai-responses"));
        assert!(protocols("qwen3.8-max")
            .iter()
            .any(|p| p == "anthropic-messages"));
        assert_eq!(protocols("qwen3-coder-plus"), vec!["chat-completions"]);
        assert!(protocols("MiniMax-M3")
            .iter()
            .any(|p| p == "anthropic-messages"));
        assert!(protocols("glm-5.3-flash")
            .iter()
            .any(|p| p == "openai-responses"));
        assert!(protocols("kimi-k2.7-code")
            .iter()
            .any(|p| p == "anthropic-messages"));
        assert!(!protocols("kimi-k2.7-code")
            .iter()
            .any(|p| p == "openai-responses"));
        assert!(protocols("gpt-4o").iter().any(|p| p == "openai-responses"));
        assert_eq!(protocols("gpt-3.5-turbo"), vec!["chat-completions"]);
        assert_eq!(protocols("claude-opus-4-7"), vec!["anthropic-messages"]);
        assert_eq!(protocols("mistral-large-4"), vec!["chat-completions"]);
        assert!(protocols("anthropic/claude-opus-4.7")
            .iter()
            .any(|p| p == "anthropic-messages"));
        for id in [
            "qwen3.8-max-0902",
            "qwen3.7-max-2026-05-20",
            "deepseek-v4-pro-0813",
            "deepseek-v4-pro-ga-260813",
        ] {
            let entry = enrich(
                json!({"id":id,"catalogEndpoints":[],"protocolsDeclared":false}),
                &json!({"modelsDev":[]}),
            );
            assert!(
                entry["officialProtocols"]
                    .as_array()
                    .is_some_and(|values| values.contains(&json!("openai-responses"))),
                "{id} must resolve the base official record"
            );
        }
    }
    #[test]
    fn live_new_models_inherit_rules_and_service_declarations_win() {
        for id in [
            "gpt-7-future",
            "openai/gpt-7-future",
            "kimi-k3-future",
            "qwen3.8-max-future",
        ] {
            let entry = enrich(
                json!({"id":id,"catalogEndpoints":["openai"],"protocolsDeclared":false}),
                &json!({"modelsDev":[]}),
            );
            assert_eq!(
                entry_wire(
                    &Provider {
                        codex_api_format: "chat-completions".into(),
                        ..Provider::default()
                    },
                    Some(&entry),
                    "responses"
                ),
                "responses",
                "{id}"
            );
        }
        let declared = enrich(
            json!({"id":"gpt-7-future","catalogEndpoints":["openai"],"protocolsDeclared":true,"protocols":["chat-completions"]}),
            &json!({"modelsDev":[]}),
        );
        assert!(declared["officialProtocols"].is_null());
        assert_eq!(
            entry_wire(&Provider::default(), Some(&declared), "responses"),
            "chat-completions"
        );
        let messages = enrich(
            json!({"id":"gpt-7-future","catalogEndpoints":["anthropic"],"protocolsDeclared":false,"protocols":["anthropic-messages"]}),
            &json!({"modelsDev":[]}),
        );
        assert_eq!(
            entry_wire(&Provider::default(), Some(&messages), "responses"),
            "anthropic-messages"
        );
    }
    #[test]
    fn unknown_models_use_the_connection_default_instead_of_a_guess() {
        let entry = enrich(
            json!({
                "id":"aggregator-unknown-model",
                "catalogEndpoints":[],
                "protocolsDeclared":false
            }),
            &json!({
                "modelsDev":[],
                "litellm":[{
                    "modelId":"aggregator-unknown-model",
                    "capability":{"openAiProtocols":["chat-completions"]}
                }]
            }),
        );
        assert!(
            entry["officialProtocols"].is_null(),
            "a legacy protocol cache must not supply a guessed protocol"
        );
        assert_eq!(
            entry_wire(
                &Provider {
                    codex_api_format: "responses".into(),
                    ..Provider::default()
                },
                Some(&entry),
                "responses"
            ),
            "responses"
        );
        assert_eq!(
            entry_wire(
                &Provider {
                    codex_api_format: "chat-completions".into(),
                    ..Provider::default()
                },
                Some(&entry),
                "responses"
            ),
            "chat-completions"
        );
    }
    fn efforts(levels: &[&str], reasoning: bool, base_url: &str, source: &str) -> Vec<String> {
        let mut row = json!({"reasoning":reasoning,"reasoningLevels":levels});
        if !source.is_empty() {
            row["capabilitySources"] = json!({"reasoningLevels":source});
        }
        codex_reasoning_levels(
            &row,
            &Provider {
                base_url: base_url.into(),
                ..Provider::default()
            },
        )
        .into_iter()
        .filter_map(|level| level["effort"].as_str().map(str::to_owned))
        .collect()
    }
    #[test]
    fn deepseek_contract_levels_stay_scoped_to_the_official_service() {
        assert_eq!(
            efforts(
                &["low", "high", "max"],
                true,
                "https://api.deepseek.com",
                "models.dev"
            ),
            ["none", "low", "high", "max"]
        );
        assert_eq!(
            efforts(&[], true, "https://api.deepseek.com/v1", ""),
            ["none", "low", "high", "max"]
        );
        // A reseller's DeepSeek model keeps its own declared ladder. Ark, for
        // example, does not publish max or none, and adding them would show
        // effort tiers the service never promised.
        assert_eq!(
            efforts(
                &["minimal", "low", "medium", "high"],
                true,
                "https://ark.cn-beijing.volces.com/api/v3",
                "models.dev"
            ),
            ["minimal", "low", "medium", "high"]
        );
        assert_eq!(
            efforts(&[], true, "https://openrouter.ai/api/v1", "models.dev"),
            Vec::<String>::new()
        );
        // Unknown services preserve their exact declared order.
        assert_eq!(
            efforts(
                &["high", "low"],
                true,
                "https://compatible.example/v1",
                "provider"
            ),
            ["high", "low"]
        );
        // Explicit service declarations, including empty lists and a reduced
        // ladder, stay authoritative even on the official endpoint.
        assert_eq!(
            efforts(&[], true, "https://api.deepseek.com", "provider"),
            Vec::<String>::new()
        );
        assert_eq!(
            efforts(&["high"], true, "https://api.deepseek.com", "provider"),
            ["high"]
        );
        // A non-reasoning model never receives invented effort tiers.
        assert_eq!(
            efforts(&[], false, "https://api.deepseek.com", "provider"),
            Vec::<String>::new()
        );
    }
    #[test]
    fn reasoning_level_sources_survive_enrichment() {
        let provider = Provider {
            base_url: "https://api.deepseek.com".into(),
            ..Provider::default()
        };
        let explicit = enrich(
            json!({"id":"deepseek-v4-pro","providerCapabilities":{"reasoning":true,"levels":[]}}),
            &json!({"modelsDev":[]}),
        );
        assert_eq!(
            explicit["capabilitySources"]["reasoningLevels"],
            Value::Null
        );
        assert_eq!(
            codex_reasoning_levels(&explicit, &provider),
            Vec::<Value>::new()
        );
        let remote = json!({"modelsDev":[{
            "modelId":"deepseek-v4-pro",
            "providerId":"deepseek",
            "canonicalModelId":"deepseek/deepseek-v4-pro",
            "aliases":["deepseek/deepseek-v4-pro","deepseek-v4-pro"],
            "referencePriority":0,
            "capability":{"reasoning":true,"levels":["low","high","max"]}
        }]});
        let resolved = enrich(json!({"id":"deepseek-v4-pro"}), &remote);
        assert_eq!(
            resolved["capabilitySources"]["reasoningLevels"],
            json!("models.dev")
        );
        let efforts: Vec<_> = codex_reasoning_levels(&resolved, &provider)
            .into_iter()
            .filter_map(|level| level["effort"].as_str().map(str::to_owned))
            .collect();
        assert_eq!(efforts, ["none", "low", "high", "max"]);
    }
    #[test]
    fn output_limit_is_scoped_to_the_connection_and_requires_provenance() {
        let root = std::env::temp_dir().join(format!(
            "xwx-output-limit-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let provider = Provider {
            id: "budget-test".into(),
            base_url: "https://synthetic.example/v1".into(),
            bearer_token: "synthetic-only".into(),
            ..Provider::default()
        };
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join(format!(
            "provider-{}-models.json",
            &storage::digest(provider.id.as_bytes())[..24]
        ));
        for source in ["fallback", "provider", "codex", "models.dev"] {
            write(&file, &json!({"connectionId":identity(&provider),"entries":[{"id":"model","maxOutputTokens":4096,"capabilitySources":{"maxOutputTokens":source}}]}).to_string()).unwrap();
            assert_eq!(
                output_limit(&root, &provider, "model"),
                if ["fallback", "provider"].contains(&source) {
                    None
                } else {
                    Some(4096)
                }
            );
            assert_eq!(output_limit(&root, &provider, "other-model"), None);
            let changed = Provider {
                bearer_token: "different-synthetic-only".into(),
                ..provider.clone()
            };
            assert_eq!(output_limit(&root, &changed, "model"), None);
        }
        // A relay catalog without a limit falls back to the bundled reference
        // limit for a known model, and stays unknown for an unknown one.
        write(
            &file,
            &json!({"connectionId":identity(&provider),"entries":[{"id":"claude-opus-4-6"}]})
                .to_string(),
        )
        .unwrap();
        assert!(output_limit(&root, &provider, "claude-opus-4-6").is_some_and(|n| n > 8192));
        assert_eq!(
            output_limit(&root, &provider, "gemini-4-argon"),
            Some(65536)
        );
        assert_eq!(output_limit(&root, &provider, "unknown-relay-model"), None);
        write(&file, &json!({"connectionId":identity(&provider),"entries":[{"id":"fresh-budget","maxOutputTokens":8192,"capabilitySources":{"maxOutputTokens":"models.dev"}}]}).to_string()).unwrap();
        let reference = root.join("model-capabilities-cache.json");
        for limit in [32768, 65536] {
            write(&reference, &json!({"version":1,"modelsDev":[{"modelId":"fresh-budget","canonicalModelId":"fixture/fresh-budget","capability":{"maxOutputTokens":limit}}]}).to_string()).unwrap();
            assert_eq!(output_limit(&root, &provider, "fresh-budget"), Some(limit));
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn current_client_default_does_not_replace_service_capacity() {
        let entry =
            json!({"contextWindow":1050000,"capabilitySources":{"contextWindow":"models.dev"}});
        assert_eq!(
            codex_window(&entry, Some(&json!({"context_window":500000}))),
            500000
        );
        assert_eq!(entry["contextWindow"], 1050000);
        let gpt = json!({"id":"gpt-6.1-sol","contextWindow":1050000,"capabilitySources":{"contextWindow":"provider"}});
        assert_eq!(codex_window(&gpt, None), 262144);
        assert_eq!(
            codex_window(&gpt, Some(&json!({"context_window":500000}))),
            500000
        );
        assert_eq!(codex_window(&entry, None), 1050000);
        let recommended = json!({"id":"gpt-6.1-sol","contextWindow":1050000,"capabilitySources":{"contextWindow":"models.dev"},"recommendedContextWindow":600000});
        assert_eq!(
            codex_window(&recommended, Some(&json!({"context_window":500000}))),
            600000
        );
        let provider =
            json!({"contextWindow":128000,"capabilitySources":{"contextWindow":"provider"}});
        assert_eq!(
            codex_window(&provider, Some(&json!({"context_window":500000}))),
            128000
        );
        let unknown =
            json!({"contextWindow":262144,"capabilitySources":{"contextWindow":"fallback"}});
        assert_eq!(
            codex_window(&unknown, Some(&json!({"context_window":500000}))),
            500000
        );
        assert_eq!(codex_window(&unknown, None), 262144);
    }

    #[test]
    fn references_control_capabilities_and_relays_only_filter() {
        let reference = json!({"contextWindow":1050000,"maxOutputTokens":128000,
            "maxInputTokens":922000,"vision":true,"inputModalities":["text","image","pdf"],
            "outputModalities":["text"],"reasoning":true,"levels":["low","high","max"],
            "defaultLevel":"high","toolCalling":true,"structuredOutput":true,"temperature":false});
        let raw = json!({"contextWindow":1000,"maxOutputTokens":100,"maxInputTokens":100,
            "recommendedContextWindow":500,"vision":false,"inputModalities":["text"],
            "outputModalities":["text"],"reasoning":false,"levels":[],"defaultLevel":"none",
            "toolCalling":false,"structuredOutput":false,"temperature":true});
        let entry = json!({"id":"exact-model","protocols":["openai-responses"],
            "protocolsDeclared":true,"providerCapabilities":raw});
        let resolved =
            enrich_with_capabilities(entry.clone(), &Value::Null, reference, None, None, false);
        assert_eq!(resolved["contextWindow"], 1050000);
        assert_eq!(resolved["maxInputTokens"], 922000);
        assert_eq!(resolved["maxOutputTokens"], 128000);
        assert_eq!(resolved["vision"], true);
        assert_eq!(resolved["inputModalities"], json!(["text", "image", "pdf"]));
        assert_eq!(resolved["reasoningLevels"], json!(["low", "high", "max"]));
        assert_eq!(resolved["temperature"], false);
        assert_eq!(resolved["capabilitySources"]["vision"], "models.dev");
        assert!(resolved.get("recommendedContextWindow").is_none());
        assert_eq!(resolved["providerCapabilities"], raw);
        assert_eq!(resolved["id"], "exact-model");
        assert_eq!(resolved["protocols"], json!(["openai-responses"]));
        let empty = enrich_with_capabilities(
            entry.clone(),
            &Value::Null,
            json!({"vision":false,"inputModalities":["text"],"reasoning":true,"levels":[],"toolCalling":false}),
            None,
            None,
            false,
        );
        assert_eq!(empty["vision"], false);
        assert_eq!(empty["toolCalling"], false);
        assert_eq!(empty["reasoningLevels"], json!([]));
        let unknown = enrich_with_capabilities(
            entry,
            &json!({"modelsDev":[]}),
            json!({}),
            None,
            None,
            false,
        );
        assert!(unknown.get("vision").is_none());
        assert!(unknown.get("inputModalities").is_none());
        assert!(unknown.get("reasoningLevels").is_none());
        assert!(unknown["missingCapabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("vision")));
    }

    #[test]
    fn real_vendor_resolution_prefers_model_maker_over_relay_owned_by_and_fallback() {
        let provider = Provider {
            display_name: "Relay Service".into(),
            adapter: "auto".into(),
            ..Provider::default()
        };
        assert_eq!(
            extract_row_vendor(
                &json!({"id":"gui-plus","vendor":"千问","owned_by":"relay-llm-hub"}),
                "gui-plus",
                &provider
            ),
            "千问"
        );
        assert_eq!(
            extract_row_vendor(
                &json!({"id":"gpt-6.3-astra","vendor":"OpenAI","owned_by":"relay-llm-hub"}),
                "gpt-6.3-astra",
                &provider
            ),
            "OpenAI"
        );
        for (id, expected) in [
            ("claude-opus-5-5", "Anthropic"),
            ("us.anthropic.claude-fable-5-1", "Anthropic"),
            ("gemini-3.5-flash", "Google"),
            ("gpt-6.1-sol", "OpenAI"),
            ("codex-auto-review", "OpenAI"),
            ("o3-mini", "OpenAI"),
            ("deepseek-v4-pro", "DeepSeek"),
            ("grok-4.6", "xAI"),
            ("kimi-k3", "Kimi"),
            ("MiniMax-M3", "MiniMax"),
            ("glm-5.3", "智谱"),
            ("qwen3.8-max", "千问"),
            ("doubao-seed-2-0-pro", "豆包"),
            ("mimo-v2.5-pro", "小米"),
            ("gui-plus", "千问"),
            ("amazon-ergo", "Amazon"),
            ("amazon/nova-2-lite-v1", "Amazon"),
            ("microsoft/phi-4", "Microsoft"),
            ("ibm-granite/granite-4.2-8b", "IBM"),
            ("inclusionai/ling-3.0-flash", "Bailing"),
            ("ernie-4.5-turbo", "Baidu"),
            ("yi-lightning", "01.AI"),
            ("nousresearch/hermes-4-405b", "NousResearch"),
            ("upstage/solar-pro-3", "Upstage"),
            ("rekaai/reka-flash-3", "Reka"),
            ("liquid/lfm-2.5-2.6b:free", "Liquid"),
            ("writer/palmyra-x5", "Writer"),
            ("mistral-large-4", "Mistral"),
            ("meta-llama/llama-3.3-70b", "Meta"),
        ] {
            assert_eq!(
                extract_row_vendor(
                    &json!({"id": id, "owned_by": "relay-llm-hub"}),
                    id,
                    &provider
                ),
                expected,
                "{id}"
            );
            assert_eq!(
                extract_row_vendor(&json!({"id": id}), id, &provider),
                expected,
                "no owned_by: {id}"
            );
        }
        assert_eq!(
            extract_row_vendor(
                &json!({"id":"private-custom","owned_by":"system"}),
                "private-custom",
                &provider
            ),
            "Relay Service"
        );
        assert_eq!(
            extract_row_vendor(
                &json!({"id":"private-custom","owned_by":"AcmeLab"}),
                "private-custom",
                &provider
            ),
            "AcmeLab"
        );

        let remote = json!({"modelsDev":[{
            "modelId":"mercury-coder",
            "providerId":"inception",
            "canonicalModelId":"inception/mercury-coder",
            "aliases":["inception/mercury-coder","mercury-coder"],
            "referencePriority":0,
            "capability":{"contextWindow":128000}
        }]});
        let stale = vec![
            json!({"id":"claude-opus-5-5","vendor":"Relay Service"}),
            json!({"id":"claude-sonnet-5-5","vendor":"openai"}),
            json!({"id":"gpt-6.3-astra","vendor":"relay-llm-hub"}),
            json!({"id":"mercury-coder","vendor":"relay-llm-hub"}),
            json!({"id":"gui-plus","vendor":"千问"}),
            json!({"id":"auto","vendor":"Cursor"}),
            json!({"id":"gpt-5.4","vendor":"已配置"}),
            json!({"id":"gpt-5.4","vendor":"导入配置"}),
        ];
        let enriched = enrich_models(stale.clone(), &remote);
        let single: Vec<_> = stale.into_iter().map(|row| enrich(row, &remote)).collect();
        assert_eq!(enriched, single);
        let vendors: Vec<_> = enriched
            .iter()
            .map(|row| row["vendor"].as_str().unwrap_or(""))
            .collect();
        assert_eq!(
            vendors,
            vec![
                "Anthropic",
                "Anthropic",
                "OpenAI",
                "Inception",
                "千问",
                "Cursor",
                "已配置",
                "导入配置",
            ]
        );

        let merged = merge(vec![
            json!({"id":"gui-plus","vendor":"Relay Service","protocols":["anthropic-messages"],"catalogEndpoints":["anthropic"],"clients":["claude"]}),
            json!({"id":"gui-plus","vendor":"千问","protocols":["chat-completions"],"catalogEndpoints":["openai"],"clients":["codex"]}),
        ]);
        assert_eq!(merged[0]["vendor"], "千问");

        // Dynamic selected-provider fallback: unknown models fall back to the
        // currently selected provider (including official subscription channels),
        // never a hard-coded service name.
        let chatgpt_official = Provider {
            display_name: "Personal Account".into(),
            subscription_account_id: "official-chatgpt-1".into(),
            ..Provider::default()
        };
        assert_eq!(
            provider_fallback_vendor(&chatgpt_official),
            "ChatGPT 官方登录"
        );
        let chatgpt_rows = enrich_models_for_provider(
            &chatgpt_official,
            vec![
                json!({"id":"gpt-6-astra","vendor":"ChatGPT 官方登录"}),
                json!({"id":"experimental-router","vendor":"OpenAI"}),
                json!({"id":"custom-preview","vendor":""}),
            ],
            &json!({"modelsDev":[]}),
        );
        assert_eq!(chatgpt_rows[0]["vendor"], "OpenAI");
        assert_eq!(chatgpt_rows[1]["vendor"], "OpenAI");
        assert_eq!(chatgpt_rows[2]["vendor"], "ChatGPT 官方登录");

        let kiro = Provider {
            display_name: "Kiro".into(),
            subscription_account_id: "kiro-1".into(),
            ..Provider::default()
        };
        let kiro_rows = enrich_models_for_provider(
            &kiro,
            vec![
                json!({"id":"auto","vendor":"Kiro"}),
                json!({"id":"amazon-ergo","vendor":"Kiro"}),
                json!({"id":"claude-opus-5.5","vendor":"Kiro"}),
            ],
            &json!({"modelsDev":[]}),
        );
        assert_eq!(kiro_rows[0]["vendor"], "Kiro 订阅");
        assert_eq!(kiro_rows[1]["vendor"], "Amazon");
        assert_eq!(kiro_rows[2]["vendor"], "Anthropic");

        let custom_api = Provider {
            display_name: "我的自建中转".into(),
            adapter: "chat-completions".into(),
            ..Provider::default()
        };
        let custom_rows = enrich_models_for_provider(
            &custom_api,
            vec![
                json!({"id":"openrouter/auto","vendor":"openrouter"}),
                json!({"id":"unknown-model","vendor":"system"}),
                json!({"id":"deepseek-v4-pro","vendor":"system"}),
            ],
            &json!({"modelsDev":[]}),
        );
        assert_eq!(custom_rows[0]["vendor"], "我的自建中转");
        assert_eq!(custom_rows[1]["vendor"], "我的自建中转");
        assert_eq!(custom_rows[2]["vendor"], "DeepSeek");
    }
}
