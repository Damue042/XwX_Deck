//! Lossless, idempotent post-processing for exported Feishu Markdown:
//! 1. Compact sparse Feishu direct-read spreadsheet tables in place.
//! 2. Externalize inline Whiteboard JSON to atomic SHA-256 sidecars and replace with concise node/edge summaries.
use super::parsing::column_letter;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const SHEET_MARKER: &str = "通过飞书表格读取接口直接生成";

static WHITEBOARD_DETAILS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ms)^(?P<indent>[ \t>]*)<details>[ \t]*\r?\n[ \t>]*<summary>Whiteboard JSON</summary>[ \t]*\r?\n(?:[ \t>]*\r?\n)*[ \t>]*```json[ \t]*\r?\n(?P<payload>.*?)^[ \t>]*```[ \t]*\r?\n[ \t>]*</details>[ \t]*(?:\r?\n|$)",
    )
    .expect("whiteboard details regex")
});
static WHITEBOARD_MARKER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<!-- whiteboard: (?P<token>[^\s]+)[^\r\n]*-->").expect("whiteboard marker regex")
});

static MD_ESCAPE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([\\`*_{}\[\]()#!|~])").expect("md escape regex"));
static SAFE_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^A-Za-z0-9_-]").expect("safe token regex"));

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionStats {
    pub files_scanned: usize,
    pub tables_compacted: usize,
    pub whiteboards_compacted: usize,
    pub chars_before: usize,
    pub chars_after: usize,
    pub errors: Vec<String>,
}

fn split_cells(line: &str) -> Option<Vec<String>> {
    let text = line.trim();
    if !text.starts_with('|') || !text.ends_with('|') || text.len() < 2 {
        return None;
    }
    let inner = &text[1..text.len() - 1];
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut backslashes = 0usize;
    for ch in inner.chars() {
        if ch == '|' && backslashes.is_multiple_of(2) {
            cells.push(current.trim().to_owned());
            current.clear();
        } else {
            current.push(ch);
        }
        if ch == '\\' {
            backslashes += 1;
        } else {
            backslashes = 0;
        }
    }
    cells.push(current.trim().to_owned());
    Some(cells)
}

fn is_separator_row(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells
            .iter()
            .all(|cell| cell.contains('-') && cell.chars().all(|c| matches!(c, '-' | ':' | ' ')))
}

fn compact_table_lines(table: &[&str]) -> Option<Vec<String>> {
    let mut rows = Vec::with_capacity(table.len());
    for line in table {
        rows.push(split_cells(line)?);
    }
    let data: Vec<Vec<String>> = rows.into_iter().filter(|r| !is_separator_row(r)).collect();
    let max_cols = data.iter().map(Vec::len).max().unwrap_or(0);
    if data.len() < 10 || max_cols < 8 {
        return None;
    }
    let empty_rows = data
        .iter()
        .filter(|r| r.iter().all(|c| c.is_empty()))
        .count();
    let occupied: usize = data
        .iter()
        .map(|r| r.iter().filter(|c| !c.is_empty()).count())
        .sum();
    let slots: usize = data.iter().map(Vec::len).sum();
    if empty_rows * 2 < data.len() && occupied * 5 > slots {
        return None;
    }

    let mut out = vec![
        "> 紧凑表格：R 为原表行号，A/B/... 为原列；仅省略空行和空单元格。".to_owned(),
        String::new(),
    ];
    for (row_idx, row) in data.iter().enumerate() {
        let entries: Vec<String> = row
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.is_empty())
            .map(|(col_idx, c)| format!("{}: {c}", column_letter(col_idx + 1)))
            .collect();
        if !entries.is_empty() {
            out.push(format!("- R{} {}", row_idx + 1, entries.join("；")));
        }
    }
    Some(out)
}

pub fn compact_sheet_text(text: &str) -> (String, usize) {
    if !text.contains(SHEET_MARKER) {
        return (text.to_owned(), 0);
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::with_capacity(text.len());
    let mut count = 0usize;
    let mut i = 0usize;

    while i < lines.len() {
        if !lines[i].trim_start().starts_with('|') {
            out.push_str(lines[i]);
            i += 1;
            continue;
        }
        let mut end = i;
        while end < lines.len() && lines[end].trim_start().starts_with('|') {
            end += 1;
        }
        let stripped: Vec<&str> = lines[i..end]
            .iter()
            .map(|l| l.trim_end_matches(['\r', '\n']))
            .collect();
        if let Some(compacted) = compact_table_lines(&stripped) {
            count += 1;
            out.push_str(&compacted.join(newline));
            out.push_str(newline);
        } else {
            for line in &lines[i..end] {
                out.push_str(line);
            }
        }
        i = end;
    }

    (out, count)
}

fn collect_text_values(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if k == "text" {
                    if let Some(s) = v.as_str() {
                        if !s.trim().is_empty() {
                            out.push(s.to_owned());
                        }
                    }
                }
                if v.is_object() || v.is_array() {
                    collect_text_values(v, out);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_text_values(item, out);
            }
        }
        _ => {}
    }
}

fn escape_inline_literal(value: &str) -> String {
    let html_esc = value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let md_esc = MD_ESCAPE_RE.replace_all(&html_esc, r"\$1");
    md_esc
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "<br>")
}

fn connector_endpoint(connector: &Value, side: &str) -> Option<String> {
    connector[side]["attached_object"]["id"]
        .as_str()
        .or_else(|| connector[format!("{side}_object")]["id"].as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn connector_arrow(connector: &Value) -> &'static str {
    let start = connector["start"]["arrow_style"].as_str().unwrap_or("");
    let end = connector["end"]["arrow_style"].as_str().unwrap_or("");
    let is_head = |s: &str| {
        matches!(
            s,
            "arrow" | "line_arrow" | "triangle_arrow" | "triangle" | "filled_triangle"
        )
    };
    if is_head(start) && is_head(end) {
        "↔"
    } else if is_head(start) && end == "none" {
        "←"
    } else if is_head(end) && start == "none" {
        "→"
    } else if start == "none" && end == "none" {
        "—"
    } else {
        "—（方向未解析，见原始数据）—"
    }
}

pub fn write_whiteboard_sidecar_and_summarize(
    board_token: &str,
    board: &Value,
    doc_dir: &Path,
) -> Result<Vec<String>, String> {
    let pretty = serde_json::to_string_pretty(board)
        .map(|s| format!("{s}\n"))
        .map_err(|e| format!("白板 {board_token} 序列化失败：{e}"))?;
    let data = pretty.into_bytes();
    let hash = Sha256::digest(&data);
    let digest: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
    let safe_tok: String = SAFE_TOKEN_RE
        .replace_all(board_token, "_")
        .chars()
        .take(80)
        .collect();
    let relative = format!("whiteboards/{safe_tok}.{digest}.json");
    let dest = doc_dir.join(&relative);
    let summary_lines = summarize_whiteboard(board, &relative)?;
    if !dest.exists() {
        atomic_write(&dest, &data)?;
    }
    Ok(summary_lines)
}

fn summarize_whiteboard(board: &Value, raw_link: &str) -> Result<Vec<String>, String> {
    let nodes = board["nodes"]
        .as_array()
        .ok_or("whiteboard nodes must be a list of objects")?;
    let mut by_id: HashMap<String, &Value> = HashMap::with_capacity(nodes.len());
    let mut ordered_ids: Vec<String> = Vec::with_capacity(nodes.len());
    for node in nodes {
        if !node.is_object() {
            return Err("whiteboard node must be an object".into());
        }
        let id = node["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("whiteboard node ID is missing")?
            .to_owned();
        if by_id.insert(id.clone(), node).is_some() {
            return Err(format!("duplicate whiteboard node ID: {id}"));
        }
        ordered_ids.push(id);
    }

    let edges: Vec<&Value> = nodes
        .iter()
        .filter(|n| n["type"].as_str() == Some("connector"))
        .collect();
    let mut referenced = HashSet::new();
    for edge in &edges {
        let conn = &edge["connector"];
        for side in ["start", "end"] {
            if let Some(id) = connector_endpoint(conn, side) {
                referenced.insert(id);
            }
        }
    }
    let image_nodes = nodes
        .iter()
        .filter(|n| n["type"].as_str() == Some("image"))
        .count();

    let mut lines = vec![
        format!(
            "**白板内容：{} 个元素，{} 条连线**",
            nodes.len(),
            edges.len()
        ),
        String::new(),
    ];
    if image_nodes > 0 {
        lines.push(format!(
            "> 含 {image_nodes} 个图片节点；以下仅提取结构化文字和显式连线，图片内文字及空间布局请结合白板图查看。"
        ));
        lines.push(String::new());
    }
    lines.push("节点与文字：".to_owned());
    lines.push(String::new());

    let mut omitted = 0usize;
    for id in &ordered_ids {
        let node = by_id[id];
        let kind = node["type"].as_str().unwrap_or("unknown");
        if kind == "connector" {
            continue;
        }
        let mut texts = Vec::new();
        collect_text_values(node, &mut texts);
        if texts.is_empty() && !referenced.contains(id) && kind == "composite_shape" {
            omitted += 1;
            continue;
        }
        let joined = texts
            .iter()
            .map(|t| escape_inline_literal(t))
            .collect::<Vec<_>>()
            .join(" / ");
        let label = if kind == "image" {
            if joined.is_empty() {
                "图片节点（内容见白板图）".to_owned()
            } else {
                format!("图片节点（内容见白板图）；{joined}")
            }
        } else if joined.is_empty() {
            format!(
                "无文字节点（{}，位置与外观见白板图）",
                escape_inline_literal(kind)
            )
        } else {
            joined
        };
        lines.push(format!("- {}：{label}", escape_inline_literal(id)));
    }

    if !edges.is_empty() {
        lines.push(String::new());
        lines.push("连线（保留原始端点，不推断相邻图形关系）：".to_owned());
        lines.push(String::new());
        for edge in &edges {
            let conn = &edge["connector"];
            let fmt_end = |side: &str, name: &str| -> String {
                match connector_endpoint(conn, side) {
                    Some(id) => {
                        let mut label = escape_inline_literal(&id);
                        if !by_id.contains_key(&id) {
                            label.push_str("（节点缺失）");
                        }
                        label
                    }
                    None => format!("未绑定{name}"),
                }
            };
            let start_lbl = fmt_end("start", "起点");
            let end_lbl = fmt_end("end", "终点");
            let mut cap_texts = Vec::new();
            collect_text_values(edge, &mut cap_texts);
            let caption = cap_texts
                .iter()
                .map(|t| escape_inline_literal(t))
                .collect::<Vec<_>>()
                .join(" / ");
            let line = if caption.is_empty() {
                format!("- {start_lbl} {} {end_lbl}", connector_arrow(conn))
            } else {
                format!(
                    "- {start_lbl} {} {end_lbl}：{caption}",
                    connector_arrow(conn)
                )
            };
            lines.push(line);
        }
    }

    if omitted > 0 {
        lines.push(String::new());
        lines.push(format!(
            "> {omitted} 个无文字且未被连线引用的图形仅保存在原始数据中。"
        ));
    }
    lines.push(String::new());
    lines.push(format!(
        "[白板完整数据（含坐标、样式及图片标识）]({raw_link})"
    ));
    Ok(lines)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("无效路径")?;
    fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    let mut tmp =
        tempfile::NamedTempFile::new_in(parent).map_err(|e| format!("创建临时文件失败：{e}"))?;
    tmp.write_all(bytes)
        .map_err(|e| format!("写入文件失败：{e}"))?;
    tmp.as_file()
        .sync_all()
        .map_err(|e| format!("同步文件失败：{e}"))?;
    tmp.persist(path)
        .map_err(|e| format!("替换文件失败：{}", e.error))?;
    Ok(())
}

fn strip_quote_prefix(payload: &str, indent: &str) -> String {
    if !indent.contains('>') {
        return payload.to_owned();
    }
    payload
        .lines()
        .map(|line| {
            let trimmed = line.trim_start_matches([' ', '\t']);
            if let Some(rest) = trimmed.strip_prefix("> ") {
                rest
            } else if let Some(rest) = trimmed.strip_prefix('>') {
                rest
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn compact_whiteboard_file(path: &Path) -> Result<(usize, usize, usize, Vec<String>), String> {
    let raw_bytes = fs::read(path).map_err(|e| format!("读取文件失败：{e}"))?;
    let has_bom = raw_bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
    let text =
        String::from_utf8_lossy(if has_bom { &raw_bytes[3..] } else { &raw_bytes }).into_owned();
    if !text.contains("<summary>Whiteboard JSON</summary>") {
        let len = text.chars().count();
        return Ok((0, len, len, vec![]));
    }

    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let parent_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut sidecars: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut errors = Vec::new();
    let mut count = 0usize;

    // Replace ONLY `<details><summary>Whiteboard JSON</summary>...</details>` so both the
    // preceding `<!-- whiteboard: ... -->` comment and any readable prefix (`**Mind Map**` tree
    // list or `**Flowchart**` Mermaid block) are preserved verbatim!
    let mut updated = String::with_capacity(text.len());
    let mut cursor = 0usize;

    for caps in WHITEBOARD_DETAILS_RE.captures_iter(&text) {
        let full_match = caps.get(0).expect("full match");
        let start = full_match.start();
        let end = full_match.end();
        updated.push_str(&text[cursor..start]);

        let full = full_match.as_str();
        let indent = &caps["indent"];
        let raw_payload = &caps["payload"];
        let payload = strip_quote_prefix(raw_payload, indent);
        let trailing_nl = if full.ends_with("\r\n") {
            "\r\n"
        } else if full.ends_with('\n') {
            "\n"
        } else {
            ""
        };

        // Find the nearest preceding `<!-- whiteboard: <token> ... -->` marker since the last block.
        let preceding_slice = &text[cursor..start];
        let marker_token = WHITEBOARD_MARKER_RE
            .captures_iter(preceding_slice)
            .last()
            .and_then(|c| c.name("token").map(|m| m.as_str().to_owned()));

        let board: Value = match serde_json::from_str(&payload) {
            Ok(v) => v,
            Err(e) => {
                let tok = marker_token.as_deref().unwrap_or("unknown");
                errors.push(format!("白板 {tok} JSON 解析失败：{e}"));
                updated.push_str(full);
                cursor = end;
                continue;
            }
        };

        let board_token = match board["board_token"].as_str().filter(|s| !s.is_empty()) {
            Some(t) => t.to_owned(),
            None => match marker_token.clone() {
                Some(t) => t,
                None => {
                    errors.push("白板 JSON 缺少 board_token".to_owned());
                    updated.push_str(full);
                    cursor = end;
                    continue;
                }
            },
        };
        if let Some(expected) = &marker_token {
            if expected != &board_token {
                errors.push(format!("白板 {expected} 的 board_token 不匹配"));
                updated.push_str(full);
                cursor = end;
                continue;
            }
        }

        let pretty = match serde_json::to_string_pretty(&board) {
            Ok(s) => format!("{s}\n"),
            Err(e) => {
                errors.push(format!("白板 {board_token} 序列化失败：{e}"));
                updated.push_str(full);
                cursor = end;
                continue;
            }
        };
        let data = pretty.into_bytes();
        let hash = Sha256::digest(&data);
        let digest: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
        let safe_tok: String = SAFE_TOKEN_RE
            .replace_all(&board_token, "_")
            .chars()
            .take(80)
            .collect();
        let relative = format!("whiteboards/{safe_tok}.{digest}.json");
        let dest = parent_dir.join(&relative);

        let summary_lines = match summarize_whiteboard(&board, &relative) {
            Ok(l) => l,
            Err(e) => {
                errors.push(format!("白板 {board_token} 摘要失败：{e}"));
                updated.push_str(full);
                cursor = end;
                continue;
            }
        };
        if dest.exists() {
            if let Ok(existing) = fs::read(&dest) {
                if existing != data {
                    errors.push(format!("已存在的白板外置文件不一致：{relative}"));
                    updated.push_str(full);
                    cursor = end;
                    continue;
                }
            }
        }
        sidecars.push((dest, data));
        count += 1;

        let empty_indent = indent.trim_end();
        let joined = summary_lines
            .into_iter()
            .map(|line| {
                if line.is_empty() {
                    empty_indent.to_owned()
                } else {
                    format!("{indent}{line}")
                }
            })
            .collect::<Vec<_>>()
            .join(newline);
        updated.push_str(&joined);
        updated.push_str(trailing_nl);
        cursor = end;
    }
    updated.push_str(&text[cursor..]);

    let chars_before = text.chars().count();
    let chars_after = updated.chars().count();

    if count > 0 {
        // Store lossless sidecar JSONs FIRST before modifying Markdown!
        for (dest, data) in &sidecars {
            if !dest.exists() {
                atomic_write(dest, data)?;
            }
        }
        let mut out_bytes = Vec::with_capacity(updated.len() + 3);
        if has_bom {
            out_bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        }
        out_bytes.extend_from_slice(updated.as_bytes());
        atomic_write(path, &out_bytes)?;
    }

    Ok((count, chars_before, chars_after, errors))
}

pub fn compact_directory(
    root: &Path,
    compact_sheet: bool,
    compact_whiteboard: bool,
) -> Result<CompactionStats, String> {
    let mut stats = CompactionStats::default();
    if !compact_sheet && !compact_whiteboard {
        return Ok(stats);
    }
    let mut md_files = Vec::new();
    collect_md_files(root, &mut md_files);
    md_files.sort();

    for path in md_files {
        stats.files_scanned += 1;
        let orig_text = match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) => {
                stats
                    .errors
                    .push(format!("读取 {} 失败：{e}", path.display()));
                continue;
            }
        };
        let initial_chars = orig_text.chars().count();
        stats.chars_before += initial_chars;

        let mut current_chars = initial_chars;

        if compact_sheet {
            let (updated, tables) = compact_sheet_text(&orig_text);
            if tables > 0 {
                if let Err(e) = atomic_write(&path, updated.as_bytes()) {
                    stats
                        .errors
                        .push(format!("紧凑化表格 {} 失败：{e}", path.display()));
                } else {
                    stats.tables_compacted += tables;
                    current_chars = updated.chars().count();
                }
            }
        }

        if compact_whiteboard {
            match compact_whiteboard_file(&path) {
                Ok((wb_count, _, after_chars, errs)) => {
                    stats.whiteboards_compacted += wb_count;
                    if wb_count > 0 {
                        current_chars = after_chars;
                    }
                    stats.errors.extend(errs);
                }
                Err(e) => stats
                    .errors
                    .push(format!("紧凑化白板 {} 失败：{e}", path.display())),
            }
        }

        stats.chars_after += current_chars;
    }

    Ok(stats)
}

pub fn collect_md_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if dir.is_file() {
        if dir
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        {
            out.push(dir.to_path_buf());
        }
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let name = entry.file_name();
            if name == "images" || name == "whiteboards" || name == "assets" || name == "files" {
                continue;
            }
            collect_md_files(&p, out);
        } else if p
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        {
            out.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compacts_sparse_feishu_sheet_and_is_idempotent() {
        let mut lines = vec![
            "# 测试表".to_owned(),
            String::new(),
            "> 通过飞书表格读取接口直接生成；测试".to_owned(),
            String::new(),
            "| A | B | C | D | E | F | G | H |".to_owned(),
            "| --- | --- | --- | --- | --- | --- | --- | --- |".to_owned(),
        ];
        for i in 0..12 {
            if i % 3 == 0 {
                lines.push(format!("| 行{i} |  |  |  |  | 说明{i} |  |  |"));
            } else {
                lines.push("|  |  |  |  |  |  |  |  |".to_owned());
            }
        }
        let doc = format!("{}\n", lines.join("\n"));
        let (first, count1) = compact_sheet_text(&doc);
        assert_eq!(count1, 1);
        assert!(first.contains("- R2 A: 行0；F: 说明0"));
        let (second, count2) = compact_sheet_text(&first);
        assert_eq!(count2, 0);
        assert_eq!(second, first);
    }

    #[test]
    fn compacts_whiteboard_json_to_sidecar_losslessly() {
        let tmp = tempfile::tempdir().unwrap();
        let md = tmp.path().join("doc.md");
        let content = r#"# 测试

<!-- whiteboard: wb_tok_1 type=unknown nodes=3 -->

<details>
<summary>Whiteboard JSON</summary>

```json
{
  "board_token": "wb_tok_1",
  "node_count": 3,
  "classification": "unknown",
  "nodes": [
    {"id": "n1", "type": "shape", "text": {"text": "开始"}},
    {"id": "n2", "type": "shape", "text": {"text": "结束"}},
    {"id": "e1", "type": "connector", "connector": {"start": {"attached_object": {"id": "n1"}, "arrow_style": "none"}, "end": {"attached_object": {"id": "n2"}, "arrow_style": "arrow"}}, "text": {"text": "点击"}}
  ]
}
```
</details>

![whiteboard](images/wb_tok_1.png)
"#;
        fs::write(&md, content).unwrap();
        let (count, before, after, errors) = compact_whiteboard_file(&md).unwrap();
        assert_eq!(count, 1);
        assert!(errors.is_empty());
        assert!(after < before);
        let updated = fs::read_to_string(&md).unwrap();
        assert!(updated.contains("**白板内容：3 个元素，1 条连线**"));
        assert!(updated.contains("- n1 → n2：点击"));
        assert!(updated.contains("![whiteboard](images/wb_tok_1.png)"));
        assert!(tmp.path().join("whiteboards").exists());
        // Idempotent second run
        let (count2, _, _, _) = compact_whiteboard_file(&md).unwrap();
        assert_eq!(count2, 0);
    }

    #[test]
    fn compacts_whiteboards_preserving_mind_map_flowchart_prefixes_and_callouts() {
        let tmp = tempfile::tempdir().unwrap();
        let md = tmp.path().join("prefixed.md");
        let content = r#"# 前置白板测试

<!-- whiteboard: wb_mm type=mind_map nodes=2 -->

**Mind Map**
- 根节点
    - 分支节点

<details>
<summary>Whiteboard JSON</summary>

```json
{
  "board_token": "wb_mm",
  "nodes": [
    {"id": "m1", "type": "mind_map", "text": {"text": "根节点"}},
    {"id": "m2", "type": "mind_map_node", "text": {"text": "分支节点"}}
  ]
}
```
</details>

> <!-- whiteboard: wb_flow type=flowchart nodes=2 -->
>
> **Flowchart**
> ```mermaid
> flowchart TD
>     f1["开始"]
>     f2["结束"]
> ```
>
> <details>
> <summary>Whiteboard JSON</summary>
>
> ```json
> {
>   "board_token": "wb_flow",
>   "nodes": [
>     {"id": "f1", "type": "shape", "text": {"text": "开始"}},
>     {"id": "f2", "type": "shape", "text": {"text": "结束"}}
>   ]
> }
> ```
> </details>
"#;
        fs::write(&md, content).unwrap();
        let (count, _, _, errors) = compact_whiteboard_file(&md).unwrap();
        assert_eq!(count, 2, "errors: {errors:?}");
        assert!(errors.is_empty());
        let updated = fs::read_to_string(&md).unwrap();
        assert!(updated.contains("**Mind Map**\n- 根节点\n    - 分支节点"));
        assert!(updated.contains("> **Flowchart**\n> ```mermaid"));
        assert!(!updated.contains("<summary>Whiteboard JSON</summary>"));
        assert!(updated.contains("whiteboards/wb_mm."));
        assert!(updated.contains("whiteboards/wb_flow."));
    }
}
