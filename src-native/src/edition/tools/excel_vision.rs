//! Compile observed graph JSON into a restricted diagram grammar.
use regex::Regex;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Node {
    id: String,
    text: String,
}
#[derive(Deserialize)]
struct Edge {
    from: String,
    to: String,
    label: String,
    evidence: String,
    uncertain: bool,
}
#[derive(Deserialize)]
struct Graph {
    kind: String,
    title: String,
    direction: String,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    notes: Vec<String>,
}

static LETTER_NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{N} ]$").unwrap());
static PUNCTUATION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{P}$").unwrap());

fn allowed_char(c: char) -> bool {
    LETTER_NUMBER.is_match(&c.to_string())
        || (!c.is_ascii() && PUNCTUATION.is_match(&c.to_string()))
}
fn label(text: &str) -> String {
    text.chars()
        .map(|c| {
            if allowed_char(c) {
                c.to_string()
            } else {
                format!("#{};", c as u32)
            }
        })
        .collect()
}
fn plain(text: &str) -> String {
    static NEWLINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\r\n]+").unwrap());
    NEWLINES
        .replace_all(text, " ")
        .chars()
        .map(|c| {
            if "<>&```*_[]#!\\".contains(c) {
                format!("&#{};", c as u32)
            } else {
                c.to_string()
            }
        })
        .collect()
}
fn valid_label(text: &str) -> bool {
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '#' {
            let Some(end) = rest.find(';') else {
                return false;
            };
            let digits = &rest[1..end];
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
            rest = &rest[end + 1..];
        } else {
            if !allowed_char(c) {
                return false;
            }
            rest = &rest[c.len_utf8()..];
        }
    }
    true
}
pub(super) fn validate_generated(source: &str) -> Result<(), String> {
    static NODE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"^  (N[0-9]+)\["(.*)"\]$"#).unwrap());
    static EDGE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"^  (N[0-9]+) -->(?:\|"(.*)"\|)? (N[0-9]+)$"#).unwrap());
    let mut lines = source.lines();
    if !matches!(lines.next(), Some("flowchart LR" | "flowchart TD")) {
        return Err("程序生成的 Mermaid 方向无效".into());
    }
    let mut nodes = BTreeSet::new();
    let mut edges = vec![];
    for line in lines {
        if let Some(node) = NODE.captures(line) {
            if !valid_label(&node[2]) || !nodes.insert(node[1].to_owned()) {
                return Err("程序生成的 Mermaid 节点无效".into());
            }
        } else if let Some(edge) = EDGE.captures(line) {
            if edge.get(2).is_some_and(|v| !valid_label(v.as_str())) {
                return Err("程序生成的 Mermaid 标签无效".into());
            }
            edges.push((edge[1].to_owned(), edge[3].to_owned()));
        } else {
            return Err("程序生成的 Mermaid 不符合受限语法".into());
        }
    }
    if nodes.is_empty()
        || edges
            .iter()
            .any(|(a, b)| !nodes.contains(a) || !nodes.contains(b))
    {
        return Err("程序生成的 Mermaid 存在无效节点引用".into());
    }
    Ok(())
}
fn compile(reply: &str) -> Result<String, String> {
    let graph: Graph = serde_json::from_str(reply).map_err(|_| "流程图 JSON 字段类型或结构无效")?;
    if graph.kind != "flowchart"
        || !["LR", "TD"].contains(&graph.direction.as_str())
        || graph.nodes.is_empty()
        || graph.nodes.len() > 100
        || graph.edges.len() > 200
    {
        return Err("流程图需要合法方向、1 至 100 个节点和至多 200 条连线".into());
    }
    let mut ids = BTreeMap::new();
    for (i, node) in graph.nodes.iter().enumerate() {
        if node.id.trim().is_empty()
            || node.text.trim().is_empty()
            || ids.insert(node.id.clone(), format!("N{i}")).is_some()
        {
            return Err("节点必须有非空且唯一的 id，以及非空 text".into());
        }
    }
    let mut seen = BTreeSet::new();
    for edge in &graph.edges {
        if !ids.contains_key(&edge.from)
            || !ids.contains_key(&edge.to)
            || edge.evidence.trim().is_empty()
            || !seen.insert((&edge.from, &edge.to, &edge.label))
        {
            return Err("连线引用、依据或重复连线校验失败，请沿原图箭头核对".into());
        }
    }
    let mut lines = vec![format!("flowchart {}", graph.direction)];
    for node in &graph.nodes {
        lines.push(format!("  {}[\"{}\"]", ids[&node.id], label(&node.text)));
    }
    for edge in graph.edges.iter().filter(|edge| !edge.uncertain) {
        let condition = if edge.label.is_empty() {
            String::new()
        } else {
            format!("|\"{}\"|", label(&edge.label))
        };
        lines.push(format!(
            "  {} -->{} {}",
            ids[&edge.from], condition, ids[&edge.to]
        ));
    }
    let source = lines.join("\n");
    validate_generated(&source)?;
    let mut parts = vec![];
    if !graph.title.is_empty() {
        parts.push(format!("## {}", plain(&graph.title)));
    }
    parts.extend(["```mermaid".into(), source, "```".into()]);
    let uncertain: Vec<_> = graph.edges.iter().filter(|edge| edge.uncertain).collect();
    if !uncertain.is_empty() {
        parts.extend([String::new(), "待核对连线（未写入流程图）：".into()]);
        for edge in uncertain {
            let from = &graph
                .nodes
                .iter()
                .find(|node| node.id == edge.from)
                .unwrap()
                .text;
            let to = &graph
                .nodes
                .iter()
                .find(|node| node.id == edge.to)
                .unwrap()
                .text;
            let condition = if edge.label.is_empty() {
                "无可辨认文字"
            } else {
                &edge.label
            };
            parts.push(format!(
                "- {} → {}；条件：{}；{}",
                plain(from),
                plain(to),
                plain(condition),
                plain(&edge.evidence)
            ));
        }
    }
    if !graph.notes.is_empty() {
        parts.push(String::new());
    }
    parts.extend(graph.notes.iter().map(|note| format!("- {}", plain(note))));
    Ok(parts.join("\n"))
}
fn unwrap_markdown(text: &str) -> String {
    let trimmed = text.trim();
    let lines: Vec<_> = trimmed.lines().collect();
    if lines.len() < 3 {
        return text.into();
    }
    let first = lines[0];
    let fence: String = first
        .chars()
        .take_while(|c| *c == '`' || *c == '~')
        .collect();
    if fence.len() < 3
        || !fence.chars().all(|c| fence.starts_with(c))
        || !["markdown", "md"].contains(&first[fence.len()..].trim().to_ascii_lowercase().as_str())
        || lines.last().unwrap().trim() != fence
    {
        return text.into();
    }
    let mut inner: Option<String> = None;
    for line in &lines[1..lines.len() - 1] {
        let line = line.trim_start();
        let marker: String = line
            .chars()
            .take_while(|c| *c == '`' || *c == '~')
            .collect();
        if marker.len() < 3 {
            continue;
        }
        let tail = line[marker.len()..].trim();
        if let Some(open) = &inner {
            if marker.starts_with(open.chars().next().unwrap())
                && marker.len() >= open.len()
                && tail.is_empty()
            {
                inner = None;
            }
        } else if tail.is_empty() {
            return text.into();
        } else {
            inner = Some(marker);
        }
    }
    if inner.is_some() {
        text.into()
    } else {
        lines[1..lines.len() - 1].join("\n").trim().into()
    }
}
pub(super) fn description(reply: &str) -> Result<String, String> {
    let content = unwrap_markdown(reply);
    let normalized = content.replace("\r\n", "\n");
    let trimmed = normalized.trim();
    let json = match trimmed.split_once('\n') {
        Some((header, body))
            if ["```json", "```"].contains(&header.trim().to_ascii_lowercase().as_str()) =>
        {
            body.strip_suffix("\n```").unwrap_or(trimmed)
        }
        _ => trimmed,
    };
    let data: serde_json::Value = serde_json::from_str(json)
        .map_err(|_| "请只返回规定的 JSON 对象：流程图使用 flowchart，其他图片使用 description")?;
    if data["kind"] == "flowchart" {
        return compile(json);
    }
    if data["kind"] != "description" {
        return Err("图片 JSON 类型无效".into());
    }
    let markdown = data["markdown"]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .ok_or("description 需要非空 markdown 字段")?;
    let markdown = unwrap_markdown(markdown.trim());
    if markdown.to_ascii_lowercase().contains("```mermaid") {
        return Err("流程图请返回节点和连线 JSON，不要把 Mermaid 放进 markdown 字段".into());
    }
    Ok(markdown)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_graph_contract() {
        let cases: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../assets/excel-flowchart-contract.json"
        ))
        .unwrap();
        for case in cases.as_array().unwrap() {
            let result = description(case["reply"].as_str().unwrap());
            if case["valid"] == true {
                assert_eq!(
                    result.unwrap(),
                    case["expected"].as_str().unwrap(),
                    "{}",
                    case["name"]
                );
            } else {
                assert!(result.is_err(), "{}", case["name"]);
            }
        }
    }
    #[test]
    fn generated_grammar_refuses_injection_and_missing_references() {
        for source in [
            "flowchart LR\n  N0[\"safe\"]\nclick N0 call()",
            "flowchart LR\n  N0[\"safe\"]\n  N0 --> N1",
            "flowchart LR\n  N0[\"bad\"]\n  N0[\"again\"]",
            "flowchart LR\n  N0[\"bad#x;\"]",
        ] {
            assert!(validate_generated(source).is_err());
        }
    }
}
