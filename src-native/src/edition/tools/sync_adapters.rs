//! Pure conversions used by the Rust sync planner. Source files are immutable.
use super::*;
use regex::{Captures, Regex};
use std::collections::HashMap;
use unicode_normalization::UnicodeNormalization;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SkillMode {
    Codex,
    Portable,
}
pub const ANTIGRAVITY_BUILTIN_AGENTS: [&str; 6] = [
    "self",
    "browser",
    "research",
    "image-generator",
    "deepagent",
    "review-agent",
];
pub const ANTIGRAVITY_RULE_BYTE_LIMIT: usize = 24_000;
pub fn antigravity_agent_name(name: &str) -> (String, bool) {
    if ANTIGRAVITY_BUILTIN_AGENTS
        .iter()
        .any(|builtin| builtin.eq_ignore_ascii_case(name))
    {
        (format!("custom-{name}"), true)
    } else {
        (name.to_owned(), false)
    }
}
#[derive(Clone)]
pub struct Converted {
    pub name: String,
    pub content: Vec<u8>,
    pub warnings: Vec<String>,
    pub disabled: bool,
}
#[derive(Clone)]
pub struct Agent {
    pub name: String,
    pub description: String,
    pub body: String,
    pub fields: Value,
    pub original: Vec<u8>,
    pub warnings: Vec<String>,
    pub children: Vec<String>,
    pub denied_children: Vec<String>,
    pub delegates: bool,
    pub allows_any: bool,
    pub forbids: bool,
}
#[derive(serde::Deserialize, serde::Serialize, Clone, PartialEq, Debug)]
pub struct ModelRule {
    pub source: String,
    pub target: String,
}
/// Ordered Agent model rules. Exact names win; prefix rules ending in `*` apply in order.
#[derive(serde::Deserialize, serde::Serialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelMappingTable {
    pub default_reasoning_effort: String,
    pub rules: Vec<ModelRule>,
}
pub const REASONING_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
pub const CANONICAL_EFFORT_LADDER: [&str; 7] =
    ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
const SHARED_FALLBACK_EFFORTS: [&str; 4] = ["low", "medium", "high", "xhigh"];

#[derive(Clone, Default, Debug)]
pub struct ModelEffortCatalog {
    pub known_codex_ids: HashSet<String>,
    /// Lowercase model ID -> canonical ordered supported effort tiers.
    /// An empty vector explicitly marks a model with no configurable reasoning effort tiers.
    pub supported_efforts: HashMap<String, Vec<String>>,
}
impl ModelEffortCatalog {
    #[cfg(test)]
    pub fn with_model_efforts(mut self, model: &str, levels: &[&str]) -> Self {
        self.supported_efforts.insert(
            model.trim().to_ascii_lowercase(),
            levels.iter().map(|s| (*s).to_owned()).collect(),
        );
        self
    }
    pub fn contains_codex_id(&self, model: &str) -> bool {
        self.known_codex_ids.contains(model)
    }
    pub fn supported_efforts_for(&self, model: &str) -> Option<&[String]> {
        let lower = model.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return None;
        }
        self.supported_efforts
            .get(&lower)
            .or_else(|| {
                lower
                    .strip_prefix("models/")
                    .and_then(|bare| self.supported_efforts.get(bare))
            })
            .map(Vec::as_slice)
    }
}
fn effort_rank(effort: &str) -> Option<usize> {
    CANONICAL_EFFORT_LADDER.iter().position(|e| *e == effort)
}
fn nearest_supported_effort<'a>(requested: &str, supported: &'a [String]) -> Option<&'a str> {
    let req_rank = effort_rank(requested)?;
    if requested == "none" {
        return supported
            .iter()
            .filter_map(|level| effort_rank(level).map(|rank| (rank, level.as_str())))
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, level)| level);
    }
    let enabled: Vec<(usize, &str)> = supported
        .iter()
        .filter(|level| level.as_str() != "none")
        .filter_map(|level| effort_rank(level).map(|rank| (rank, level.as_str())))
        .collect();
    let pool = if enabled.is_empty() {
        supported
            .iter()
            .filter_map(|level| effort_rank(level).map(|rank| (rank, level.as_str())))
            .collect()
    } else {
        enabled
    };
    pool.into_iter()
        .min_by(|(a_rank, _), (b_rank, _)| {
            a_rank
                .abs_diff(req_rank)
                .cmp(&b_rank.abs_diff(req_rank))
                // Break exact distance ties upward so medium on [low, high, max]
                // becomes high and xhigh becomes max, matching reasoning.rs.
                .then_with(|| b_rank.cmp(a_rank))
        })
        .map(|(_, level)| level)
}
pub fn resolve_model_effort(
    target_model: Option<&str>,
    raw_effort: &str,
    default_effort: Option<&str>,
    catalog: &ModelEffortCatalog,
    unknown_warning: &str,
    warnings: &mut Vec<String>,
) -> Option<String> {
    let explicit = raw_effort.trim().to_ascii_lowercase();
    let (requested, is_explicit) = if !explicit.is_empty() {
        (explicit, true)
    } else {
        let default = default_effort?;
        (default.trim().to_ascii_lowercase(), false)
    };
    let normalized = if requested == "ultra" {
        "max"
    } else {
        requested.as_str()
    };
    if !CANONICAL_EFFORT_LADDER.contains(&normalized) {
        if is_explicit {
            warnings.push(unknown_warning.into());
        }
        return None;
    }
    let model_label = target_model.map(str::trim).filter(|m| !m.is_empty());
    if let Some(levels) = model_label.and_then(|model| catalog.supported_efforts_for(model)) {
        if levels.is_empty() {
            if is_explicit {
                warnings.push(format!(
                    "目标模型 {} 不支持推理强度设置，已省略",
                    model_label.unwrap_or("")
                ));
            }
            return None;
        }
        if levels.iter().any(|level| level == normalized) {
            if requested != normalized && is_explicit {
                warnings.push(format!(
                    "目标模型 {} 不支持推理强度 {}，已按模型能力调整为 {}",
                    model_label.unwrap_or(""),
                    requested,
                    normalized
                ));
            }
            return Some(normalized.to_owned());
        }
        if let Some(picked) = nearest_supported_effort(normalized, levels) {
            let label = model_label.unwrap_or("");
            if is_explicit {
                warnings.push(format!(
                    "目标模型 {label} 不支持推理强度 {requested}，已按模型能力调整为 {picked}"
                ));
            } else {
                warnings.push(format!(
                    "目标模型 {label} 不支持默认推理档位 {requested}，已按模型能力调整为 {picked}"
                ));
            }
            return Some(picked.to_owned());
        }
        return None;
    }
    if !is_explicit {
        return Some(normalized.to_owned());
    }
    if SHARED_FALLBACK_EFFORTS.contains(&normalized) {
        Some(normalized.to_owned())
    } else {
        warnings.push(unknown_warning.into());
        None
    }
}
impl ModelMappingTable {
    fn resolve(&self, model: &str) -> Option<&str> {
        resolve_model_rules(&self.rules, model)
    }
    /// Keeps valid rules in their saved order; returns None for a missing or unusable table.
    pub fn from_value(value: &Value) -> Option<Self> {
        let rules = parse_model_rules(&value["rules"])?;
        let effort = clean(&value["defaultReasoningEffort"]).to_lowercase();
        Some(Self {
            default_reasoning_effort: if REASONING_EFFORTS.contains(&effort.as_str()) {
                effort
            } else {
                default_model_mapping().default_reasoning_effort.clone()
            },
            rules,
        })
    }
}
pub fn parse_model_rules(value: &Value) -> Option<Vec<ModelRule>> {
    let rules = value.as_array()?;
    Some(
        rules
            .iter()
            .map(|rule| ModelRule {
                source: clean(&rule["source"]).to_lowercase(),
                target: clean(&rule["target"]),
            })
            .filter(|rule| !rule.source.is_empty() && !rule.target.is_empty())
            .collect(),
    )
}
fn resolve_model_rules<'a>(rules: &'a [ModelRule], model: &str) -> Option<&'a str> {
    rules
        .iter()
        .find(|rule| rule.source == model)
        .or_else(|| {
            rules.iter().find(|rule| {
                rule.source
                    .strip_suffix('*')
                    .is_some_and(|prefix| !prefix.is_empty() && model.starts_with(prefix))
            })
        })
        .map(|rule| rule.target.as_str())
}
pub fn default_model_mapping() -> &'static ModelMappingTable {
    static TABLE: std::sync::LazyLock<ModelMappingTable> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("sync-model-mapping.json"))
            .expect("embedded synchronization model mapping table")
    });
    &TABLE
}
pub fn default_claude_model_mapping() -> &'static [ModelRule] {
    static RULES: std::sync::LazyLock<Vec<ModelRule>> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("sync-claude-model-mapping.json"))
            .expect("embedded Claude model mapping table")
    });
    &RULES
}
pub fn default_kiro_model_mapping() -> &'static [ModelRule] {
    static RULES: std::sync::LazyLock<Vec<ModelRule>> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("sync-kiro-model-mapping.json"))
            .expect("embedded Kiro model mapping table")
    });
    &RULES
}
fn kiro_model<'a>(model: &str, rules: &'a [ModelRule]) -> Option<&'a str> {
    let target = resolve_model_rules(rules, &model.trim().to_ascii_lowercase())?;
    if target.eq_ignore_ascii_case("inherit") {
        None
    } else {
        Some(target)
    }
}
fn re(pattern: &'static str) -> Regex {
    // Only fixed source-code patterns enter this cache, never user names or contents.
    static PATTERNS: std::sync::LazyLock<std::sync::RwLock<HashMap<&'static str, Regex>>> =
        std::sync::LazyLock::new(|| std::sync::RwLock::new(HashMap::new()));
    if let Some(found) = PATTERNS.read().unwrap().get(pattern) {
        return found.clone();
    }
    PATTERNS
        .write()
        .unwrap()
        .entry(pattern)
        .or_insert_with(|| dynamic_re(pattern))
        .clone()
}
fn dynamic_re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("static sync pattern")
}
fn clean(v: &Value) -> String {
    v.as_str().unwrap_or("").trim().into()
}
fn readable(v: &serde_yaml_ng::Value) -> String {
    use serde_yaml_ng::Value as Yaml;
    match v {
        Yaml::Null => String::new(),
        Yaml::String(s) => re(r"\s+").replace_all(s.trim(), " ").into_owned(),
        Yaml::Sequence(items) => items
            .iter()
            .map(readable)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("; "),
        Yaml::Mapping(items) => items
            .iter()
            .filter_map(|(key, value)| {
                let value = readable(value);
                let key = key.as_str()?;
                (!value.is_empty()).then(|| format!("{key}: {value}"))
            })
            .collect::<Vec<_>>()
            .join("; "),
        Yaml::Bool(v) => v.to_string(),
        Yaml::Number(v) => v.to_string(),
        Yaml::Tagged(_) => String::new(),
    }
}
fn readable_fields(bytes: &[u8]) -> HashMap<String, String> {
    let source = String::from_utf8_lossy(bytes)
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut lines = source.lines();
    if lines.next().unwrap_or("").trim() != "---" {
        return HashMap::new();
    }
    let header = lines
        .take_while(|s| !["---", "..."].contains(&s.trim()))
        .collect::<Vec<_>>()
        .join("\n");
    let parsed: serde_yaml_ng::Value =
        serde_yaml_ng::from_str(&header).unwrap_or(serde_yaml_ng::Value::Null);
    parsed
        .as_mapping()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| Some((key.as_str()?.to_string(), readable(value))))
        .collect()
}
fn unique(items: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|s| !s.is_empty() && seen.insert(s.clone()))
        .collect()
}
fn split_items(s: &str, whitespace: bool) -> Vec<String> {
    let mut out = vec![];
    let mut current = String::new();
    let (mut depth, mut quote, mut escape) = (0usize, None, false);
    for c in s.chars() {
        if escape {
            current.push(c);
            escape = false;
            continue;
        }
        if let Some(q) = quote {
            current.push(c);
            if c == '\\' && q == '"' {
                escape = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' => {
                quote = Some(c);
                current.push(c);
            }
            '(' | '[' | '{' => {
                depth += 1;
                current.push(c);
            }
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                current.push(c);
            }
            c if depth == 0 && (c == ',' || (whitespace && c.is_whitespace())) => {
                out.push(current.trim().trim_matches(['\'', '"']).into());
                current.clear();
            }
            _ => current.push(c),
        }
    }
    out.push(current.trim().trim_matches(['\'', '"']).into());
    unique(out)
}
fn split_list(s: &str) -> Vec<String> {
    split_items(s, false)
}
fn list(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => split_list(s),
        Value::Array(a) => unique(a.iter().flat_map(list).collect()),
        _ => vec![],
    }
}
fn tool_list(value: &Value) -> Vec<String> {
    match value {
        Value::String(s) => split_items(s, true),
        Value::Array(items) => unique(items.iter().flat_map(tool_list).collect()),
        _ => vec![],
    }
}

struct ToolBinding {
    name: &'static str,
    operation: &'static str,
    call: &'static str,
}

fn tool_binding(source: &str) -> Option<ToolBinding> {
    let (name, operation, call) = match source {
        "Read" => ("exec_command", "read files", "`exec_command` with `cmd` set to `Get-Content -LiteralPath '<path>'` on PowerShell or `cat -- '<path>'` on POSIX"),
        "Grep" => ("exec_command", "search file contents", "`exec_command` with `cmd` set to `rg -n -- '<pattern>' '<path>'`. If `rg` is unavailable, use `Select-String -LiteralPath '<path>' -Pattern '<pattern>'` on PowerShell or `grep -n -- '<pattern>' '<path>'` on POSIX, adjusting for directory searches"),
        "Glob" => ("exec_command", "list matching paths", "`exec_command` with `cmd` set to `rg --files -g '<glob>' -- '<path>'`. If `rg` is unavailable, use `Get-ChildItem -LiteralPath '<path>' -Recurse -File` on PowerShell or `find '<path>' -type f` on POSIX and filter the returned paths by the same glob"),
        "Bash" => ("exec_command", "run Bash commands", "`exec_command` with `cmd` set to the command and `shell` set to an available Bash executable"),
        "PowerShell" => ("exec_command", "run PowerShell commands", "`exec_command` with `cmd` set to the command and `shell` set to an available PowerShell executable"),
        "Edit" => ("apply_patch", "make targeted edits", "`apply_patch` with patch text as its input, using an `*** Update File` section"),
        "Write" => ("apply_patch", "create or overwrite whole files", "`apply_patch` with patch text as its input, using an `*** Add File` or `*** Update File` section as appropriate"),
        "AskUserQuestion" => ("request_user_input", "request structured user input", "`request_user_input` with `questions` containing `id`, `header`, `question`, and `options` when exposed, or `functions.request_user_input_async` with `questions` containing `title` and optional string `options`"),
        "WebSearch" => ("web_search", "search the web", "the session's native `web_search` tool using its advertised search schema"),
        "Agent" | "Task" => ("spawn_agent", "delegate to a subagent", "`spawn_agent` or `collaboration.spawn_agent` when exposed. Pass the task in `message`. Select a named role with `agent_type` only when the schema provides it. If `task_name` is required, use it as the task identifier"),
        "SendMessage" | "send_input" => ("send_message", "message a subagent", "`collaboration.send_message` with `target` and `message` for a running agent, or `collaboration.followup_task` with `target` and `message` to assign a new turn, when exposed. Use the returned agent identifier"),
        "Monitor" => ("list_agents", "check or wait for subagents", "`collaboration.list_agents` to inspect status or `collaboration.wait_agent` with `timeout_ms` to wait, when exposed"),
        "TaskStop" => ("interrupt_agent", "interrupt a subagent", "`collaboration.interrupt_agent` with the returned agent identifier in `target`, when exposed"),
        "Skill" => ("$skill-name", "load a skill", "the installed Codex skill by `$skill-name`"),
        _ => return None,
    };
    Some(ToolBinding {
        name,
        operation,
        call,
    })
}

fn tool_rules(fields: &Value, key: &str, notes: &mut Vec<String>, warnings: &mut Vec<String>) {
    let Some(value) = fields.get(key) else { return };
    let denied = matches!(key, "disallowedTools" | "disallowed-tools");
    let tools = tool_list(value);
    if tools.is_empty() && (value.is_null() || denied || key == "allowed-tools") {
        return;
    }
    if key == "permissions" {
        warnings.push(
            "工具权限未迁移：Codex Skill 继续使用目标会话的权限，源 `permissions` 未应用。".into(),
        );
        return;
    }
    if key == "allowed-tools" {
        warnings.push("工具权限未迁移：Claude Skill `allowed-tools` 的预授权不适用于 Codex，调用仍受目标会话的审批策略约束。".into());
    } else {
        warnings.push(format!(
            "工具权限未等价迁移：`{key}` 只生成行为约束，Codex 不会据此强制允许或禁止工具。"
        ));
    }
    if tools.is_empty() && key == "tools" {
        notes.push("- Do not call tools.".into());
    } else if key == "tools" {
        notes.push("- Restrict tool use to the operations listed by `tools`. Explicit prohibitions take precedence.".into());
    }
    for item in tools {
        let (source, scope) = item.split_once('(').unwrap_or((&item, ""));
        let Some(binding) = tool_binding(source.trim()) else {
            if !source.starts_with("mcp__") {
                warnings.push(format!("工具 `{item}` 没有已核实的 Codex 对应调用。"));
            }
            if denied || !source.starts_with("mcp__") {
                notes.push(format!(
                    "- {} `{item}`.",
                    if denied {
                        "Do not use the source capability"
                    } else {
                        "Unmapped source capability"
                    }
                ));
            } else {
                notes.push(format!("- Use `{item}` only if the current session advertises that MCP tool. Follow its schema."));
            }
            continue;
        };
        if denied && !scope.is_empty() && matches!(source.trim(), "Agent" | "Task") {
            notes.push(format!(
                "- Do not delegate to the roles in `{item}` via `spawn_agent`."
            ));
            continue;
        }
        let scope = if scope.is_empty() {
            String::new()
        } else {
            format!(" Scope the operation to `{item}`.")
        };
        let instruction = if denied {
            format!(
                "Do not {} via `{}` or another tool.",
                binding.operation, binding.name
            )
        } else {
            format!("To {}, use {}.", binding.operation, binding.call)
        };
        notes.push(format!("- `{source}`: {instruction}{scope}"));
    }
}
pub fn safe_name(value: &str, skill: bool) -> String {
    let normalized = value
        .nfkd()
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .collect::<String>()
        .to_lowercase();
    let result = re(if skill { r"[^a-z0-9]+" } else { r"[^a-z]+" })
        .replace_all(&normalized, "-")
        .trim_matches('-')
        .to_string();
    let mut result = if result.is_empty() {
        if skill {
            "imported-skill"
        } else {
            "custom-agent"
        }
        .into()
    } else {
        result
    };
    if skill {
        result = result
            .chars()
            .take(64)
            .collect::<String>()
            .trim_end_matches('-')
            .into();
        if reserved(&result) {
            result = format!("x-{result}");
        }
    }
    result
}
pub fn reserved(name: &str) -> bool {
    re(r"(?i)^(con|prn|aux|nul|com[1-9]|lpt[1-9])$").is_match(name)
}
fn yaml(source: &str) -> Result<Value> {
    if source.len() > 2 * 1024 * 1024 {
        return Err("YAML frontmatter 超过安全上限".into());
    }
    let parsed: serde_yaml_ng::Value =
        serde_yaml_ng::from_str(source).map_err(|_| "YAML frontmatter 无效，源文件已保留")?;
    if !parsed.is_mapping() && !parsed.is_null() {
        return Err("YAML frontmatter 顶层必须是映射".into());
    }
    if parsed.is_null() {
        Ok(json!({}))
    } else {
        serde_json::to_value(parsed)
            .map_err(|_| "YAML frontmatter 必须使用字符串键且不能包含私有类型".into())
    }
}
fn split(source: &[u8], optional: bool) -> Result<(Value, String, Vec<String>)> {
    let source = std::str::from_utf8(source)
        .map_err(|_| "源文件不是有效 UTF-8")?
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut lines = source.lines();
    if lines.next().unwrap_or("").trim() != "---" {
        return if optional {
            Ok((
                json!({}),
                source,
                vec!["SKILL.md 缺少 YAML frontmatter，已从目录名和正文生成标准字段".into()],
            ))
        } else {
            Err("Agent 缺少 YAML frontmatter".into())
        };
    }
    let mut header = vec![];
    let mut closed = false;
    for line in lines.by_ref() {
        if ["---", "..."].contains(&line.trim()) {
            closed = true;
            break;
        }
        header.push(line);
    }
    if !closed {
        return Err("YAML frontmatter 没有结束分隔符".into());
    }
    Ok((
        yaml(&header.join("\n"))?,
        lines.collect::<Vec<_>>().join("\n"),
        vec![],
    ))
}
fn infer_description(body: &str, fallback: &str) -> String {
    body.lines()
        .map(|s| s.trim().trim_start_matches(['#', '-', '*', '>']).trim())
        .find(|s| !s.is_empty())
        .unwrap_or(fallback)
        .chars()
        .take(200)
        .collect()
}
fn escaped(source: &str, at: usize) -> bool {
    source.as_bytes()[..at]
        .iter()
        .copied()
        .rev()
        .take_while(|c| *c == b'\\')
        .count()
        % 2
        == 1
}
fn replace_unescaped(
    source: &str,
    pattern: &Regex,
    mut render: impl FnMut(&Captures<'_>) -> String,
) -> String {
    let mut out = String::new();
    let mut cursor = 0;
    for caps in pattern.captures_iter(source) {
        let m = caps.get(0).unwrap();
        out.push_str(&source[cursor..m.start()]);
        if escaped(source, m.start()) {
            out.push_str(m.as_str());
        } else {
            out.push_str(&render(&caps));
        }
        cursor = m.end();
    }
    out.push_str(&source[cursor..]);
    out
}
fn runtime_with_markers(
    body: &str,
    skill: bool,
    portable: bool,
    warnings: &mut Vec<String>,
) -> String {
    if !body.contains('$') {
        return body.to_owned();
    }
    let mut body = body.to_owned();
    let markers: [(&str, &str); 5] = if portable {
        [
            ("CLAUDE_PROJECT_DIR", "<project-root>"),
            ("CLAUDE_SESSION_ID", "<session-id>"),
            ("CLAUDE_EFFORT", "<reasoning-effort>"),
            ("CLAUDE_PLUGIN_ROOT", "<unavailable-claude-plugin-root>"),
            ("CLAUDE_PLUGIN_DATA", "<unavailable-claude-plugin-data>"),
        ]
    } else {
        [
            ("CLAUDE_PROJECT_DIR", "__CODEX_PROJECT_ROOT__"),
            ("CLAUDE_SESSION_ID", "__CODEX_SESSION_ID__"),
            ("CLAUDE_EFFORT", "__CODEX_REASONING_EFFORT__"),
            (
                "CLAUDE_PLUGIN_ROOT",
                if skill {
                    "__CODEX_UNAVAILABLE_CLAUDE_PLUGIN_ROOT__"
                } else {
                    "__CLAUDE_PLUGIN_ROOT_UNAVAILABLE__"
                },
            ),
            (
                "CLAUDE_PLUGIN_DATA",
                if skill {
                    "__CODEX_UNAVAILABLE_CLAUDE_PLUGIN_DATA__"
                } else {
                    "__CLAUDE_PLUGIN_DATA_UNAVAILABLE__"
                },
            ),
        ]
    };
    for (label, marker) in markers {
        if !body.contains(label) {
            continue;
        }
        let pattern = dynamic_re(&if skill {
            format!(r"\$\{{{label}\}}|\${label}\b")
        } else {
            format!(r"\$\{{{label}\}}")
        });
        let next = replace_unescaped(&body, &pattern, |_| marker.into());
        if next != body {
            warnings.push(format!(
                "{label} 已改写为显式运行时标记；使用前需要确认实际值"
            ));
            body = next;
        }
    }
    body = replace_unescaped(&body, &re(r"\$\{user_config\.([^}\n]+)\}"), |c| {
        let key = re(r"[^A-Za-z0-9_-]+")
            .replace_all(&c[1], "_")
            .trim_matches('_')
            .to_string();
        if portable {
            format!("<unavailable-user-config-{}>", key.to_lowercase())
        } else if skill {
            format!("__CODEX_UNAVAILABLE_USER_CONFIG_{}__", key.to_uppercase())
        } else {
            format!("__CLAUDE_USER_CONFIG_{key}_UNAVAILABLE__")
        }
    });
    body
}
fn runtime(body: &str, skill: bool, warnings: &mut Vec<String>) -> String {
    runtime_with_markers(body, skill, false, warnings)
}
fn frontmatter_field(original: &str, key: &str, new_value: &str) -> Result<String> {
    let normalized = original.replace("\r\n", "\n");
    let mut lines: Vec<String> = normalized.lines().map(str::to_owned).collect();
    let close = (1..lines.len())
        .find(|i| ["---", "..."].contains(&lines[*i].trim()))
        .ok_or("frontmatter 未闭合")?;
    let matching = (1..close).find(|i| lines[*i].starts_with(&format!("{key}:")));
    let replacement = format!("{key}: {}", serde_json::to_string(new_value).map_err(err)?);
    if let Some(i) = matching {
        if lines
            .get(i + 1)
            .is_some_and(|l| l.starts_with(' ') || l.starts_with('\t'))
        {
            return Err(format!("{key} 使用多行布局，无法安全规范化，请修正源文件"));
        }
        lines[i] = replacement;
    } else {
        lines.insert(close, replacement);
    }
    Ok(lines.join(if original.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }) + "\n")
}
pub fn parse_claude_agent(bytes: &[u8], filename: &str) -> Result<Agent> {
    let (mut fields, body, mut warnings) = split(bytes, false)?;
    let mut original = std::str::from_utf8(bytes).map_err(err)?.to_string();
    let candidate = Path::new(filename)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .trim_end_matches(".agent.md")
        .trim_end_matches(".md")
        .to_string();
    let camel = re(r"([a-z0-9])([A-Z])")
        .replace_all(&candidate, "$1-$2")
        .to_string();
    let name = clean(&fields["name"]);
    let name = if !re(r"^[a-z]+(-[a-z]+)*$").is_match(&name) {
        let next = safe_name(&camel, false);
        original = frontmatter_field(&original, "name", &next)?;
        fields["name"] = json!(next);
        warnings.push("源文件保持不变；目标 Agent 名称已根据文件名规范化".into());
        next
    } else {
        name
    };
    let description = clean(&fields["description"]);
    let description = if description.is_empty() {
        let next = infer_description(&body, &format!("{name} 代理"));
        original = frontmatter_field(&original, "description", &next)?;
        fields["description"] = json!(next);
        warnings.push("源文件保持不变；description 已从正文推断，请复核".into());
        next
    } else {
        description
    };
    let tools = tool_list(&fields["tools"]);
    let denied = tool_list(&fields["disallowedTools"]);
    let delegation = |items: &[String]| {
        let mut any = false;
        let mut children = vec![];
        for item in items {
            if let Some(c) = re(r"(?i)^(Agent|Task)\s*(?:\((.*)\))?$").captures(item) {
                any = true;
                if let Some(v) = c.get(2) {
                    children.extend(split_list(v.as_str()));
                }
            }
        }
        (any, unique(children))
    };
    let (declares, children) = delegation(&tools);
    let (deny_declares, denied_children) = delegation(&denied);
    let denies_all = denied
        .iter()
        .any(|s| s.eq_ignore_ascii_case("Agent") || s.eq_ignore_ascii_case("Task"));
    let forbids = denies_all || (fields.get("tools").is_some() && !declares);
    let children = children
        .into_iter()
        .filter(|s| !denied_children.contains(s))
        .collect();
    let delegates = !forbids && (fields.get("tools").is_none() || declares);
    // Claude ignores Agent(a,b)'s name restriction inside a file subagent.
    // Preserve the actual runtime capability for project depth inference.
    let allows_any = delegates;
    let _ = deny_declares;
    Ok(Agent {
        name,
        description,
        body: body.trim().into(),
        fields,
        original: original.into_bytes(),
        warnings,
        children,
        denied_children,
        delegates,
        allows_any,
        forbids,
    })
}
#[cfg(test)]
pub fn claude_agent_to_codex(agent: &Agent, known: &HashSet<String>) -> Result<Converted> {
    claude_agent_with_mapping(
        agent,
        known,
        default_model_mapping(),
        &ModelEffortCatalog::default(),
    )
}
pub fn claude_agent_with_mapping(
    agent: &Agent,
    known: &HashSet<String>,
    mapping: &ModelMappingTable,
    catalog: &ModelEffortCatalog,
) -> Result<Converted> {
    let mut warnings = agent.warnings.clone();
    let mut notes = vec![];
    let fields = &agent.fields;
    for key in ["tools", "disallowedTools"] {
        tool_rules(fields, key, &mut notes, &mut warnings);
    }
    if agent.forbids {
        notes.push("- 不要启动子 Agent。".into());
    } else if !agent.children.is_empty() {
        let mut exact = vec![];
        let mut external = vec![];
        for name in &agent.children {
            if known.contains(name) {
                exact.push(name.clone());
            } else {
                match name.to_lowercase().as_str() {
                    "explore" => exact.push("Explore → explorer".into()),
                    "general-purpose" => exact.push("general-purpose → default".into()),
                    "plan" => warnings
                        .push("Claude Plan 没有可靠的 Codex 等价 Agent，未按名称调用".into()),
                    _ => {
                        external.push(name.clone());
                        warnings.push(format!(
                            "子 Agent {name} 不在同步集合中，只保留为可用时的提示"
                        ));
                    }
                }
            }
        }
        if !exact.is_empty() {
            notes.push(format!("- 可委派给：{}。", exact.join("、")));
        }
        if !external.is_empty() {
            notes.push(format!(
                "- 仅在确实存在时委派给这些外部 Agent：{}。",
                external.join("、")
            ));
        }
    } else if agent.delegates
        && ["tools", "disallowedTools"].iter().any(|key| {
            tool_list(&fields[*key])
                .iter()
                .any(|tool| re(r"(?i)^(Agent|Task)\s*(?:\((.*)\))?$").is_match(tool))
        })
    {
        notes.push("- 可按需委派子 Agent。".into());
    }
    if !agent.denied_children.is_empty() {
        notes.push(format!(
            "- 不要委派给：{}。",
            agent
                .denied_children
                .iter()
                .map(|name| match name.to_lowercase().as_str() {
                    "explore" => "explorer",
                    "general-purpose" => "default",
                    _ => name.as_str(),
                })
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    let skills = list(&fields["skills"]);
    if !skills.is_empty() {
        notes.push(format!(
            "- 相关任务按需加载 Skills：{}。",
            skills
                .iter()
                .map(|s| format!("${}", s.trim_start_matches(['$', '/'])))
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if fields.get("mcpServers").is_some()
        || tool_list(&fields["tools"])
            .iter()
            .any(|s| s.starts_with("mcp__"))
    {
        fn names(value: &Value, output: &mut Vec<String>) {
            match value {
                Value::String(s) => output.extend(split_list(s)),
                Value::Array(values) => {
                    for v in values {
                        names(v, output);
                    }
                }
                Value::Object(fields) => {
                    if let Some(name) = fields.get("name").and_then(Value::as_str) {
                        output.push(name.to_owned());
                    } else if !fields.keys().any(|k| {
                        ["type", "command", "args", "env", "url", "headers"].contains(&k.as_str())
                    }) {
                        output.extend(fields.keys().cloned());
                    }
                }
                _ => {}
            }
        }
        let mut servers = vec![];
        names(&fields["mcpServers"], &mut servers);
        for tool in tool_list(&fields["tools"]) {
            if let Some(server) = tool
                .strip_prefix("mcp__")
                .and_then(|s| s.split("__").next())
                .filter(|s| !s.is_empty() && *s != "*")
            {
                servers.push(server.into());
            }
        }
        let servers = unique(servers);
        if !servers.is_empty() {
            notes.push(format!(
                "- 需要 MCP 服务：{}；不可用时报告缺失，勿猜测工具权限。",
                servers.join("、")
            ));
        }
        warnings.push("MCP 依赖仅保留说明；内联配置、环境变量和凭据不会复制或执行".into());
    }
    if let Some(turns) = fields["maxTurns"].as_u64().filter(|n| *n > 0) {
        notes.push(format!("- 尽量在 {turns} 个 Agent 回合内完成并返回结果。"));
    }
    for key in [
        "permissionMode",
        "hooks",
        "memory",
        "background",
        "isolation",
        "initialPrompt",
        "color",
    ] {
        if fields.get(key).is_some() {
            warnings.push(format!(
                "Claude {key} 没有安全的一一映射，未转换为 Codex 可执行配置"
            ));
        }
    }
    for key in fields.as_object().unwrap().keys().filter(|key| {
        ![
            "name",
            "description",
            "tools",
            "disallowedTools",
            "skills",
            "mcpServers",
            "maxTurns",
            "effort",
            "model",
            "permissionMode",
            "hooks",
            "memory",
            "background",
            "isolation",
            "initialPrompt",
            "color",
        ]
        .contains(&key.as_str())
    }) {
        warnings.push(format!(
            "Claude Agent 扩展字段 {key} 未复制为 Codex 可执行字段"
        ));
    }
    let body = runtime(&agent.body, false, &mut warnings);
    let body = rewrite_tool_calls(&body);
    let body = if body.is_empty() {
        format!("完成 {} 职责范围内的任务。", agent.name)
    } else {
        body
    };
    let instructions = if notes.is_empty() {
        body
    } else {
        format!("## 补充约束\n\n{}\n\n{body}", notes.join("\n"))
    } + "\n";
    let mut doc = DocumentMut::new();
    doc["name"] = value(agent.name.clone());
    doc["description"] = value(agent.description.clone());
    let model = clean(&fields["model"]);
    match mapping.resolve(&model.to_ascii_lowercase()) {
        Some("inherit") => {}
        Some(target) => doc["model"] = value(target),
        None if model.is_empty() || model.eq_ignore_ascii_case("inherit") => {}
        None if catalog.contains_codex_id(&model)
            || mapping.rules.iter().any(|rule| rule.target == model) =>
        {
            doc["model"] = value(model);
        }
        None => {
            warnings
                .push("Claude model 没有配置对应的 Codex 模型映射，目标继续继承当前模型".into());
        }
    }
    let resolved_model = doc.get("model").and_then(Item::as_str).map(str::to_owned);
    let raw_effort = clean(&fields["effort"]);
    if let Some(effort) = resolve_model_effort(
        resolved_model.as_deref(),
        &raw_effort,
        Some(mapping.default_reasoning_effort.as_str()),
        catalog,
        "Claude effort 不在 Codex 共享范围内，已省略",
        &mut warnings,
    ) {
        doc["model_reasoning_effort"] = value(effort);
    }
    doc["developer_instructions"] = value(instructions);
    let rendered = format!(
        "# Generated by XwX Deck; source files remain unchanged.\n{}",
        doc
    );
    rendered.parse::<DocumentMut>().map_err(err)?;
    Ok(Converted {
        name: agent.name.clone(),
        content: rendered.into_bytes(),
        warnings: unique(warnings),
        disabled: false,
    })
}
fn parse_codex_agent_document(bytes: &[u8]) -> Result<DocumentMut> {
    let source = std::str::from_utf8(bytes)
        .map_err(|_| "Agent TOML 不是 UTF-8")?
        .trim_start_matches('\u{feff}');
    source
        .parse::<DocumentMut>()
        .map_err(|_| "Agent TOML 无效，源文件已保留".into())
}
pub fn apply_claude_model_mapping(agent: &Agent, rules: &[ModelRule]) -> Result<Vec<u8>> {
    if rules.is_empty() {
        return Ok(agent.original.clone());
    }
    let current = clean(&agent.fields["model"]);
    if current.is_empty() {
        return Ok(agent.original.clone());
    }
    let Some(mapped) = resolve_model_rules(rules, &current.to_ascii_lowercase()) else {
        return Ok(agent.original.clone());
    };
    let mut fields = agent.fields.clone();
    let Some(map) = fields.as_object_mut() else {
        return Ok(agent.original.clone());
    };
    if mapped.eq_ignore_ascii_case("inherit") {
        map.remove("model");
    } else if mapped == current {
        return Ok(agent.original.clone());
    } else {
        map.insert("model".into(), json!(mapped));
    }
    let yaml = serde_yaml_ng::to_string(&fields).map_err(err)?;
    Ok(format!("---\n{yaml}---\n\n{}\n", agent.body.trim()).into_bytes())
}
pub fn codex_agent_with_claude_rules(
    bytes: &[u8],
    filename: &str,
    claude_rules: &[ModelRule],
    catalog: &ModelEffortCatalog,
) -> Result<(Converted, Converted)> {
    let doc = parse_codex_agent_document(bytes)?;
    let mut warnings = vec![];
    let raw = doc.get("name").and_then(Item::as_str).unwrap_or("");
    let raw_name = if raw.trim().is_empty() {
        Path::new(filename)
            .file_stem()
            .unwrap_or_default()
            .to_str()
            .unwrap_or("agent")
    } else {
        raw.trim()
    };
    let normalized = raw_name.nfkd().collect::<String>().to_lowercase();
    let name = re(r"[^a-z]+")
        .replace_all(&normalized, "-")
        .trim_matches('-')
        .to_string();
    let name = if name.is_empty() {
        "agent".to_string()
    } else {
        name
    };
    if raw != name {
        warnings.push("Claude 目标名称已从 TOML name 或文件名安全规范化".into());
    }
    let body = doc
        .get("developer_instructions")
        .and_then(Item::as_str)
        .unwrap_or("")
        .trim();
    let desc = doc
        .get("description")
        .and_then(Item::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| {
            warnings.push("Agent description 已从正文推断，请复核".into());
            body.lines()
                .map(|line| re(r"^#+\s*").replace(line, "").trim().to_string())
                .find(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Claude version of {name}"))
                .chars()
                .take(180)
                .collect()
        });
    let mut fields = json!({"name":name,"description":desc});
    let mut model_mapped = false;
    let source_model = doc.get("model").and_then(Item::as_str).unwrap_or("").trim();
    if !source_model.is_empty() {
        if let Some(mapped) = resolve_model_rules(claude_rules, &source_model.to_ascii_lowercase())
        {
            model_mapped = true;
            if !mapped.eq_ignore_ascii_case("inherit") {
                fields["model"] = json!(mapped);
            }
        }
    }
    let target_claude_model = fields
        .get("model")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let raw_effort = doc
        .get("model_reasoning_effort")
        .and_then(Item::as_str)
        .unwrap_or("");
    if let Some(effort) = resolve_model_effort(
        target_claude_model.as_deref(),
        raw_effort,
        None,
        catalog,
        "推理强度无法安全复用，未转换",
        &mut warnings,
    ) {
        fields["effort"] = json!(effort);
    }
    for (key, _) in doc.iter() {
        let handled = [
            "name",
            "description",
            "developer_instructions",
            "model_reasoning_effort",
        ]
        .contains(&key)
            || (key == "model" && model_mapped);
        if !handled {
            warnings.push(format!(
                "Codex {key} 无 Claude 安全等价字段，转换时不会执行"
            ));
        }
    }
    let yaml = serde_yaml_ng::to_string(&fields).map_err(err)?;
    let markdown = format!(
        "---\n{}---\n\n{}\n",
        yaml,
        if body.is_empty() { desc.as_str() } else { body }
    );
    Ok((
        Converted {
            name: if raw.trim().is_empty() {
                name.clone()
            } else {
                raw.trim().into()
            },
            content: bytes.to_vec(),
            warnings: warnings.clone(),
            disabled: false,
        },
        Converted {
            name,
            content: markdown.into_bytes(),
            warnings,
            disabled: false,
        },
    ))
}
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AntigravityAgentFrontmatter<'a> {
    name: &'a str,
    description: &'a str,
    subagent: bool,
    main_agent: bool,
    tools: &'a [String],
}
fn antigravity_tools_for(source: &str) -> Option<&'static [&'static str]> {
    match source {
        "Read" | "Glob" | "Grep" | "Skill" => Some(&["read_file"]),
        "Edit" | "MultiEdit" => Some(&["edit_file"]),
        "Write" => Some(&["write_file"]),
        "Bash" | "PowerShell" => Some(&["run_command", "manage_task"]),
        "WebSearch" | "WebFetch" => Some(&["search_web"]),
        "AskUserQuestion" => Some(&["ask_question"]),
        "Agent" | "Task" => Some(&["invoke_subagent", "send_message"]),
        "SendMessage" | "send_input" => Some(&["send_message"]),
        "Monitor" | "TaskStop" => Some(&["manage_subagents"]),
        _ => None,
    }
}
fn default_antigravity_tools(allow_delegation: bool) -> Vec<String> {
    let mut tools: Vec<String> = [
        "read_file",
        "edit_file",
        "write_file",
        "run_command",
        "manage_task",
        "search_web",
        "ask_question",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    if allow_delegation {
        tools.push("invoke_subagent".into());
        tools.push("send_message".into());
    }
    tools
}
fn render_antigravity_agent(
    name: &str,
    description: &str,
    tools: &[String],
    body: &str,
) -> Result<Vec<u8>> {
    let frontmatter = AntigravityAgentFrontmatter {
        name,
        description,
        subagent: true,
        main_agent: false,
        tools,
    };
    let yaml = serde_yaml_ng::to_string(&frontmatter).map_err(err)?;
    Ok(format!("---\n{yaml}---\n\n{}\n", body.trim()).into_bytes())
}
pub fn parse_antigravity_agent(bytes: &[u8], filename: &str) -> Result<Converted> {
    let (mut fields, body, mut warnings) = split(bytes, false)?;
    let mut original = std::str::from_utf8(bytes).map_err(err)?.to_string();
    let candidate = Path::new(filename)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .trim_end_matches(".agent.md")
        .trim_end_matches(".md")
        .to_string();
    let camel = re(r"([a-z0-9])([A-Z])")
        .replace_all(&candidate, "$1-$2")
        .to_string();
    let name = clean(&fields["name"]);
    let name = if !re(r"^[a-z0-9]+(-[a-z0-9]+)*$").is_match(&name) {
        let next = safe_name(&camel, true);
        original = frontmatter_field(&original, "name", &next)?;
        fields["name"] = json!(next);
        warnings.push("源文件保持不变；目标 Antigravity Agent 名称已根据文件名规范化".into());
        next
    } else {
        name
    };
    if clean(&fields["description"]).is_empty() {
        let next = infer_description(&body, &format!("{name} 代理"));
        original = frontmatter_field(&original, "description", &next)?;
        warnings.push("源文件保持不变；description 已从正文推断，请复核".into());
    }
    Ok(Converted {
        name,
        content: original.into_bytes(),
        warnings: unique(warnings),
        disabled: false,
    })
}

fn kiro_tool(source: &str) -> Option<&'static str> {
    match source {
        "Read" | "read_file" => Some("read_file"),
        "Glob" | "find_by_name" => Some("file_search"),
        "Grep" | "grep_search" => Some("grep_search"),
        "Edit" | "MultiEdit" | "edit_file" => Some("str_replace"),
        "Write" | "write_file" => Some("fs_write"),
        "Bash" => Some("execute_bash"),
        "PowerShell" => Some("execute_pwsh"),
        "WebSearch" | "search_web" => Some("web_search"),
        "WebFetch" | "read_url_content" => Some("web_fetch"),
        "Agent" | "Task" | "invoke_subagent" => Some("subagent"),
        _ => None,
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct KiroAgentFrontmatter<'a> {
    name: String,
    description: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    excluded_tools: Vec<String>,
    include_mcp_json: bool,
    include_powers: bool,
}

fn kiro_agent_config<'a>(
    name: &str,
    description: &'a str,
    model: &str,
    rules: &'a [ModelRule],
) -> KiroAgentFrontmatter<'a> {
    KiroAgentFrontmatter {
        name: safe_name(name, true),
        description,
        model: kiro_model(model, rules),
        tools: None,
        excluded_tools: Vec::new(),
        include_mcp_json: false,
        include_powers: false,
    }
}

fn render_kiro_agent(
    config: KiroAgentFrontmatter<'_>,
    body: &str,
    warnings: Vec<String>,
) -> Result<Converted> {
    let yaml = serde_yaml_ng::to_string(&config).map_err(err)?;
    Ok(Converted {
        name: config.name,
        content: format!("---\n{yaml}---\n\n{body}\n").into_bytes(),
        warnings: unique(warnings),
        disabled: false,
    })
}

fn markdown_agent_to_kiro(
    name: &str,
    description: &str,
    body: &str,
    fields: &Value,
    mut warnings: Vec<String>,
    rules: &[ModelRule],
) -> Result<Converted> {
    let mut config = kiro_agent_config(name, description, &clean(&fields["model"]), rules);
    let mut excluded = Vec::new();
    for item in tool_list(&fields["disallowedTools"]) {
        let base = item.split('(').next().unwrap_or_default().trim();
        if let Some(tool) = kiro_tool(base) {
            excluded.push(tool.to_owned());
        }
        if base != item || kiro_tool(base).is_none() {
            warnings.push(format!("工具限制 `{item}` 无法完整转换为 Kiro 工具规则"));
        }
    }
    if let Some(tools) = fields.get("tools") {
        let allowed = unique(
            tool_list(tools)
                .iter()
                .filter_map(|item| match kiro_tool(item) {
                    Some(tool) if !excluded.iter().any(|denied| denied == tool) => {
                        Some(tool.to_owned())
                    }
                    Some(_) => None,
                    None => {
                        warnings.push(format!("工具限制 `{item}` 无法转换为 Kiro 工具规则"));
                        None
                    }
                })
                .collect(),
        );
        config.tools = Some(allowed);
    }
    config.excluded_tools = unique(excluded);
    for key in ["permissionMode", "hooks", "mcpServers", "skills", "effort"] {
        if fields.get(key).is_some() {
            warnings.push(format!("Kiro 未迁移 Agent 的 `{key}` 设置"));
        }
    }
    render_kiro_agent(config, body, warnings)
}

pub fn claude_agent_to_kiro_with_rules(agent: &Agent, rules: &[ModelRule]) -> Result<Converted> {
    markdown_agent_to_kiro(
        &agent.name,
        &agent.description,
        &agent.body,
        &agent.fields,
        agent.warnings.clone(),
        rules,
    )
}

pub fn codex_agent_to_kiro_with_rules(agent: &Converted, rules: &[ModelRule]) -> Result<Converted> {
    let doc = parse_codex_agent_document(&agent.content)?;
    let field = |key: &str| doc.get(key).and_then(Item::as_str).unwrap_or("").trim();
    let name = &agent.name;
    let prompt = field("developer_instructions");
    let description = field("description");
    let description = if description.is_empty() {
        infer_description(prompt, &format!("{name} 代理"))
    } else {
        description.to_string()
    };
    let warnings = doc
        .iter()
        .filter(|(key, _)| {
            !["name", "description", "developer_instructions", "model"].contains(key)
        })
        .map(|(key, _)| format!("Kiro 未迁移 Codex Agent 的 `{key}` 设置"))
        .collect();
    let mut config = kiro_agent_config(name, &description, field("model"), rules);
    if field("sandbox_mode") == "read-only" {
        config.tools = Some(
            ["read_file", "list_directory", "file_search", "grep_search"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        );
    }
    render_kiro_agent(config, prompt, warnings)
}

pub fn antigravity_agent_to_kiro_with_rules(
    agent: &Converted,
    rules: &[ModelRule],
) -> Result<Converted> {
    let (fields, body, _) = split(&agent.content, false)?;
    markdown_agent_to_kiro(
        &agent.name,
        &clean(&fields["description"]),
        body.trim(),
        &fields,
        agent.warnings.clone(),
        rules,
    )
}
fn mcp_server_names(fields: &Value) -> Vec<String> {
    fn names(value: &Value, output: &mut Vec<String>) {
        match value {
            Value::String(s) => output.extend(split_list(s)),
            Value::Array(values) => {
                for v in values {
                    names(v, output);
                }
            }
            Value::Object(fields) => {
                if let Some(name) = fields.get("name").and_then(Value::as_str) {
                    output.push(name.to_owned());
                } else if !fields.keys().any(|k| {
                    ["type", "command", "args", "env", "url", "headers"].contains(&k.as_str())
                }) {
                    output.extend(fields.keys().cloned());
                }
            }
            _ => {}
        }
    }
    let mut servers = vec![];
    names(&fields["mcpServers"], &mut servers);
    for tool in tool_list(&fields["tools"]) {
        if let Some(server) = tool
            .strip_prefix("mcp__")
            .and_then(|s| s.split("__").next())
            .filter(|s| !s.is_empty() && *s != "*")
        {
            servers.push(server.into());
        }
    }
    unique(servers)
}
pub fn claude_agent_to_antigravity(
    agent: &Agent,
    known: &HashSet<String>,
    renamed: &HashMap<String, String>,
) -> Result<Converted> {
    let mut warnings = agent.warnings.clone();
    let mut notes = vec![];
    let fields = &agent.fields;
    let (default_name, builtin_clash) = antigravity_agent_name(&agent.name);
    let target_name = renamed.get(&agent.name).cloned().unwrap_or(default_name);
    if target_name != agent.name || builtin_clash {
        warnings.push(format!(
            "Agent 名称 {} 与 Antigravity 内置子代理重名，目标已调整为 {}",
            agent.name, target_name
        ));
    }
    let mut active_tools = if let Some(value) = fields.get("tools") {
        let items = tool_list(value);
        let mut mapped = vec![];
        if items.is_empty() {
            notes.push("- 不要调用任何工具。".into());
        }
        for item in items {
            let (source, scope) = item.split_once('(').unwrap_or((&item, ""));
            let source = source.trim();
            if let Some(targets) = antigravity_tools_for(source) {
                for tool in targets {
                    mapped.push((*tool).to_owned());
                }
                if !scope.is_empty() && !matches!(source, "Agent" | "Task") {
                    notes.push(format!("- 工具使用范围约束：`{item}`。"));
                    warnings.push(format!(
                        "工具权限未等价迁移：`{item}` 的范围限制已转为行为约束，Antigravity 不会按参数粒度强制拦截。"
                    ));
                }
            } else if !source.starts_with("mcp__") {
                warnings.push(format!(
                    "工具 `{item}` 没有已核实的 Antigravity 对应工具，未加入 tools"
                ));
                notes.push(format!("- 未映射的源工具能力：`{item}`。"));
            }
        }
        unique(mapped)
    } else {
        default_antigravity_tools(!agent.forbids)
    };
    if let Some(value) = fields.get("disallowedTools") {
        let items = tool_list(value);
        let denies_read = items
            .iter()
            .any(|item| item.split_once('(').map(|(s, _)| s).unwrap_or(item).trim() == "Read");
        for item in items {
            let (source, scope) = item.split_once('(').unwrap_or((&item, ""));
            let source = source.trim();
            if !scope.is_empty() && matches!(source, "Agent" | "Task") {
                continue;
            }
            if !scope.is_empty() {
                notes.push(format!("- 不要使用受限能力：`{item}`。"));
                warnings.push(format!(
                    "工具权限未等价迁移：`disallowedTools` 中的 `{item}` 只生成行为约束，Antigravity 不会按参数粒度强制禁止。"
                ));
                continue;
            }
            if matches!(source, "Glob" | "Grep" | "Skill") && !denies_read {
                notes.push(format!("- 不要使用源能力 `{source}`。"));
                warnings.push(format!(
                    "工具权限未等价迁移：`disallowedTools` 中的 `{source}` 与文件读取共用 `read_file`，已保留行为约束。"
                ));
                continue;
            }
            if let Some(targets) = antigravity_tools_for(source) {
                active_tools.retain(|tool| !targets.contains(&tool.as_str()));
            } else if !source.starts_with("mcp__") {
                warnings.push(format!(
                    "工具 `{item}` 没有已核实的 Antigravity 对应工具，已保留禁用说明"
                ));
                notes.push(format!("- 不要使用源能力 `{item}`。"));
            } else {
                notes.push(format!("- 不要调用 MCP 工具 `{item}`。"));
            }
        }
    }
    if agent.forbids {
        active_tools.retain(|tool| {
            !matches!(
                tool.as_str(),
                "invoke_subagent" | "send_message" | "manage_subagents"
            )
        });
        notes.push("- 不要启动子 Agent。".into());
    } else if !agent.children.is_empty() {
        let mut exact = vec![];
        let mut external = vec![];
        for name in &agent.children {
            if let Some(mapped) = renamed.get(name) {
                exact.push(format!("{name} → {mapped}"));
            } else if known.contains(name) {
                exact.push(name.clone());
            } else {
                match name.to_lowercase().as_str() {
                    "explore" => exact.push("Explore → research".into()),
                    "general-purpose" => exact.push("general-purpose → self".into()),
                    "plan" => warnings
                        .push("Claude Plan 没有可靠的 Antigravity 等价 Agent，未按名称调用".into()),
                    _ => {
                        external.push(name.clone());
                        warnings.push(format!(
                            "子 Agent {name} 不在同步集合中，只保留为可用时的提示"
                        ));
                    }
                }
            }
        }
        if !exact.is_empty() {
            notes.push(format!("- 可委派给：{}。", exact.join("、")));
        }
        if !external.is_empty() {
            notes.push(format!(
                "- 仅在确实存在时委派给这些外部 Agent：{}。",
                external.join("、")
            ));
        }
    }
    if !agent.denied_children.is_empty() {
        notes.push(format!(
            "- 不要委派给：{}。",
            agent
                .denied_children
                .iter()
                .map(|name| {
                    if let Some(mapped) = renamed.get(name) {
                        mapped.as_str()
                    } else {
                        match name.to_lowercase().as_str() {
                            "explore" => "research",
                            "general-purpose" => "self",
                            _ => name.as_str(),
                        }
                    }
                })
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    let skills = list(&fields["skills"]);
    if !skills.is_empty() {
        notes.push(format!(
            "- 相关任务按需加载 Skills：{}。",
            skills
                .iter()
                .map(|s| format!("`{}`", s.trim_start_matches(['$', '/'])))
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if fields.get("mcpServers").is_some()
        || tool_list(&fields["tools"])
            .iter()
            .any(|s| s.starts_with("mcp__"))
    {
        let servers = mcp_server_names(fields);
        if !servers.is_empty() {
            notes.push(format!(
                "- 需要 MCP 服务：{}；不可用时报告缺失，勿猜测工具权限。",
                servers.join("、")
            ));
        }
        warnings.push("MCP 依赖仅保留说明；内联配置、环境变量和凭据不会复制或执行".into());
    }
    if let Some(turns) = fields["maxTurns"].as_u64().filter(|n| *n > 0) {
        notes.push(format!("- 尽量在 {turns} 个 Agent 回合内完成并返回结果。"));
    }
    for key in [
        "model",
        "effort",
        "permissionMode",
        "hooks",
        "memory",
        "background",
        "isolation",
        "initialPrompt",
        "color",
    ] {
        if fields.get(key).is_some() {
            warnings.push(format!(
                "Claude {key} 没有安全的一一映射，未转换为 Antigravity 可执行配置"
            ));
        }
    }
    for key in fields.as_object().unwrap().keys().filter(|key| {
        ![
            "name",
            "description",
            "tools",
            "disallowedTools",
            "skills",
            "mcpServers",
            "maxTurns",
            "effort",
            "model",
            "permissionMode",
            "hooks",
            "memory",
            "background",
            "isolation",
            "initialPrompt",
            "color",
        ]
        .contains(&key.as_str())
    }) {
        warnings.push(format!(
            "Claude Agent 扩展字段 {key} 未复制为 Antigravity 可执行字段"
        ));
    }
    let body = runtime_with_markers(&agent.body, false, true, &mut warnings);
    let body = if body.is_empty() {
        format!("完成 {target_name} 职责范围内的任务。")
    } else {
        body
    };
    let body = if notes.is_empty() {
        body
    } else {
        format!("## 补充约束\n\n{}\n\n{body}", notes.join("\n"))
    };
    let content = render_antigravity_agent(&target_name, &agent.description, &active_tools, &body)?;
    Ok(Converted {
        name: target_name,
        content,
        warnings: unique(warnings),
        disabled: false,
    })
}
pub fn codex_agent_to_antigravity(bytes: &[u8], filename: &str) -> Result<Converted> {
    let source = std::str::from_utf8(bytes)
        .map_err(|_| "Agent TOML 不是 UTF-8")?
        .trim_start_matches('\u{feff}');
    let doc = source
        .parse::<DocumentMut>()
        .map_err(|_| "Agent TOML 无效，源文件已保留")?;
    let mut warnings = vec![];
    let raw = doc.get("name").and_then(Item::as_str).unwrap_or("");
    let raw_name = if raw.trim().is_empty() {
        Path::new(filename)
            .file_stem()
            .unwrap_or_default()
            .to_str()
            .unwrap_or("agent")
    } else {
        raw.trim()
    };
    let base_name = safe_name(raw_name, true);
    if raw.trim() != base_name {
        warnings.push("Antigravity 目标名称已从 TOML name 或文件名安全规范化".into());
    }
    let (name, builtin_clash) = antigravity_agent_name(&base_name);
    if builtin_clash {
        warnings.push(format!(
            "Agent 名称 {base_name} 与 Antigravity 内置子代理重名，目标已调整为 {name}"
        ));
    }
    let body = doc
        .get("developer_instructions")
        .and_then(Item::as_str)
        .unwrap_or("")
        .trim();
    let desc = doc
        .get("description")
        .and_then(Item::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| {
            warnings.push("Agent description 已从正文推断，请复核".into());
            body.lines()
                .map(|line| re(r"^#+\s*").replace(line, "").trim().to_string())
                .find(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Antigravity version of {name}"))
                .chars()
                .take(180)
                .collect()
        });
    for (key, _) in doc.iter() {
        if !["name", "description", "developer_instructions"].contains(&key) {
            warnings.push(format!(
                "Codex {key} 无 Antigravity 安全等价字段，转换时不会执行"
            ));
        }
    }
    let tools = default_antigravity_tools(true);
    let content = render_antigravity_agent(
        &name,
        &desc,
        &tools,
        if body.is_empty() { desc.as_str() } else { body },
    )?;
    Ok(Converted {
        name,
        content,
        warnings: unique(warnings),
        disabled: false,
    })
}
fn delimited(s: &str, start: usize, open: u8, close: u8) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in s.as_bytes().iter().enumerate().skip(start) {
        if escaped(s, i) {
            continue;
        }
        if *c == open {
            depth += 1;
        } else if *c == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}
fn protect(line: &str, expose_dynamic: bool) -> (String, Vec<(String, String)>) {
    let mut out = String::new();
    let mut saved = vec![];
    let (mut cursor, mut i) = (0, 0);
    let bytes = line.as_bytes();
    let mut prefix = "\0X3MARKDOWN".to_string();
    while line.contains(&prefix) {
        prefix.push('_');
    }
    while i < bytes.len() {
        let mut end = None;
        if bytes[i] == b'`' && !escaped(line, i) {
            let length = bytes[i..].iter().take_while(|c| **c == b'`').count();
            let mut j = i + length;
            while j < bytes.len() {
                if bytes[j] == b'`' && !escaped(line, j) {
                    let run = bytes[j..].iter().take_while(|c| **c == b'`').count();
                    if run == length {
                        end = Some(j + run);
                        break;
                    }
                    j += run;
                } else {
                    j += 1;
                }
            }
            if let Some(end) = end.filter(|_| {
                expose_dynamic
                    && i > 0
                    && bytes[i - 1] == b'!'
                    && (i == 1 || bytes[i - 2].is_ascii_whitespace())
                    && !escaped(line, i - 1)
            }) {
                i = end;
                continue;
            }
        }
        let label = if bytes[i] == b'[' {
            Some(i)
        } else if bytes[i] == b'!' && bytes.get(i + 1) == Some(&b'[') {
            Some(i + 1)
        } else {
            None
        };
        if let Some(label) = label {
            if !escaped(line, label) {
                if let Some(close) = delimited(line, label, b'[', b']') {
                    let mut after = close + 1;
                    while bytes.get(after).is_some_and(u8::is_ascii_whitespace) {
                        after += 1;
                    }
                    end = Some(if bytes.get(after) == Some(&b'(') {
                        delimited(line, after, b'(', b')')
                            .map(|v| v + 1)
                            .unwrap_or(close + 1)
                    } else if bytes.get(after) == Some(&b'[') {
                        delimited(line, after, b'[', b']')
                            .map(|v| v + 1)
                            .unwrap_or(close + 1)
                    } else {
                        close + 1
                    });
                }
            }
        }
        if let Some(end) = end {
            out.push_str(&line[cursor..i]);
            let token = format!("{prefix}{}\0", saved.len());
            out.push_str(&token);
            saved.push((token, line[i..end].into()));
            cursor = end;
            i = end;
        } else {
            i += 1;
        }
    }
    out.push_str(&line[cursor..]);
    (out, saved)
}
fn restore(mut line: String, saved: Vec<(String, String)>) -> String {
    for (token, value) in saved {
        line = line.replace(&token, &value);
    }
    line
}
fn fence(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let c = trimmed.chars().next()?;
    if c != '`' && c != '~' {
        return None;
    }
    let n = trimmed.chars().take_while(|v| *v == c).count();
    if n < 3 || (c == '`' && trimmed[n..].contains('`')) {
        None
    } else {
        Some((c, n))
    }
}
fn closes(line: &str, current: (char, usize)) -> bool {
    let trimmed = line.trim();
    trimmed.chars().count() >= current.1 && trimmed.chars().all(|c| c == current.0)
}
fn rewrite_tool_calls(body: &str) -> String {
    let calls = re(concat!(
        r"((?i:\b(?:use|call|invoke|using)\s+)|(?:使用|调用)\s*|\band\s+|^|[.!?]\s+)",
        r"([A-Za-z][A-Za-z0-9_]*|\x00X3MARKDOWN_*\d+\x00)"
    ));
    let mut current = None;
    let mut lines = Vec::new();
    for line in body.split('\n') {
        if let Some(f) = current {
            if closes(line, f) {
                current = None;
            }
        } else if let Some(f) = fence(line) {
            current = Some(f);
        } else if !line.starts_with('\t')
            && !line.starts_with("    ")
            && !line.trim_start().starts_with('>')
        {
            let (protected, saved) = protect(line, false);
            let mut in_call = false;
            let rewritten = calls.replace_all(&protected, |c: &Captures| {
                let prefix = &c[1];
                let raw = &c[2];
                let before = protected[..c.get(1).unwrap().start()].trim_end();
                // A positive binding can contain fallback commands. Leave prohibitions intact.
                if [
                    " not", "never", "avoid", "不要", "禁止", "不得", "避免", "别", "勿",
                ]
                .iter()
                .any(|word| before.to_ascii_lowercase().ends_with(word))
                {
                    in_call = false;
                    return c[0].to_owned();
                }
                if protected[c.get(2).unwrap().end()..]
                    .chars()
                    .next()
                    .is_some_and(|ch| !ch.is_whitespace() && !".,;!?，。；！？".contains(ch))
                {
                    return c[0].to_owned();
                }
                let source = saved
                    .iter()
                    .find(|(key, _)| key == raw)
                    .and_then(|(_, value)| value.strip_prefix('`')?.strip_suffix('`'))
                    .unwrap_or(raw);
                let at_sentence_start = prefix.is_empty() || prefix.starts_with(['.', '!', '?']);
                if (at_sentence_start && source != "AskUserQuestion")
                    || (prefix == "and " && !in_call)
                {
                    return c[0].to_owned();
                }
                let Some(binding) = tool_binding(source) else {
                    return c[0].to_owned();
                };
                in_call = true;
                let verb = if at_sentence_start { "Use " } else { "" };
                format!("{prefix}{verb}{}", binding.call)
            });
            lines.push(restore(rewritten.into_owned(), saved));
            continue;
        }
        lines.push(line.to_owned());
    }
    lines.join("\n")
}
fn rewrite_invocations(body: &str, names: &[String], warnings: &mut Vec<String>) -> String {
    let mut current = None;
    let mut count = 0usize;
    let mut names = names.to_vec();
    names.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let mut out = vec![];
    for line in body.lines() {
        if let Some(f) = current {
            if closes(line, f) {
                current = None;
            }
            out.push(line.into());
            continue;
        }
        if let Some(f) = fence(line) {
            current = Some(f);
            out.push(line.into());
            continue;
        }
        if !line.contains('/') {
            out.push(line.into());
            continue;
        }
        let (mut converted, saved) = protect(line, false);
        for name in &names {
            if !converted.contains(&format!("/{name}")) {
                continue;
            }
            let quoted = regex::escape(name);
            for pattern in [
                format!(r"^(\s*(?:(?:[-*+]|\d+[.)]|>)\s+)?)/{quoted}($|[\s.,;!?)\]}}])"),
                format!(
                    r"(?i)(\b(?:use|invoke|apply|load|call|using)\s+)/{quoted}($|[\s.,;!?)\]}}])"
                ),
                format!(r"((?:使用|调用|加载|采用)\s*)/{quoted}($|[\s.,;!?)\]}}])"),
            ] {
                converted = dynamic_re(&pattern)
                    .replace_all(&converted, |c: &Captures| {
                        count += 1;
                        format!("{}${}{}", &c[1], safe_name(name, true), &c[2])
                    })
                    .into();
            }
        }
        let alternation = if converted.contains('$') && converted.contains('/') {
            names
                .iter()
                .map(|n| regex::escape(&safe_name(n, true)))
                .collect::<Vec<_>>()
                .join("|")
        } else {
            String::new()
        };
        if !alternation.is_empty() {
            loop {
                let before = converted.clone();
                for name in &names {
                    if !converted.contains(&format!("/{name}")) {
                        continue;
                    }
                    let pattern = format!(
                        r"(\$(?:{alternation})\s+)/{}($|[\s.,;!?)\]}}])",
                        regex::escape(name)
                    );
                    converted = dynamic_re(&pattern)
                        .replace_all(&converted, |c: &Captures| {
                            count += 1;
                            format!("{}${}{}", &c[1], safe_name(name, true), &c[2])
                        })
                        .into();
                }
                if converted == before {
                    break;
                }
            }
        }
        out.push(restore(converted, saved));
    }
    if count > 0 {
        warnings.push(format!(
            "已将 {count} 处明确的 /skill 调用改写为 $skill 调用"
        ));
    }
    out.join("\n")
}
fn argument_names(v: &Value) -> Vec<String> {
    let candidates = match v {
        Value::String(s) => s.split([' ', ',', '\n', '\t']).map(str::to_owned).collect(),
        Value::Array(items) => items
            .iter()
            .filter_map(|v| v.as_str().or_else(|| v["name"].as_str()))
            .map(str::to_owned)
            .collect(),
        Value::Object(m) => {
            if m.get("name").is_some()
                && m.keys().any(|s| {
                    ["description", "required", "default", "type", "hint"].contains(&s.as_str())
                })
            {
                vec![clean(&v["name"])]
            } else {
                m.keys().cloned().collect()
            }
        }
        _ => vec![],
    };
    unique(candidates)
        .into_iter()
        .filter(|s| {
            re(r"^[A-Za-z_][A-Za-z0-9_-]*$").is_match(s)
                && !s.starts_with("CLAUDE_")
                && s != "ARGUMENTS"
        })
        .collect()
}
fn arguments_with_mode(
    body: &str,
    fields: &Value,
    portable: bool,
    warnings: &mut Vec<String>,
) -> String {
    if !body.contains('$') {
        return body.to_owned();
    }
    let mut count = 0;
    let mut out = replace_unescaped(body, &re(r"\$ARGUMENTS\[(\d+)\]"), |c| {
        if portable {
            format!("<skill-argument-{}>", &c[1])
        } else {
            format!("__CODEX_SKILL_ARGUMENT_{}__", &c[1])
        }
    });
    for (pattern, prefix) in [
        (
            r"\$(?:\{ARGUMENTS\}|ARGUMENTS)($|[^A-Za-z0-9_])",
            if portable {
                "<skill-arguments>"
            } else {
                "__CODEX_SKILL_ARGUMENTS__"
            },
        ),
        (r"\$(\d+)($|[^A-Za-z0-9_])", ""),
    ] {
        out = replace_unescaped(&out, &re(pattern), |c| {
            if prefix.is_empty() {
                if portable {
                    format!("<skill-argument-{}>{}", &c[1], &c[2])
                } else {
                    format!("__CODEX_SKILL_ARGUMENT_{}__{}", &c[1], &c[2])
                }
            } else {
                format!("{prefix}{}", &c[1])
            }
        });
    }
    let mut names = argument_names(&fields["arguments"]);
    names.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for name in names {
        let pattern = format!(
            r"\$(?:\{{{}\}}|{})($|[^A-Za-z0-9_-])",
            regex::escape(&name),
            regex::escape(&name)
        );
        out = replace_unescaped(&out, &dynamic_re(&pattern), |c| {
            if portable {
                format!("<skill-argument-{name}>{}", &c[1])
            } else {
                format!("__CODEX_SKILL_ARGUMENT_{name}__{}", &c[1])
            }
        });
    }
    if out != body {
        count += 1;
        warnings.push(if portable {
            format!("源参数占位符已改为通用参数标记（{count} 类转换），运行前需从当前请求中替换，绝不要把标记传入 shell")
        } else {
            format!("Claude 参数占位符已改为显式 Codex 参数标记（{count} 类转换），运行前需从当前请求中替换，绝不要把标记传入 shell")
        });
    }
    out
}
fn portable_tool_rules(
    fields: &Value,
    key: &str,
    guidance: &mut Vec<String>,
    warnings: &mut Vec<String>,
) {
    let Some(value) = fields.get(key) else { return };
    let denied = matches!(key, "disallowedTools" | "disallowed-tools");
    let tools = tool_list(value);
    if tools.is_empty() && (value.is_null() || denied || key == "allowed-tools") {
        return;
    }
    if key == "permissions" {
        warnings.push(
            "工具权限未迁移：目标 Skill 继续使用当前会话的权限，源 `permissions` 未应用。".into(),
        );
        return;
    }
    warnings.push(format!(
        "工具权限未等价迁移：`{key}` 仅作为通用行为提示保留，目标客户端不会据此强制允许或禁止工具。"
    ));
    if tools.is_empty() && key == "tools" {
        guidance.push("不要调用任何工具。".into());
    } else if denied {
        guidance.push(format!("避免使用以下源能力：{}。", tools.join("、")));
    } else {
        guidance.push(format!(
            "优先在以下工具范围内完成任务：{}。",
            tools.join("、")
        ));
    }
}
fn dynamic(body: &str, powershell: bool, warnings: &mut Vec<String>) -> String {
    let mut current = None;
    let mut count = 0;
    let mut out = vec![];
    for line in body.lines() {
        if let Some(f) = current {
            if closes(line, f) {
                current = None;
            }
            out.push(line.into());
            continue;
        }
        if line.trim() == "```!" {
            current = Some(('`', 3));
            out.push(format!(
                "先审查并按普通步骤运行以下命令，再使用其输出：\n```{}",
                if powershell { "powershell" } else { "bash" }
            ));
            count += 1;
            continue;
        }
        if let Some(f) = fence(line) {
            current = Some(f);
            out.push(line.into());
            continue;
        }
        let (protected, saved) = protect(line, true);
        let converted = replace_unescaped(&protected, &re(r"(^|\s)!`([^`\n]+)`"), |c| {
            count += 1;
            format!("{}运行命令 `{}`，审查后使用其输出", &c[1], &c[2])
        });
        out.push(restore(converted, saved));
    }
    if count > 0 {
        warnings.push(format!(
            "{count} 处 Claude 动态命令注入已转成需审查的普通步骤，不会预执行"
        ));
    }
    out.join("\n")
}
fn first_skill_paragraph(body: &str) -> String {
    for paragraph in re(r"\n\s*\n").split(body) {
        let raw = paragraph.trim();
        if raw.is_empty()
            || re(r"^(?:#{1,6}\s+[^\n]+\n?)+$").is_match(raw)
            || (raw.starts_with("```") && raw.ends_with("```"))
        {
            continue;
        }
        let cleaned = re(r"(?s)<!--[\s\S]*?-->").replace_all(paragraph, "");
        let cleaned = re(r"(?m)^\s*#{1,6}\s+").replace_all(&cleaned, "");
        let cleaned = re(r"(?m)^\s*(?:[-*+] |\d+[.)] |>\s*)").replace_all(&cleaned, "");
        let cleaned = re(r"!?\[([^\]]*)\]\([^)]*\)").replace_all(&cleaned, "$1");
        let cleaned = re(r"[*_~`]+").replace_all(&cleaned, "");
        let cleaned = re(r"\s+").replace_all(&cleaned, " ").trim().to_string();
        if !cleaned.is_empty() {
            return cleaned;
        }
    }
    String::new()
}
fn boolean_value(value: &Value) -> Option<bool> {
    value
        .as_bool()
        .or_else(|| match value.as_str()?.trim().to_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        })
}
#[cfg(test)]
pub fn skill(bytes: &[u8], directory: &str, known: &[String]) -> Result<Converted> {
    skill_with_mode(bytes, directory, known, SkillMode::Codex)
}

/// Returns `Ok(false)` when a Skill package is already portable across clients and can be
/// synced verbatim (or directory-linked) without rewriting `SKILL.md`.
/// Returns `Ok(true)` when Claude-specific fields, runtime syntax, or directory normalization
/// require per-client conversion. Returns `Err(...)` for invalid UTF-8 or invalid YAML frontmatter.
pub fn skill_needs_conversion(bytes: &[u8], directory: &str, known: &[String]) -> Result<bool> {
    let (fields, body, split_warnings) = split(bytes, true)?;
    if !split_warnings.is_empty() {
        return Ok(true);
    }
    let canonical = safe_name(directory, true);
    if canonical != directory {
        return Ok(true);
    }
    if clean(&fields["description"]).is_empty() {
        return Ok(true);
    }
    for key in ["license", "compatibility"] {
        if fields.get(key).is_some() {
            let value = clean(&fields[key]);
            if value.is_empty() || (key == "compatibility" && value.chars().count() > 500) {
                return Ok(true);
            }
        }
    }
    if boolean_value(&fields["disable-model-invocation"]) == Some(true)
        || boolean_value(&fields["user-invocable"]) == Some(false)
    {
        return Ok(true);
    }
    let readable = readable_fields(bytes);
    if !readable
        .get("when_to_use")
        .or_else(|| readable.get("when-to-use"))
        .map(String::as_str)
        .unwrap_or("")
        .is_empty()
    {
        return Ok(true);
    }
    if !list(&fields["paths"]).is_empty() {
        return Ok(true);
    }
    if [
        "disallowed-tools",
        "tools",
        "permissions",
        "hooks",
        "context",
        "agent",
        "model",
        "effort",
        "shell",
        "skills",
        "mcpServers",
        "mcp-servers",
        "arguments",
    ]
    .iter()
    .any(|key| fields.get(*key).is_some())
    {
        return Ok(true);
    }
    let mut dummy = vec![];
    if body.contains('$') {
        if arguments_with_mode(&body, &fields, true, &mut dummy) != body {
            return Ok(true);
        }
        if runtime_with_markers(&body, true, true, &mut dummy) != body {
            return Ok(true);
        }
        if body.contains("CLAUDE_SKILL_DIR")
            && re(r"\$\{CLAUDE_SKILL_DIR\}|\$CLAUDE_SKILL_DIR\b")
                .find_iter(&body)
                .any(|m| !escaped(&body, m.start()))
        {
            return Ok(true);
        }
    }
    if body.contains("```!") || body.contains("!`") {
        let before_warnings = dummy.len();
        let _ = dynamic(&body, false, &mut dummy);
        if dummy.len() > before_warnings {
            return Ok(true);
        }
    }
    if body.contains('/') {
        let mut names = known.to_vec();
        let source_name = clean(&fields["name"]);
        names.extend([directory.to_owned(), source_name, canonical]);
        let before_warnings = dummy.len();
        let _ = rewrite_invocations(&body, &unique(names), &mut dummy);
        if dummy.len() > before_warnings {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn skill_with_mode(
    bytes: &[u8],
    directory: &str,
    known: &[String],
    mode: SkillMode,
) -> Result<Converted> {
    let portable = mode == SkillMode::Portable;
    let (fields, body, mut warnings) = split(bytes, true)?;
    let source_body = body.clone();
    // JSON maps are sorted; argument descriptors and routing prose retain the
    // original YAML order so names stay adjacent to their defaults and hints.
    let readable = readable_fields(bytes);
    let name = safe_name(directory, true);
    let source_name = clean(&fields["name"]);
    if name != directory || name != source_name {
        warnings.push(if portable {
            "Skill name 已与跨平台安全目录名一致，源目录保持不变".into()
        } else {
            "Codex Skill name 已与跨平台安全目录名一致，源目录保持不变".into()
        });
    }
    let mut description = clean(&fields["description"]);
    if description.is_empty() {
        description = first_skill_paragraph(&body);
        if description.is_empty() {
            return Err("Skill 缺少 description 且正文没有可用首段".into());
        }
        warnings.push("Skill description 已从正文推断，请复核".into());
    }
    let when = readable
        .get("when_to_use")
        .or_else(|| readable.get("when-to-use"))
        .cloned()
        .unwrap_or_default();
    if !when.is_empty() {
        description.push_str(&format!("\n\nUse when: {when}"));
        warnings.push("when_to_use 已作为软触发说明合并到 description".into());
    }
    let paths = list(&fields["paths"]);
    if !paths.is_empty() {
        description.push_str(&format!(
            "\n\nUse only for files matching: {}",
            paths.join(", ")
        ));
    }
    let mut output = json!({"name":name,"description":description});
    for key in ["license", "compatibility"] {
        if fields.get(key).is_some() {
            let value = clean(&fields[key]);
            if !value.is_empty() {
                output[key] = json!(if key == "compatibility" {
                    if value.chars().count() > 500 {
                        format!(
                            "{}…",
                            value.chars().take(499).collect::<String>().trim_end()
                        )
                    } else {
                        value
                    }
                } else {
                    value
                });
            } else {
                warnings.push(format!("{key} 不是非空字符串，未复制"));
            }
        }
    }
    if let Some(metadata) = fields["metadata"].as_object() {
        let strings: serde_json::Map<String, Value> = metadata
            .iter()
            .filter(|(_, v)| v.is_string())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if strings.len() != metadata.len() {
            warnings.push("metadata 非字符串字段未复制".into());
        }
        if !strings.is_empty() {
            output["metadata"] = Value::Object(strings);
        }
    }
    let mut guidance = vec![];
    let mut bindings = vec![];
    for key in ["allowed-tools", "disallowed-tools", "tools", "permissions"] {
        if portable {
            portable_tool_rules(&fields, key, &mut guidance, &mut warnings);
        } else {
            tool_rules(&fields, key, &mut bindings, &mut warnings);
        }
    }
    for key in fields.as_object().unwrap().keys() {
        if [
            "name",
            "description",
            "license",
            "compatibility",
            "metadata",
            "when_to_use",
            "when-to-use",
            "paths",
            "allowed-tools",
            "disallowed-tools",
            "tools",
            "permissions",
        ]
        .contains(&key.as_str())
        {
            continue;
        }
        let target_label = if portable { "目标客户端" } else { "Codex" };
        warnings.push(format!(
            "Claude Skill {key} 未作为 {target_label} 可执行字段复制"
        ));
        let note=match key.as_str(){
            "hooks"=>Some(format!("源 hooks 未迁移或执行；如确需 Hook，请按 {target_label} 事件和输入格式单独审计。")),
            "context"=>Some(format!("源 context 隔离模式未自动迁移；本 Skill 在 {target_label} 当前上下文中运行。")),
            "agent"=>Some("源 agent 委派未自动创建 Custom Agent；需要时应单独配置并显式委派。".into()),
            "disable-model-invocation" if boolean_value(&fields[key])==Some(true)=>Some(if portable {
                "源 Skill 禁止模型主动调用。目标客户端若不支持此设置，请通过说明控制触发。".into()
            } else {
                "源 Skill 禁止模型主动调用；agents/openai.yaml 仅禁止 Codex 基于用户提示的隐式匹配，不能保证等价覆盖 Claude 的子 Agent 预加载或自动化触发。".into()
            }),
            "user-invocable"=>Some(format!("源 user-invocable 只控制 Claude 的用户菜单可见性；未改变 {target_label} 的模型隐式调用策略。")),
            "model"|"effort"=>Some(format!("源 {key} 是 Claude 的 Skill 级偏好，{target_label} 不会在本 Skill 中强制应用。")),
            "shell"=>Some("源 shell 选择未迁移；运行命令前应确认当前环境使用的 shell 和语法。".into()),
            "skills"|"mcpServers"|"mcp-servers"=>Some(format!("源 {key} 依赖未预加载；运行时应显式使用已经安装且可用的对应能力。")),
            _=>None,
        };
        if let Some(note) = note {
            guidance.push(note);
        }
    }
    if fields.get("paths").is_some() {
        let target_label = if portable { "目标客户端" } else { "Codex" };
        guidance.push(format!(
            "源路径规则仅作为适用范围提示，不作为 {target_label} 的硬触发器：{}",
            paths
                .iter()
                .map(|p| format!("`{p}`"))
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    let body = if portable {
        body
    } else {
        let mut names = known.to_vec();
        names.extend([directory.to_owned(), source_name, name.clone()]);
        let body = rewrite_invocations(&body, &unique(names), &mut warnings);
        rewrite_tool_calls(&body)
    };
    let body = arguments_with_mode(&body, &fields, portable, &mut warnings);
    if body.contains(if portable {
        "<skill-argument"
    } else {
        "__CODEX_SKILL_ARGUMENT"
    }) || fields.get("argument-hint").is_some()
        || fields.get("arguments").is_some()
    {
        guidance.push(if portable {
            "源参数占位符已改成 <skill-argument…> 通用标记；执行步骤前必须从用户当前请求中替换，参数不明确时先询问，绝不要把标记原样传给 shell。".into()
        } else {
            "Claude 参数占位符已改成 __CODEX_SKILL_ARGUMENT…__ 标记；执行步骤前必须从用户当前请求中替换，参数不明确时先询问，绝不要把标记原样传给 shell。".into()
        });
        let hint = readable.get("argument-hint").cloned().unwrap_or_default();
        if !hint.is_empty() {
            guidance.push(format!("源参数提示：{hint}"));
        }
        let contract = readable.get("arguments").cloned().unwrap_or_default();
        if !contract.is_empty() {
            guidance.push(format!("源参数约定（仅作说明）：{contract}"));
        }
    }
    let body = runtime_with_markers(&body, true, portable, &mut warnings);
    let body = replace_unescaped(
        &body,
        &re(r"\$\{CLAUDE_SKILL_DIR\}|\$CLAUDE_SKILL_DIR\b"),
        |_| ".".into(),
    );
    let body = dynamic(
        &body,
        clean(&fields["shell"]).eq_ignore_ascii_case("powershell"),
        &mut warnings,
    );
    if warnings
        .iter()
        .any(|w| w.contains("处 Claude 动态命令注入已转成"))
    {
        let target_label = if portable { "目标客户端" } else { "Codex" };
        guidance.push(format!("源正文中的 Claude 动态命令注入已改成普通执行步骤；{target_label} 不会预执行，必须先审查命令再运行并使用输出。"));
    }
    let target_label = if portable { "目标客户端" } else { "Codex" };
    for (label, note) in [
        (
            "CLAUDE_PROJECT_DIR",
            format!("CLAUDE_PROJECT_DIR 不会在 {target_label} 中展开；使用相关路径前先确定当前仓库根目录。"),
        ),
        (
            "CLAUDE_EFFORT",
            format!("CLAUDE_EFFORT 不会在 {target_label} 中展开；按当前模型和任务复杂度选择合理推理强度。"),
        ),
        (
            "CLAUDE_SESSION_ID",
            format!("CLAUDE_SESSION_ID 不会在 {target_label} 中展开；如确需关联记录，请在运行时显式取得或生成会话标识。"),
        ),
        (
            "CLAUDE_SKILL_DIR",
            "源 CLAUDE_SKILL_DIR 路径已改为相对 Skill 根目录；解析文件引用时以当前 SKILL.md 所在目录为根。".into(),
        ),
    ] {
        if source_body.contains(label)
            && dynamic_re(&format!(r"\$\{{{label}\}}|\${label}\b"))
                .find_iter(&source_body)
                .any(|m| !escaped(&source_body, m.start()))
        {
            guidance.push(note);
        }
    }
    if re(r"\$\{CLAUDE_PLUGIN_(?:ROOT|DATA)\}|\$CLAUDE_PLUGIN_(?:ROOT|DATA)\b|\$\{user_config\.[^}\n]+\}").find_iter(&source_body).any(|m|!escaped(&source_body,m.start())) {
        guidance.push("检测到 Claude 插件级变量；当前同步只迁移独立 Skill 包，不包含插件根、持久数据目录或 user_config，相关值已改为显式不可用标记，使用前必须人工配置。".into());
    }
    let body = if guidance.is_empty() {
        body
    } else {
        format!(
            "## {}\n\n{}\n\n{body}",
            if portable {
                "转换说明"
            } else {
                "Codex 转换说明"
            },
            unique(guidance)
                .iter()
                .map(|s| format!("- {s}"))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };
    let body = if bindings.is_empty() {
        body
    } else {
        format!(
            "## Codex tool bindings\n\n{}\n\n{body}",
            bindings.join("\n")
        )
    };
    let content = format!(
        "---\n{}---\n\n{}\n",
        serde_yaml_ng::to_string(&output).map_err(err)?,
        body.trim_start_matches('\n')
    );
    Ok(Converted {
        name,
        content: content.into_bytes(),
        warnings: unique(warnings),
        disabled: boolean_value(&fields["disable-model-invocation"]) == Some(true),
    })
}
/// Merge one policy field without serializing unrelated YAML or losing comments.
pub fn skill_policy(existing: Option<&[u8]>, disabled: bool) -> Result<Option<Vec<u8>>> {
    let source =
        std::str::from_utf8(existing.unwrap_or_default()).map_err(|_| "openai.yaml 不是 UTF-8")?;
    if disabled && yaml(source)?["policy"]["allow_implicit_invocation"] == true {
        return Err("openai.yaml 显式允许自动调用，与源 Skill 的禁用选择冲突；未覆盖".into());
    }
    skill_policy_candidate(existing, disabled)
}
// Generate a proposed target for a visible conflict. This never authorizes a
// write; the transaction still requires use-source/force and an exact backup.
pub fn skill_policy_candidate(existing: Option<&[u8]>, disabled: bool) -> Result<Option<Vec<u8>>> {
    let source =
        std::str::from_utf8(existing.unwrap_or_default()).map_err(|_| "openai.yaml 不是 UTF-8")?;
    let parsed = yaml(source)?;
    if !disabled {
        return Ok(existing.map(<[u8]>::to_vec));
    }
    if parsed["policy"]["allow_implicit_invocation"] == false {
        return Ok(existing.map(<[u8]>::to_vec));
    }
    if parsed.get("policy").is_some() && !parsed["policy"].is_object() {
        return Err("openai.yaml policy 必须是映射，未覆盖".into());
    }
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let normalized = source.replace("\r\n", "\n");
    let mut lines: Vec<String> = normalized.lines().map(str::to_owned).collect();
    if let Some(index) = lines
        .iter()
        .position(|l| re(r"^policy:\s*(#.*)?$").is_match(l))
    {
        let end = (index + 1..lines.len())
            .find(|i| !lines[*i].trim().is_empty() && !lines[*i].starts_with([' ', '\t', '#']))
            .unwrap_or(lines.len());
        let existing = (index + 1..end)
            .find(|i| re(r"^\s+allow_implicit_invocation\s*:").is_match(&lines[*i]));
        if let Some(i) = existing {
            let captures =
                re(r"^(\s+allow_implicit_invocation\s*:\s*)(?:true|false)(\s*(?:#.*)?)$")
                    .captures(&lines[i])
                    .ok_or("策略采用非标准布局，未覆盖，请手动调整")?;
            lines[i] = format!("{}false{}", &captures[1], &captures[2]);
        } else {
            lines.insert(index + 1, "  allow_implicit_invocation: false".into());
        }
    } else if parsed.get("policy").is_some() {
        return Err("policy 使用内联或复杂布局，未重排配置，请手动调整".into());
    } else {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.extend([
            "policy:".into(),
            "  allow_implicit_invocation: false".into(),
        ]);
    }
    let merged = lines.join(newline) + newline;
    let checked = yaml(&merged)?;
    if checked["policy"]["allow_implicit_invocation"] != false {
        return Err("策略字段往返校验失败".into());
    }
    Ok(Some(merged.into_bytes()))
}
/// Restore only our generated false value; preserve later external choices.
pub fn restore_policy(current: &[u8], original: Option<&[u8]>) -> Result<Option<Vec<u8>>> {
    let desired =
        yaml(std::str::from_utf8(original.unwrap_or_default()).map_err(|_| "配置备份不是 UTF-8")?)?
            ["policy"]["allow_implicit_invocation"]
            .as_bool();
    let actual = yaml(std::str::from_utf8(current).map_err(|_| "配置不是 UTF-8")?)?["policy"]
        ["allow_implicit_invocation"]
        .as_bool();
    if desired == actual || actual != Some(false) {
        return Ok(Some(current.to_vec()));
    }
    rebase_policy(current, original)
}
pub fn rebase_policy(current: &[u8], original: Option<&[u8]>) -> Result<Option<Vec<u8>>> {
    let source = std::str::from_utf8(current).map_err(|_| "Skill policy 不是 UTF-8")?;
    let previous = yaml(
        std::str::from_utf8(original.unwrap_or_default())
            .map_err(|_| "Skill policy 原始备份不是 UTF-8")?,
    )?;
    let previous = previous["policy"]["allow_implicit_invocation"].as_bool();
    if previous == Some(false) {
        return Ok(Some(current.to_vec()));
    }
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let normalized = source.replace("\r\n", "\n");
    let mut lines: Vec<String> = normalized.lines().map(str::to_string).collect();
    let begin = lines
        .iter()
        .position(|s| re(r"^policy:\s*(#.*)?$").is_match(s))
        .ok_or("Skill policy 使用复杂布局，无法保留字段备份，请手动处理")?;
    let end = (begin + 1..lines.len())
        .find(|i| !lines[*i].trim().is_empty() && !lines[*i].starts_with([' ', '\t', '#']))
        .unwrap_or(lines.len());
    let field = (begin + 1..end)
        .find(|i| re(r"^\s+allow_implicit_invocation\s*:").is_match(&lines[*i]))
        .ok_or("Skill policy 受管字段缺失，备份已保留")?;
    if previous == Some(true) {
        let capture = re(r"^(\s+allow_implicit_invocation\s*:\s*)false(\s*(?:#.*)?)$")
            .captures(&lines[field])
            .ok_or("Skill policy 原值已被外部修改，未重建备份")?;
        lines[field] = format!("{}true{}", &capture[1], &capture[2]);
    } else {
        let removed = lines.remove(field);
        if let Some(comment) = removed.split_once('#').map(|(_, c)| c) {
            lines.insert(field, format!("#{}", comment));
        }
        let without = lines.join(newline) + newline;
        if yaml(&without)?["policy"].is_null() {
            let header = lines.remove(begin);
            if let Some(comment) = header.split_once('#').map(|(_, c)| c) {
                lines.insert(begin, format!("#{}", comment));
            }
        }
    }
    let result = lines.join(newline) + newline;
    yaml(&result)?;
    Ok((!result.trim().is_empty()).then(|| result.into_bytes()))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn skill_variables_and_literal_regions() {
        let source=b"---\nname: old\ndescription: Use safely\ndisable-model-invocation: true\nuser-invocable: false\nhooks:\n  Stop: secret\n---\nUse /review /fix\n`use /review`\n[use /review](/review)\n```bash\nuse /review\n```\n$ARGUMENTS[0] $1 \\$1 ${CLAUDE_SKILL_DIR}/scripts/run.sh\n!`echo safe`\n";
        let output = skill(source, "review", &["review".into(), "fix".into()]).unwrap();
        let text = String::from_utf8(output.content).unwrap();
        assert!(text.contains("Use $review $fix"));
        assert!(text.contains("`use /review`"));
        assert!(text.contains("[use /review](/review)"));
        assert!(text.contains("```bash\nuse /review"));
        assert!(text.contains("__CODEX_SKILL_ARGUMENT_0__"));
        assert!(text.contains("__CODEX_SKILL_ARGUMENT_1__"));
        assert!(text.contains("\\$1"));
        assert!(text.contains("./scripts/run.sh"));
        assert!(!text.contains("!`echo safe`"));
        assert!(!text.contains("Stop: secret"));
        assert!(output.disabled);
    }
    #[test]
    fn tool_bindings_preserve_scopes_and_literal_examples() {
        let source = b"---\nname: review\ndescription: Review files\nallowed-tools: Read Grep Bash(git status:*)\ndisallowed-tools: [Write]\n---\nUse `Read` and Grep. AskUserQuestion when needed.\nDo not use Grep and Write for this step.\n> Use Read as an example.\n```text\nUse Read.\n```\n";
        let converted = skill(source, "review", &[]).unwrap();
        let body = String::from_utf8(converted.content).unwrap();
        assert!(body.contains("Use `exec_command` with `cmd` set to `Get-Content"));
        assert!(body.contains("and `exec_command` with `cmd` set to `rg -n"));
        assert!(body.contains("Use `request_user_input` with `questions`"));
        assert!(body.contains("Scope the operation to `Bash(git status:*)`"));
        assert!(body.contains("Do not create or overwrite whole files via `apply_patch`"));
        assert!(body.contains("Do not use Grep and Write for this step."));
        assert!(body.contains("> Use Read as an example.\n```text\nUse Read.\n```"));
        assert!(converted
            .warnings
            .iter()
            .any(|line| line.contains("预授权不适用于 Codex")));
        assert!(converted
            .warnings
            .iter()
            .any(|line| line.contains("`disallowed-tools`")));
    }
    #[test]
    fn policy_preserves_comments_and_unknown_fields() {
        let source =
            b"# original\ninterface:\n  display_name: Test # keep\npolicy:\n  another: yes\n";
        let result = skill_policy(Some(source), true).unwrap().unwrap();
        let text = String::from_utf8(result).unwrap();
        assert!(text.contains("display_name: Test # keep"));
        assert!(text.contains("another: yes"));
        assert!(text.contains("allow_implicit_invocation: false"));
        assert!(skill_policy(
            Some(b"policy:\n  allow_implicit_invocation: true # choice\n"),
            true
        )
        .is_err());
        assert_eq!(
            skill_policy(Some(text.as_bytes()), true).unwrap().unwrap(),
            text.as_bytes()
        );
    }
    #[test]
    fn policy_backup_keeps_later_foreign_fields_without_our_override() {
        let source=b"# user comment\ninterface:\n  display_name: Later choice\npolicy:\n  another: true\n  allow_implicit_invocation: false # hint\n";
        let projected = rebase_policy(source, None).unwrap().unwrap();
        let text = String::from_utf8(projected).unwrap();
        assert!(text.contains("Later choice"));
        assert!(text.contains("another: true"));
        assert!(text.contains("# hint"));
        assert!(!text.contains("allow_implicit_invocation"));
        let with_true = rebase_policy(
            source,
            Some(b"policy:\n  allow_implicit_invocation: true\n"),
        )
        .unwrap()
        .unwrap();
        assert!(String::from_utf8(with_true)
            .unwrap()
            .contains("allow_implicit_invocation: true # hint"));
        assert!(
            rebase_policy(b"policy:\n  allow_implicit_invocation: false\n", None)
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn policy_restoration_preserves_a_later_external_choice() {
        let current = b"interface:\n  display_name: Later choice\npolicy:\n  allow_implicit_invocation: true # explicit\n";
        assert_eq!(restore_policy(current, None).unwrap().unwrap(), current);
        assert_eq!(
            restore_policy(
                current,
                Some(b"policy:\n  allow_implicit_invocation: false\n")
            )
            .unwrap()
            .unwrap(),
            current
        );
    }
    #[test]
    fn agent_never_elevates_permissions_or_executes_hooks() {
        let agent=parse_claude_agent(b"---\nname: reviewer\ndescription: Review\ntools: Read, Agent(Explore, helper)\ndisallowedTools: Agent(helper)\npermissionMode: bypassPermissions\nhooks: secret\nmodel: opus\neffort: high\n---\n${CLAUDE_PROJECT_DIR}\n","reviewer.md").unwrap();
        let output = claude_agent_to_codex(&agent, &HashSet::new()).unwrap();
        let source = String::from_utf8(output.content).unwrap();
        let doc = source.parse::<DocumentMut>().unwrap();
        assert_eq!(doc["model_reasoning_effort"].as_str(), Some("high"));
        assert_eq!(doc["model"].as_str(), Some("gpt-6.1-sol"));
        assert!(doc.get("hooks").is_none());
        assert!(doc.get("approval_policy").is_none());
        assert!(!source.contains("secret"));
        assert!(source.contains("explorer"));
        assert!(source.contains("不要委派给：helper"));
        assert!(source.contains("__CODEX_PROJECT_ROOT__"));
    }
    #[test]
    fn agent_conversion_uses_the_supplied_table_for_new_roles_and_default_effort() {
        let mapping: ModelMappingTable = serde_json::from_str(
            r#"{
            "defaultReasoningEffort":"medium",
            "rules":[{"source":"custom-role","target":"custom-target-model"}]
        }"#,
        )
        .unwrap();
        let bytes =
            b"---\nname: reviewer\ndescription: Review\nmodel: custom-role\n---\nReview code.\n";
        let agent = parse_claude_agent(bytes, "reviewer.md").unwrap();
        let converted = claude_agent_with_mapping(
            &agent,
            &HashSet::new(),
            &mapping,
            &ModelEffortCatalog::default(),
        )
        .unwrap();
        let doc = std::str::from_utf8(&converted.content)
            .unwrap()
            .parse::<DocumentMut>()
            .unwrap();
        assert_eq!(doc["model"].as_str(), Some("custom-target-model"));
        assert_eq!(doc["model_reasoning_effort"].as_str(), Some("medium"));
        let mut explicit = agent;
        explicit.fields["effort"] = json!("high");
        let converted = claude_agent_with_mapping(
            &explicit,
            &HashSet::new(),
            &mapping,
            &ModelEffortCatalog::default(),
        )
        .unwrap();
        let doc = std::str::from_utf8(&converted.content)
            .unwrap()
            .parse::<DocumentMut>()
            .unwrap();
        assert_eq!(doc["model_reasoning_effort"].as_str(), Some("high"));
    }
    #[test]
    fn agent_model_roles_map_to_requested_codex_models_with_high_as_the_default() {
        let table: Value = serde_json::from_str(include_str!("sync-model-mapping.json")).unwrap();
        assert_eq!(table["schemaVersion"], 2);
        assert!(table["rules"].as_array().unwrap().len() >= 3);
        for (source, expected) in [
            ("opus", Some("gpt-6.1-sol")),
            ("claude-opus-4-7", Some("gpt-6.1-sol")),
            ("claude-opus-4-6", Some("gpt-6.1-sol")),
            ("sonnet", Some("gpt-6.1-terra")),
            ("claude-sonnet-4-6", Some("gpt-6.1-terra")),
            ("deepseek-v4-pro", Some("gpt-6.1-terra")),
            ("haiku", Some("gpt-6-luna")),
            ("claude-haiku-4-5", Some("gpt-6-luna")),
            ("glm-5.1", Some("gpt-6-luna")),
            ("  OpUs  ", Some("gpt-6.1-sol")),
            ("inherit", None),
            ("unmapped-model", None),
            ("", None),
        ] {
            let bytes = format!(
                "---\nname: reviewer\ndescription: Review\nmodel: '{source}'\n---\nReview code.\n"
            );
            let agent = parse_claude_agent(bytes.as_bytes(), "reviewer.md").unwrap();
            let converted = claude_agent_to_codex(&agent, &HashSet::new()).unwrap();
            let doc = std::str::from_utf8(&converted.content)
                .unwrap()
                .parse::<DocumentMut>()
                .unwrap();
            assert_eq!(
                doc.get("model").and_then(Item::as_str),
                expected,
                "{source}"
            );
            assert_eq!(doc["model_reasoning_effort"].as_str(), Some("high"));
            if source == "unmapped-model" {
                assert!(converted
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("模型映射")));
            }
        }
        for effort in ["low", "medium", "high", "xhigh"] {
            let bytes = format!("---\nname: reviewer\ndescription: Review\nmodel: sonnet\neffort: {effort}\n---\nReview code.\n");
            let agent = parse_claude_agent(bytes.as_bytes(), "reviewer.md").unwrap();
            let converted = claude_agent_to_codex(&agent, &HashSet::new()).unwrap();
            let doc = std::str::from_utf8(&converted.content)
                .unwrap()
                .parse::<DocumentMut>()
                .unwrap();
            assert_eq!(doc["model_reasoning_effort"].as_str(), Some(effort));
            assert_eq!(doc["model"].as_str(), Some("gpt-6.1-terra"));
        }
    }
    #[test]
    fn user_rules_keep_order_and_can_inherit_the_current_model() {
        let mapping = ModelMappingTable::from_value(&json!({
            "defaultReasoningEffort":"bogus",
            "rules":[
                {"source":"Claude-*","target":"first"},
                {"source":"claude-opus-*","target":"second"},
                {"source":"opus","target":"inherit"},
                {"source":"","target":"ignored"}
            ]
        }))
        .unwrap();
        assert_eq!(mapping.rules.len(), 3);
        assert_eq!(mapping.default_reasoning_effort, "high");
        assert_eq!(mapping.resolve("claude-opus-4-7"), Some("first"));
        for (model, expected) in [("claude-opus-4-7", Some("first")), ("opus", None)] {
            let bytes =
                format!("---\nname: reviewer\ndescription: Review\nmodel: {model}\n---\nReview.\n");
            let agent = parse_claude_agent(bytes.as_bytes(), "reviewer.md").unwrap();
            let converted = claude_agent_with_mapping(
                &agent,
                &HashSet::new(),
                &mapping,
                &ModelEffortCatalog::default(),
            )
            .unwrap();
            let doc = std::str::from_utf8(&converted.content)
                .unwrap()
                .parse::<DocumentMut>()
                .unwrap();
            assert_eq!(doc.get("model").and_then(Item::as_str), expected);
            assert!(converted.warnings.iter().all(|w| !w.contains("模型映射")));
        }
        assert!(ModelMappingTable::from_value(&json!(null)).is_none());
    }
    #[test]
    fn effort_resolution_reuses_target_model_capabilities_and_converges_safely() {
        let catalog = ModelEffortCatalog::default()
            .with_model_efforts("gpt-6.1-sol", &["low", "medium", "high", "xhigh", "max"])
            .with_model_efforts("gpt-5.4", &["none", "low", "medium", "high", "xhigh"])
            .with_model_efforts("kimi-k3", &["low", "high", "max"])
            .with_model_efforts("gemini-3.1-pro-preview", &["low", "medium", "high"])
            .with_model_efforts("qwen3.8-max", &["low", "medium", "xhigh"])
            .with_model_efforts("qwen3-coder-plus", &[])
            .with_model_efforts(
                "claude-opus-5-5",
                &["low", "medium", "high", "xhigh", "max"],
            )
            .with_model_efforts("claude-opus-4-6", &["low", "medium", "high", "max"]);
        let mapping = ModelMappingTable {
            default_reasoning_effort: "high".into(),
            rules: vec![
                ModelRule {
                    source: "sol".into(),
                    target: "gpt-6.1-sol".into(),
                },
                ModelRule {
                    source: "g54".into(),
                    target: "gpt-5.4".into(),
                },
                ModelRule {
                    source: "kimi".into(),
                    target: "kimi-k3".into(),
                },
                ModelRule {
                    source: "gem".into(),
                    target: "gemini-3.1-pro-preview".into(),
                },
                ModelRule {
                    source: "qwen".into(),
                    target: "qwen3.8-max".into(),
                },
                ModelRule {
                    source: "coder".into(),
                    target: "qwen3-coder-plus".into(),
                },
            ],
        };
        let convert = |model: &str, effort: &str| {
            let effort_line = if effort.is_empty() {
                String::new()
            } else {
                format!("effort: {effort}\n")
            };
            let bytes = format!(
                "---\nname: reviewer\ndescription: Review\nmodel: {model}\n{effort_line}---\nBody.\n"
            );
            let agent = parse_claude_agent(bytes.as_bytes(), "reviewer.md").unwrap();
            let converted =
                claude_agent_with_mapping(&agent, &HashSet::new(), &mapping, &catalog).unwrap();
            let doc = std::str::from_utf8(&converted.content)
                .unwrap()
                .parse::<DocumentMut>()
                .unwrap();
            (
                doc.get("model_reasoning_effort")
                    .and_then(Item::as_str)
                    .map(str::to_owned),
                converted.warnings,
            )
        };
        assert_eq!(convert("sol", "xhigh").0.as_deref(), Some("xhigh"));
        let (sol_max, sol_warn) = convert("sol", "max");
        assert_eq!(sol_max.as_deref(), Some("max"));
        assert!(sol_warn.is_empty());

        let (g54_max, g54_warn) = convert("g54", "max");
        assert_eq!(g54_max.as_deref(), Some("xhigh"));
        assert!(g54_warn
            .iter()
            .any(|w| w.contains("已按模型能力调整为 xhigh")));

        assert_eq!(convert("kimi", "medium").0.as_deref(), Some("high"));
        assert_eq!(convert("kimi", "xhigh").0.as_deref(), Some("max"));
        assert_eq!(convert("kimi", "none").0.as_deref(), Some("low"));

        let (gem_xhigh, gem_warn) = convert("gem", "xhigh");
        assert_eq!(gem_xhigh.as_deref(), Some("high"));
        assert!(gem_warn
            .iter()
            .any(|w| w.contains("已按模型能力调整为 high")));

        // Default effort "high" on qwen3.8-max [low, medium, xhigh] adjusts to xhigh.
        let (qwen_default, qwen_warn) = convert("qwen", "");
        assert_eq!(qwen_default.as_deref(), Some("xhigh"));
        assert!(qwen_warn
            .iter()
            .any(|w| w.contains("已按模型能力调整为 xhigh")));

        // Explicitly non-reasoning model omits effort.
        let (coder_explicit, coder_warn) = convert("coder", "high");
        assert_eq!(coder_explicit, None);
        assert!(coder_warn.iter().any(|w| w.contains("不支持推理强度设置")));
        let (coder_default, coder_default_warn) = convert("coder", "");
        assert_eq!(coder_default, None);
        assert!(coder_default_warn.is_empty());

        // Codex -> Claude reuses catalog for concrete Claude models.
        let claude_rules = vec![
            ModelRule {
                source: "gpt-6.1-sol".into(),
                target: "claude-opus-5-5".into(),
            },
            ModelRule {
                source: "gpt-5.4".into(),
                target: "claude-opus-4-6".into(),
            },
        ];
        let (_, claude_55) = codex_agent_with_claude_rules(
            b"name = \"rev\"\ndescription = \"Rev\"\nmodel = \"gpt-6.1-sol\"\nmodel_reasoning_effort = \"max\"\ndeveloper_instructions = \"Do\"\n",
            "rev.toml",
            &claude_rules,
            &catalog,
        )
        .unwrap();
        assert!(std::str::from_utf8(&claude_55.content)
            .unwrap()
            .contains("effort: max"));

        let (_, claude_46) = codex_agent_with_claude_rules(
            b"name = \"rev\"\ndescription = \"Rev\"\nmodel = \"gpt-5.4\"\nmodel_reasoning_effort = \"xhigh\"\ndeveloper_instructions = \"Do\"\n",
            "rev.toml",
            &claude_rules,
            &catalog,
        )
        .unwrap();
        assert!(std::str::from_utf8(&claude_46.content)
            .unwrap()
            .contains("effort: max"));
        assert!(claude_46
            .warnings
            .iter()
            .any(|w| w.contains("已按模型能力调整为 max")));
    }
    #[test]
    fn invalid_yaml_and_cross_platform_names() {
        assert!(skill(b"---\nname: one\nname: two\n---\nbody", "x", &[]).is_err());
        assert_eq!(safe_name("Caf\u{00e9} Skill", true), "cafe-skill");
        assert_eq!(safe_name("CON", true), "x-con");
        let portable_with_trailing_blanks = b"\xef\xbb\xbf---\r\nname: compose-blueprint\r\ndescription: Route blueprints\r\nargument-hint: hint\r\nuser-invocable: true\r\ndisable-model-invocation: false\r\n---\r\n\r\nRead `flow/SKILL.md` for FlowGraph / BT.\r\n\r\n\r\n";
        assert!(!skill_needs_conversion(
            portable_with_trailing_blanks,
            "compose-blueprint",
            &["compose-blueprint".into()],
        )
        .unwrap());
    }
    #[test]
    fn portable_skill_keeps_standard_prose_without_codex_tool_rewrites() {
        let source = b"---\nname: Review\ndescription: Review code\nwhen_to_use: before merge\ndisable-model-invocation: true\nallowed-tools: Read Edit Bash\n---\nUse /Review with $ARGUMENTS[0] at ${CLAUDE_SKILL_DIR}/scripts/check.sh and ${CLAUDE_PROJECT_DIR}.\nUse Read and Edit to inspect.\n!`echo check`\n";
        let output =
            skill_with_mode(source, "Review", &["Review".into()], SkillMode::Portable).unwrap();
        let text = String::from_utf8(output.content).unwrap();
        assert!(output.disabled);
        assert!(text.contains("name: review"));
        assert!(text.contains("Use when: before merge"));
        assert!(text.contains("<skill-argument-0>"));
        assert!(text.contains("./scripts/check.sh"));
        assert!(text.contains("<project-root>"));
        assert!(text.contains("Use /Review"));
        assert!(text.contains("Use Read and Edit to inspect."));
        assert!(!text.contains("exec_command"));
        assert!(!text.contains("apply_patch"));
        assert!(!text.contains("Codex tool bindings"));
        assert!(!text.contains("__CODEX_SKILL_ARGUMENT"));
        assert!(!text.contains("!`echo check`"));
    }
    #[test]
    fn antigravity_agents_map_tools_and_avoid_builtin_name_collisions() {
        let researcher = parse_claude_agent(
            b"---\nname: research\ndescription: Codebase researcher\ntools: Read, Grep, Bash\nmodel: opus\ncolor: blue\n---\nInspect ${CLAUDE_PROJECT_DIR}.\n",
            "research.md",
        )
        .unwrap();
        let lead = parse_claude_agent(
            b"---\nname: lead\ndescription: Lead reviewer\ndisallowedTools: Write\n---\nCoordinate reviews.\n",
            "lead.md",
        )
        .unwrap();
        let mut renamed = HashMap::new();
        renamed.insert("research".into(), "custom-research".into());
        let known = HashSet::from(["research".into(), "lead".into()]);
        let out_research = claude_agent_to_antigravity(&researcher, &known, &renamed).unwrap();
        assert_eq!(out_research.name, "custom-research");
        let text = String::from_utf8(out_research.content).unwrap();
        assert!(text.contains("name: custom-research"));
        assert!(text.contains("subagent: true"));
        assert!(text.contains("mainAgent: false"));
        assert!(text.contains("- read_file"));
        assert!(text.contains("- run_command"));
        assert!(text.contains("- manage_task"));
        assert!(!text.contains("model:"));
        assert!(!text.contains("color:"));
        assert!(text.contains("<project-root>"));
        assert!(out_research
            .warnings
            .iter()
            .any(|w| w.contains("内置子代理重名")));

        let out_lead = claude_agent_to_antigravity(&lead, &known, &renamed).unwrap();
        let lead_text = String::from_utf8(out_lead.content).unwrap();
        assert!(lead_text.contains("- read_file"));
        assert!(lead_text.contains("- edit_file"));
        assert!(!lead_text.contains("- write_file"));
        assert!(lead_text.contains("- invoke_subagent"));

        let from_codex = codex_agent_to_antigravity(
            b"name = \"browser\"\ndescription = \"Custom web helper\"\nmodel = \"gpt-6\"\ndeveloper_instructions = \"Check pages.\"\n",
            "browser.toml",
        )
        .unwrap();
        assert_eq!(from_codex.name, "custom-browser");
        let codex_text = String::from_utf8(from_codex.content).unwrap();
        assert!(codex_text.contains("name: custom-browser"));
        assert!(codex_text.contains("subagent: true"));
        assert!(codex_text.contains("- read_file"));

        let native = parse_antigravity_agent(
            b"---\nname: browser\ndescription: Explicit native browser agent\nsubagent: true\nmainAgent: false\ntools:\n  - read_file\n---\nNative body.\n",
            "browser.md",
        )
        .unwrap();
        assert_eq!(native.name, "browser");
    }
}
