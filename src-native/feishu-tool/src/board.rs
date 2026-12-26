//! Feishu Whiteboard (画板) fetcher, classifier, mindmap/flowchart renderer, and image downloader.
use super::api::{ApiError, FeishuClient};
use super::compact::write_whiteboard_sidecar_and_summarize;
use super::parsing::guess_extension_from_content_type;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

pub async fn get_whiteboard_nodes(
    client: &FeishuClient,
    board_token: &str,
) -> Result<Vec<Value>, ApiError> {
    let data = client
        .get_json(&format!("board/v1/whiteboards/{board_token}/nodes"), &[])
        .await?;
    if let Some(arr) = data["nodes"].as_array() {
        return Ok(arr.clone());
    }
    if let Some(obj) = data.as_object() {
        for val in obj.values() {
            if let Some(arr) = val.get("nodes").and_then(Value::as_array) {
                return Ok(arr.clone());
            }
        }
    }
    Ok(vec![])
}

pub async fn download_whiteboard_image(
    client: &FeishuClient,
    board_token: &str,
    image_dir: &Path,
) -> Result<Option<String>, ApiError> {
    fs::create_dir_all(image_dir)
        .map_err(|e| ApiError::message(format!("无法创建图片目录：{e}")))?;
    let (bytes, content_type) = match client
        .get_bytes(
            &format!("board/v1/whiteboards/{board_token}/download_as_image"),
            &[],
        )
        .await
    {
        Ok(res) => res,
        Err(e) if e.cancelled => return Err(e),
        Err(_) => return Ok(None),
    };
    if bytes.is_empty() {
        return Ok(None);
    }
    let ext = guess_extension_from_content_type(&content_type);
    let filename = format!("{board_token}{ext}");
    let dest = image_dir.join(&filename);
    fs::write(&dest, &bytes).map_err(|e| ApiError::message(format!("写入白板图片失败：{e}")))?;
    Ok(Some(format!("images/{filename}")))
}

pub fn classify_whiteboard(nodes: &[Value]) -> &'static str {
    let mut types = HashSet::new();
    for node in nodes {
        if let Some(t) = node["type"].as_str() {
            if !t.is_empty() {
                types.insert(t);
            }
        }
    }
    if types.iter().any(|t| t.starts_with("mind_map")) {
        return "mind_map";
    }
    let has_connector = types.contains("connector");
    let has_shape = types.contains("shape") || types.contains("composite_shape");
    let only_flowchart = !types.is_empty()
        && types
            .iter()
            .all(|t| matches!(*t, "connector" | "shape" | "composite_shape"));
    if has_connector && has_shape && only_flowchart {
        return "flowchart";
    }
    "unknown"
}

fn node_xy_key(node: &Value, id: &str) -> (i64, i64, String) {
    let y = (node["y"].as_f64().unwrap_or(0.0) * 1000.0) as i64;
    let x = (node["x"].as_f64().unwrap_or(0.0) * 1000.0) as i64;
    (y, x, id.to_owned())
}

fn mind_map_text(node: &Value) -> String {
    if let Some(t) = node["text"]["text"].as_str() {
        let trimmed = t.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    node["id"].as_str().unwrap_or("").to_owned()
}

fn mind_map_parent_id(node: &Value) -> String {
    node["mind_map"]["parent_id"]
        .as_str()
        .or_else(|| node["mind_map_node"]["parent_id"].as_str())
        .unwrap_or("")
        .to_owned()
}

fn mind_map_declared_children(node: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let root = &node["mind_map_root"];
    for key in [
        "left_children",
        "right_children",
        "top_children",
        "bottom_children",
        "children",
    ] {
        if let Some(arr) = root[key].as_array() {
            for item in arr {
                if let Some(id) = item.as_str().filter(|s| !s.is_empty()) {
                    if seen.insert(id.to_owned()) {
                        out.push(id.to_owned());
                    }
                }
            }
        }
    }
    if let Some(arr) = node["mind_map_node"]["children"].as_array() {
        for item in arr {
            if let Some(id) = item.as_str().filter(|s| !s.is_empty()) {
                if seen.insert(id.to_owned()) {
                    out.push(id.to_owned());
                }
            }
        }
    }
    out
}

pub fn render_mind_map_outline(nodes: &[Value]) -> String {
    let mut node_map: HashMap<String, &Value> = HashMap::new();
    for node in nodes {
        if let Some(id) = node["id"].as_str().filter(|s| !s.is_empty()) {
            node_map.insert(id.to_owned(), node);
        }
    }
    if node_map.is_empty() {
        return String::new();
    }

    let mut child_map: HashMap<String, Vec<String>> =
        node_map.keys().map(|k| (k.clone(), Vec::new())).collect();
    for (id, node) in &node_map {
        for child_id in mind_map_declared_children(node) {
            if node_map.contains_key(&child_id) {
                let list = child_map.entry(id.clone()).or_default();
                if !list.contains(&child_id) {
                    list.push(child_id);
                }
            }
        }
    }

    let mut fallback_children: HashMap<String, Vec<String>> = HashMap::new();
    for (id, node) in &node_map {
        let parent_id = mind_map_parent_id(node);
        if !parent_id.is_empty() && node_map.contains_key(&parent_id) {
            fallback_children
                .entry(parent_id)
                .or_default()
                .push(id.clone());
        }
    }
    for (parent_id, mut children) in fallback_children {
        children.sort_by_key(|cid| node_xy_key(node_map[cid], cid));
        let list = child_map.entry(parent_id).or_default();
        for cid in children {
            if !list.contains(&cid) {
                list.push(cid);
            }
        }
    }

    let mut root_ids: Vec<String> = node_map
        .iter()
        .filter(|(_, node)| !node["mind_map_root"].is_null() || mind_map_parent_id(node).is_empty())
        .map(|(id, _)| id.clone())
        .collect();
    root_ids.sort_by_key(|id| node_xy_key(node_map[id], id));
    if root_ids.is_empty() {
        return String::new();
    }

    let mut lines = vec!["**Mind Map**".to_owned()];
    let mut visited = HashSet::new();

    fn walk(
        id: &str,
        depth: usize,
        node_map: &HashMap<String, &Value>,
        child_map: &HashMap<String, Vec<String>>,
        visited: &mut HashSet<String>,
        lines: &mut Vec<String>,
    ) {
        if !visited.insert(id.to_owned()) {
            return;
        }
        let Some(node) = node_map.get(id) else {
            return;
        };
        let indent = "    ".repeat(depth);
        lines.push(format!("{indent}- {}", mind_map_text(node)));
        if let Some(children) = child_map.get(id) {
            for cid in children {
                walk(cid, depth + 1, node_map, child_map, visited, lines);
            }
        }
    }

    for rid in &root_ids {
        walk(rid, 0, &node_map, &child_map, &mut visited, &mut lines);
    }
    lines.join("\n")
}

fn to_mermaid_id(node_id: &str) -> String {
    let mut norm: String = node_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if norm.is_empty() {
        return "node".to_owned();
    }
    if norm.as_bytes()[0].is_ascii_digit() {
        norm.insert_str(0, "node_");
    }
    norm
}

fn escape_mermaid_label(text: &str) -> String {
    text.replace('"', "'")
        .replace('\r', "")
        .replace('\n', "<br/>")
}

fn connector_endpoint_id(connector: &Value, side: &str) -> String {
    if let Some(id) = connector[side]["attached_object"]["id"]
        .as_str()
        .filter(|s| !s.is_empty())
    {
        return id.to_owned();
    }
    if let Some(id) = connector[format!("{side}_object")]["id"]
        .as_str()
        .filter(|s| !s.is_empty())
    {
        return id.to_owned();
    }
    String::new()
}

fn connector_label(node: &Value) -> String {
    if let Some(t) = node["text"]["text"].as_str() {
        let s = t.trim();
        if !s.is_empty() {
            return s.to_owned();
        }
    }
    let connector = &node["connector"];
    if let Some(c) = connector["caption"].as_str() {
        let s = c.trim();
        if !s.is_empty() {
            return s.to_owned();
        }
    }
    if let Some(obj) = connector["caption"].as_object() {
        for key in ["text", "content", "label"] {
            if let Some(v) = obj.get(key).and_then(Value::as_str) {
                let s = v.trim();
                if !s.is_empty() {
                    return s.to_owned();
                }
            }
        }
    }
    if let Some(items) = connector["captions"]["data"].as_array() {
        let mut parts = Vec::new();
        for item in items {
            if let Some(t) = item["text"].as_str() {
                let s = t.trim();
                if !s.is_empty() {
                    parts.push(s.to_owned());
                }
            }
        }
        if !parts.is_empty() {
            return parts.join(" / ");
        }
    }
    String::new()
}

pub fn render_flowchart_mermaid(nodes: &[Value]) -> String {
    let mut node_map: HashMap<String, &Value> = HashMap::new();
    let mut connectors: Vec<&Value> = Vec::new();

    for node in nodes {
        let kind = node["type"].as_str().unwrap_or("");
        if matches!(kind, "shape" | "composite_shape") {
            if let Some(id) = node["id"].as_str().filter(|s| !s.is_empty()) {
                node_map.insert(id.to_owned(), node);
            }
        } else if kind == "connector" {
            connectors.push(node);
        }
    }
    if node_map.is_empty() {
        return String::new();
    }

    let mut ordered_ids: Vec<String> = node_map.keys().cloned().collect();
    ordered_ids.sort_by_key(|id| node_xy_key(node_map[id], id));

    let mut lines = vec![
        "**Flowchart**".to_owned(),
        "```mermaid".to_owned(),
        "flowchart TD".to_owned(),
    ];

    for id in &ordered_ids {
        let node = node_map[id];
        let label = node["text"]["text"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(id.as_str());
        let shape_type = node["composite_shape"]["type"]
            .as_str()
            .or_else(|| node["shape"]["type"].as_str())
            .unwrap_or("");
        let mid = to_mermaid_id(id);
        let esc = escape_mermaid_label(label);
        let decl = match shape_type {
            "diamond" | "condition_diamond" => format!(r#"    {mid}{{"{esc}"}}"#),
            "circle" | "ellipse" => format!(r#"    {mid}(("{esc}"))"#),
            "round_rect" | "stadium" => format!(r#"    {mid}("{esc}")"#),
            _ => format!(r#"    {mid}["{esc}"]"#),
        };
        lines.push(decl);
    }

    connectors.sort_by_key(|n| node_xy_key(n, n["id"].as_str().unwrap_or("")));
    let mut seen_edges = HashSet::new();
    for conn_node in connectors {
        let conn = &conn_node["connector"];
        let start_id = connector_endpoint_id(conn, "start");
        let end_id = connector_endpoint_id(conn, "end");
        if start_id.is_empty()
            || end_id.is_empty()
            || !node_map.contains_key(&start_id)
            || !node_map.contains_key(&end_id)
        {
            continue;
        }
        let label = connector_label(conn_node);
        let edge = if label.is_empty() {
            format!(
                "{} --> {}",
                to_mermaid_id(&start_id),
                to_mermaid_id(&end_id)
            )
        } else {
            format!(
                r#"{} -->|"{}"| {}"#,
                to_mermaid_id(&start_id),
                escape_mermaid_label(&label),
                to_mermaid_id(&end_id)
            )
        };
        if seen_edges.insert(edge.clone()) {
            lines.push(format!("    {edge}"));
        }
    }

    lines.push("```".to_owned());
    lines.join("\n")
}

pub fn build_whiteboard_json_payload(board_token: &str, nodes: &[Value]) -> Value {
    json!({
        "board_token": board_token,
        "node_count": nodes.len(),
        "classification": classify_whiteboard(nodes),
        "nodes": nodes,
    })
}

pub async fn render_whiteboard(
    client: &FeishuClient,
    board_token: &str,
    image_dir: Option<&Path>,
    compact_sidecar: bool,
) -> Result<String, ApiError> {
    let nodes = get_whiteboard_nodes(client, board_token).await?;
    let wb_type = classify_whiteboard(&nodes);
    let mut parts = vec![format!(
        "<!-- whiteboard: {board_token} type={wb_type} nodes={} -->",
        nodes.len()
    )];

    if wb_type == "mind_map" {
        let outline = render_mind_map_outline(&nodes);
        if !outline.is_empty() {
            parts.push(outline);
        }
    } else if wb_type == "flowchart" {
        let flow = render_flowchart_mermaid(&nodes);
        if !flow.is_empty() {
            parts.push(flow);
        }
    }

    let payload = build_whiteboard_json_payload(board_token, &nodes);
    let doc_dir = image_dir.and_then(Path::parent);
    if compact_sidecar {
        if let Some(dir) = doc_dir {
            match write_whiteboard_sidecar_and_summarize(board_token, &payload, dir) {
                Ok(summary_lines) => {
                    parts.push(summary_lines.join("\n"));
                }
                Err(_) => {
                    let pretty =
                        serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into());
                    parts.push(format!(
                        "<details>\n<summary>Whiteboard JSON</summary>\n\n```json\n{pretty}\n```\n</details>"
                    ));
                }
            }
        } else {
            let pretty = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into());
            parts.push(format!(
                "<details>\n<summary>Whiteboard JSON</summary>\n\n```json\n{pretty}\n```\n</details>"
            ));
        }
    } else {
        let pretty = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into());
        parts.push(format!(
            "<details>\n<summary>Whiteboard JSON</summary>\n\n```json\n{pretty}\n```\n</details>"
        ));
    }

    if let Some(dir) = image_dir {
        if let Some(rel) = download_whiteboard_image(client, board_token, dir).await? {
            parts.push(format!("![whiteboard]({rel})"));
        }
    }

    Ok(parts.join("\n\n"))
}
