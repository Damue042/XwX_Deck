//! Best-in-class Feishu DocX block tree -> Markdown renderer.
//! Combines official Feishu CodeLanguage enum (1..75), true merge-cell detection
//! (clean GFM tables when no real span > 1, HTML only when merged), full block_type 1..50+,
//! URL-decoded links, clean inline emphasis boundaries, and bounded concurrent image downloads.
use super::api::{ApiError, FeishuClient};
use super::bitable::render_embedded_bitable_markdown;
use super::board::render_whiteboard;
use super::parsing::{
    decode_feishu_url, encode_markdown_link_destination, escape_markdown_link_label,
    guess_extension_from_content_type, sanitize_filename,
};
use super::sheet::render_embedded_sheet_markdown;
use futures_util::stream::{self, StreamExt};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const MAX_CONCURRENT_IMAGE_DOWNLOADS: usize = 4;

struct DocMediaCollector {
    image_tokens: Vec<String>,
    file_tokens: Vec<(String, String)>,
    prefer_preview: Arc<AtomicBool>,
}

impl DocMediaCollector {
    fn new() -> Self {
        Self {
            image_tokens: Vec::new(),
            file_tokens: Vec::new(),
            prefer_preview: Arc::new(AtomicBool::new(false)),
        }
    }

    fn add_image(&mut self, token: &str) {
        if !token.is_empty() && !self.image_tokens.iter().any(|t| t == token) {
            self.image_tokens.push(token.to_owned());
        }
    }

    fn add_file(&mut self, token: &str, name: &str) {
        if !token.is_empty() && !self.file_tokens.iter().any(|(t, _)| t == token) {
            self.file_tokens.push((token.to_owned(), name.to_owned()));
        }
    }
}

#[derive(Default)]
pub struct DocxRenderState {
    pub document_cache: HashMap<String, DocumentContext>,
    pub active_blocks: HashSet<(String, String)>,
    pub user_name_cache: HashMap<String, Option<String>>,
    pub host: String,
    pub compact_whiteboard: bool,
    pub whiteboards_compacted: usize,
}

pub struct DocumentContext {
    pub title: String,
    pub block_map: HashMap<String, Value>,
    pub root_block_id: Option<String>,
    pub user_name_map: HashMap<String, String>,
}

pub struct DocxExportResult {
    pub markdown: String,
    pub downloaded_images: usize,
}

/// Official Feishu DocX `CodeLanguage` integer enum -> Markdown fenced language identifier.
pub fn code_language_from_id(id: i64) -> &'static str {
    match id {
        1 => "", // PlainText
        2 => "abap",
        3 => "ada",
        4 => "apache",
        5 => "apex",
        6 => "asm",
        7 => "bash",
        8 => "csharp",
        9 => "cpp",
        10 => "c",
        11 => "cobol",
        12 => "css",
        13 => "coffeescript",
        14 => "d",
        15 => "dart",
        16 => "delphi",
        17 => "django",
        18 => "dockerfile",
        19 => "erlang",
        20 => "fortran",
        21 => "foxpro",
        22 => "go",
        23 => "groovy",
        24 => "html",
        25 => "handlebars",
        26 => "http",
        27 => "haskell",
        28 => "json",
        29 => "java",
        30 => "javascript",
        31 => "julia",
        32 => "kotlin",
        33 => "latex",
        34 => "lisp",
        35 => "logo",
        36 => "lua",
        37 => "makefile",
        38 => "markdown",
        39 => "matlab",
        40 => "nginx",
        41 => "objc",
        42 => "openedge",
        43 => "php",
        44 => "perl",
        45 => "postscript",
        46 => "powershell",
        47 => "prolog",
        48 => "protobuf",
        49 => "python",
        50 => "r",
        51 => "rpg",
        52 => "ruby",
        53 => "rust",
        54 => "sas",
        55 => "scss",
        56 => "sql",
        57 => "scala",
        58 => "scheme",
        59 => "scratch",
        60 => "shell",
        61 => "swift",
        62 => "thrift",
        63 => "typescript",
        64 => "vbscript",
        65 => "vb",
        66 => "xml",
        67 => "yaml",
        68 => "cmake",
        69 => "diff",
        70 => "gherkin",
        71 => "graphql",
        72 => "glsl",
        73 => "properties",
        74 => "solidity",
        75 => "toml",
        _ => "",
    }
}

fn resolve_code_language(style: &Value, code_text: &str) -> String {
    let lang_val = &style["language"];
    if let Some(id) = lang_val.as_i64() {
        let mapped = code_language_from_id(id);
        if !mapped.is_empty() {
            return mapped.to_owned();
        }
        if id == 1 {
            return detect_code_language_heuristic(code_text).to_owned();
        }
    } else if let Some(s) = lang_val.as_str() {
        let trimmed = s.trim();
        if let Ok(id) = trimmed.parse::<i64>() {
            let mapped = code_language_from_id(id);
            if !mapped.is_empty() {
                return mapped.to_owned();
            }
            if id == 1 {
                return detect_code_language_heuristic(code_text).to_owned();
            }
        } else if !trimmed.is_empty() {
            return trimmed.to_ascii_lowercase();
        }
    }
    String::new()
}

fn detect_code_language_heuristic(code: &str) -> &'static str {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return "";
    }
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<Value>(trimmed).is_ok()
    {
        return "json";
    }
    if trimmed.starts_with("<?xml") {
        return "xml";
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("local function ") || lower.contains("function ") && lower.contains("end") {
        return "lua";
    }
    if lower.contains("using ") && lower.contains("namespace ")
        || lower.contains("public class ")
        || lower.contains("private void ")
    {
        return "csharp";
    }
    if lower.contains("def ") && (lower.contains("self") || lower.contains("import ")) {
        return "python";
    }
    if trimmed.starts_with("#!/bin/") || trimmed.starts_with("#!/usr/bin/env bash") {
        return "bash";
    }
    ""
}

fn render_text_run(run: &Value) -> String {
    let content = run["content"].as_str().unwrap_or("");
    if content.is_empty() {
        return String::new();
    }
    let style = &run["text_element_style"];
    if style.is_null() {
        return content.to_owned();
    }

    let inline_code = style["inline_code"].as_bool().unwrap_or(false);
    let bold = style["bold"].as_bool().unwrap_or(false);
    let italic = style["italic"].as_bool().unwrap_or(false);
    let strike = style["strikethrough"].as_bool().unwrap_or(false);
    let underline = style["underline"].as_bool().unwrap_or(false);
    let link_url = style["link"]["url"]
        .as_str()
        .map(decode_feishu_url)
        .filter(|s| !s.is_empty());

    let mut rendered = if inline_code {
        // Choose a backtick fence longer than any backtick run inside the content.
        let mut max_ticks = 0usize;
        let mut cur = 0usize;
        for ch in content.chars() {
            if ch == '`' {
                cur += 1;
                max_ticks = max_ticks.max(cur);
            } else {
                cur = 0;
            }
        }
        let fence = "`".repeat(max_ticks + 1);
        if content.starts_with('`') || content.ends_with('`') {
            format!("{fence} {content} {fence}")
        } else {
            format!("{fence}{content}{fence}")
        }
    } else if bold || italic || strike || underline {
        // Keep leading/trailing whitespace outside emphasis delimiters so CommonMark parses them properly!
        let lead_len = content.len() - content.trim_start().len();
        let trail_start = content.trim_end().len();
        if lead_len >= trail_start {
            content.to_owned()
        } else {
            let lead = &content[..lead_len];
            let core = &content[lead_len..trail_start];
            let trail = &content[trail_start..];
            let mut inner = core.to_owned();
            if bold {
                inner = format!("**{inner}**");
            }
            if italic {
                inner = format!("*{inner}*");
            }
            if strike {
                inner = format!("~~{inner}~~");
            }
            if underline {
                inner = format!("<u>{inner}</u>");
            }
            format!("{lead}{inner}{trail}")
        }
    } else {
        content.to_owned()
    };

    if let Some(url) = link_url {
        rendered = format!("[{}]({url})", escape_markdown_link_label(&rendered));
    }
    rendered
}

fn render_text_element(element: &Value, user_name_map: &HashMap<String, String>) -> String {
    if !element["text_run"].is_null() {
        return render_text_run(&element["text_run"]);
    }
    if !element["mention_user"].is_null() {
        let mu = &element["mention_user"];
        let user_id = mu["user_id"].as_str().unwrap_or("");
        let name = mu["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| user_name_map.get(user_id).map(String::as_str))
            .unwrap_or(user_id);
        return if name.is_empty() {
            "@".to_owned()
        } else {
            format!("@{name}")
        };
    }
    if !element["mention_doc"].is_null() {
        let md = &element["mention_doc"];
        let title = md["title"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| md["token"].as_str().filter(|s| !s.is_empty()))
            .or_else(|| md["document_id"].as_str().filter(|s| !s.is_empty()))
            .unwrap_or("");
        let url = md["url"]
            .as_str()
            .map(decode_feishu_url)
            .filter(|s| !s.is_empty());
        return match (title.is_empty(), url) {
            (false, Some(u)) => format!("[{}]({u})", escape_markdown_link_label(title)),
            (false, None) => title.to_owned(),
            (true, Some(u)) => u,
            (true, None) => String::new(),
        };
    }
    if !element["equation"].is_null() {
        let content = element["equation"]["content"].as_str().unwrap_or("").trim();
        if content.is_empty() {
            return String::new();
        }
        let inline = element["equation"]["inline"].as_bool().unwrap_or(true);
        return if inline {
            format!("${content}$")
        } else {
            format!("$$\n{content}\n$$")
        };
    }
    if !element["reminder"].is_null() {
        if let Some(ts) = element["reminder"]["expire_time"].as_str() {
            return format!("(提醒: {ts})");
        }
    }
    if !element["file"].is_null() {
        let name = element["file"]["name"]
            .as_str()
            .or_else(|| element["file"]["file_token"].as_str())
            .unwrap_or("附件");
        return format!("[附件: {name}]");
    }
    String::new()
}

fn render_text_body(body: &Value, user_name_map: &HashMap<String, String>) -> String {
    let Some(elements) = body["elements"].as_array() else {
        return String::new();
    };
    let mut out = String::new();
    for el in elements {
        out.push_str(&render_text_element(el, user_name_map));
    }
    out
}

fn prefix_lines(text: &str, prefix: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let trimmed_prefix = prefix.trim_end();
    text.lines()
        .map(|line| {
            if line.is_empty() {
                trimmed_prefix.to_owned()
            } else {
                format!("{prefix}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn collect_mention_user_ids(block_map: &HashMap<String, Value>) -> HashSet<String> {
    let mut ids = HashSet::new();
    let keys = [
        "page",
        "text",
        "heading1",
        "heading2",
        "heading3",
        "heading4",
        "heading5",
        "heading6",
        "heading7",
        "heading8",
        "heading9",
        "bullet",
        "ordered",
        "code",
        "quote",
        "todo",
        "callout",
        "source_synced",
    ];
    for block in block_map.values() {
        for key in keys {
            if let Some(elements) = block[key]["elements"].as_array() {
                for el in elements {
                    if let Some(mu) = el.get("mention_user") {
                        let has_name = mu["name"].as_str().is_some_and(|s| !s.is_empty());
                        if !has_name {
                            if let Some(uid) = mu["user_id"].as_str().filter(|s| !s.is_empty()) {
                                ids.insert(uid.to_owned());
                            }
                        }
                    }
                }
            }
        }
    }
    ids
}

async fn resolve_user_names(
    client: &FeishuClient,
    user_ids: HashSet<String>,
    cache: &mut HashMap<String, Option<String>>,
) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for uid in user_ids {
        if let Some(cached) = cache.get(&uid) {
            if let Some(name) = cached {
                map.insert(uid, name.clone());
            }
            continue;
        }
        if client.cancel_token().is_cancelled() {
            break;
        }
        let fetched = client
            .get_json(
                &format!("contact/v3/users/{uid}"),
                &[("user_id_type", "open_id".to_owned())],
            )
            .await
            .ok()
            .and_then(|d| {
                d["user"]["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            });
        cache.insert(uid.clone(), fetched.clone());
        if let Some(name) = fetched {
            map.insert(uid, name);
        }
    }
    map
}

fn find_root_block_id(block_map: &HashMap<String, Value>) -> Option<String> {
    if block_map.is_empty() {
        return None;
    }
    let mut candidates: Vec<(&String, &Value)> = block_map
        .iter()
        .filter(|(_, b)| {
            let pid = b["parent_id"].as_str().unwrap_or("");
            pid.is_empty() || !block_map.contains_key(pid)
        })
        .collect();
    if candidates.is_empty() {
        return block_map.keys().next().cloned();
    }
    candidates.sort_by_key(|(id, b)| {
        (
            if b["block_type"].as_i64() == Some(1) {
                0
            } else {
                1
            },
            (*id).clone(),
        )
    });
    Some(candidates[0].0.clone())
}

async fn get_document_context(
    client: &FeishuClient,
    document_id: &str,
    state: &mut DocxRenderState,
) -> Result<(), ApiError> {
    if state.document_cache.contains_key(document_id) {
        return Ok(());
    }
    let doc_data = client
        .get_json(&format!("docx/v1/documents/{document_id}"), &[])
        .await?;
    let title = doc_data["document"]["title"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    let blocks = client
        .fetch_all_pages(
            &format!("docx/v1/documents/{document_id}/blocks"),
            &[],
            500,
            |_, _, _| {},
        )
        .await?;

    let mut block_map = HashMap::with_capacity(blocks.len());
    for b in blocks {
        if let Some(id) = b["block_id"].as_str().filter(|s| !s.is_empty()) {
            block_map.insert(id.to_owned(), b);
        }
    }
    let root_block_id = find_root_block_id(&block_map);
    let user_ids = collect_mention_user_ids(&block_map);
    let user_name_map = resolve_user_names(client, user_ids, &mut state.user_name_cache).await;

    state.document_cache.insert(
        document_id.to_owned(),
        DocumentContext {
            title,
            block_map,
            root_block_id,
            user_name_map,
        },
    );
    Ok(())
}

/// Consecutive ordered list numbering (resets when separated by non-ordered siblings).
fn ordered_list_sequence(block: &Value, block_map: &HashMap<String, Value>) -> usize {
    if let Some(seq_str) = block["ordered"]["style"]["sequence"].as_str() {
        if let Ok(explicit) = seq_str.parse::<usize>() {
            if explicit > 0 {
                return explicit;
            }
        }
    }
    let Some(parent_id) = block["parent_id"].as_str() else {
        return 1;
    };
    let Some(parent) = block_map.get(parent_id) else {
        return 1;
    };
    let Some(children) = parent["children"].as_array() else {
        return 1;
    };
    let target_id = block["block_id"].as_str().unwrap_or("");
    let mut seq = 0usize;
    for child in children {
        let Some(cid) = child.as_str() else { continue };
        let Some(sib) = block_map.get(cid) else {
            continue;
        };
        if sib["block_type"].as_i64() == Some(13) {
            if let Some(explicit) = sib["ordered"]["style"]["sequence"]
                .as_str()
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|&n| n > 0)
            {
                seq = explicit;
            } else {
                seq += 1;
            }
        } else {
            seq = 0;
        }
        if cid == target_id {
            return seq.max(1);
        }
    }
    1
}

/// Extract actual merged cell spans (ignoring trivial 1x1 entries!).
/// Supports BOTH Feishu's official flat `row_size * column_size` `merge_info` array
/// and legacy objects with explicit `row_index` / `column_index`.
fn extract_real_merges(
    table_prop: &Value,
    row_size: usize,
    col_size: usize,
) -> HashMap<(usize, usize), (usize, usize)> {
    let mut merges = HashMap::new();
    let Some(arr) = table_prop["merge_info"].as_array() else {
        return merges;
    };
    for (idx, item) in arr.iter().enumerate() {
        let row_span = item["row_span"].as_u64().unwrap_or(1) as usize;
        let col_span = item["col_span"].as_u64().unwrap_or(1) as usize;
        if row_span <= 1 && col_span <= 1 {
            continue;
        }
        let (r, c) = if item.get("row_index").is_some() || item.get("column_index").is_some() {
            (
                item["row_index"].as_u64().unwrap_or(0) as usize,
                item["column_index"].as_u64().unwrap_or(0) as usize,
            )
        } else if col_size > 0 && idx < row_size * col_size {
            (idx / col_size, idx % col_size)
        } else {
            continue;
        };
        merges.insert((r, c), (row_span.max(1), col_span.max(1)));
    }
    merges
}

#[allow(clippy::too_many_arguments)]
fn render_block_boxed<'a>(
    document_id: &'a str,
    block_id: &'a str,
    indent_level: usize,
    media: &'a mut DocMediaCollector,
    client: &'a FeishuClient,
    image_dir: Option<&'a Path>,
    state: &'a mut DocxRenderState,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, ApiError>> + Send + 'a>> {
    Box::pin(async move {
        client.cancel_token().check()?;
        let (block, user_name_map, seq_num) = {
            let Some(ctx) = state.document_cache.get(document_id) else {
                return Ok(String::new());
            };
            let Some(b) = ctx.block_map.get(block_id) else {
                return Ok(String::new());
            };
            let seq = if b["block_type"].as_i64() == Some(13) {
                ordered_list_sequence(b, &ctx.block_map)
            } else {
                1
            };
            (b.clone(), ctx.user_name_map.clone(), seq)
        };

        let block_type = block["block_type"].as_i64().unwrap_or(0);
        let indent = "    ".repeat(indent_level);
        let children: Vec<String> = block["children"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();

        let render_children = |child_ids: Vec<String>,
                               next_indent: usize,
                               media: &'a mut DocMediaCollector,
                               state: &'a mut DocxRenderState| async move {
            let mut parts = Vec::new();
            for cid in &child_ids {
                let rendered = render_block_boxed(
                    document_id,
                    cid,
                    next_indent,
                    media,
                    client,
                    image_dir,
                    state,
                )
                .await?;
                if !rendered.is_empty() {
                    parts.push(rendered);
                }
            }
            Ok::<String, ApiError>(parts.join("\n\n"))
        };

        match block_type {
            // 1: page
            1 => {
                let title = render_text_body(&block["page"], &user_name_map);
                let child_text = render_children(children, indent_level, media, state).await?;
                let mut parts = Vec::new();
                if !title.trim().is_empty() {
                    parts.push(format!("{indent}# {}", title.trim()));
                }
                if !child_text.is_empty() {
                    parts.push(child_text);
                }
                Ok(parts.join("\n\n"))
            }
            // 2: text paragraph
            2 => {
                let text = render_text_body(&block["text"], &user_name_map);
                let child_text = render_children(children, indent_level, media, state).await?;
                let mut parts = Vec::new();
                if !text.is_empty() {
                    parts.push(prefix_lines(&text, &indent));
                }
                if !child_text.is_empty() {
                    parts.push(child_text);
                }
                Ok(parts.join("\n\n"))
            }
            // 3..=11: heading1..heading9 (Markdown supports # to ######; map 7..9 to ######)
            3..=11 => {
                let level = (block_type - 2) as usize;
                let key = format!("heading{level}");
                let text = render_text_body(&block[&key], &user_name_map);
                let child_text = render_children(children, indent_level, media, state).await?;
                let hashes = "#".repeat(level.min(6));
                let mut parts = Vec::new();
                if !text.trim().is_empty() {
                    parts.push(format!("{indent}{hashes} {}", text.trim()));
                }
                if !child_text.is_empty() {
                    parts.push(child_text);
                }
                Ok(parts.join("\n\n"))
            }
            // 12: bullet list
            12 => {
                let text = render_text_body(&block["bullet"], &user_name_map);
                let current = if text.is_empty() {
                    format!("{indent}-")
                } else {
                    format!("{indent}- {text}")
                };
                let child_text = render_children(children, indent_level + 1, media, state).await?;
                if child_text.is_empty() {
                    Ok(current)
                } else {
                    Ok(format!("{current}\n{child_text}"))
                }
            }
            // 13: ordered list
            13 => {
                let text = render_text_body(&block["ordered"], &user_name_map);
                let current = if text.is_empty() {
                    format!("{indent}{seq_num}.")
                } else {
                    format!("{indent}{seq_num}. {text}")
                };
                let child_text = render_children(children, indent_level + 1, media, state).await?;
                if child_text.is_empty() {
                    Ok(current)
                } else {
                    Ok(format!("{current}\n{child_text}"))
                }
            }
            // 14: code block
            14 => {
                let code_text = render_text_body(&block["code"], &user_name_map);
                let lang = resolve_code_language(&block["code"]["style"], &code_text);
                let fence = if code_text.contains("```") {
                    "~~~~"
                } else {
                    "```"
                };
                let fenced = format!("{indent}{fence}{lang}\n{code_text}\n{indent}{fence}");
                let child_text = render_children(children, indent_level, media, state).await?;
                if child_text.is_empty() {
                    Ok(fenced)
                } else {
                    Ok(format!("{fenced}\n\n{child_text}"))
                }
            }
            // 15: quote
            15 => {
                let quote_text = render_text_body(&block["quote"], &user_name_map);
                let child_text = render_children(children, indent_level, media, state).await?;
                let combined: Vec<String> = [quote_text, child_text]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect();
                if combined.is_empty() {
                    Ok(format!("{indent}>"))
                } else {
                    Ok(prefix_lines(&combined.join("\n\n"), &format!("{indent}> ")))
                }
            }
            // 16: equation block
            16 => {
                let eq = render_text_body(&block["equation"], &user_name_map);
                let content = if eq.is_empty() {
                    block["equation"]["content"]
                        .as_str()
                        .unwrap_or("")
                        .trim()
                        .to_owned()
                } else {
                    eq.trim().to_owned()
                };
                if content.is_empty() {
                    Ok(String::new())
                } else {
                    Ok(prefix_lines(&format!("$$\n{content}\n$$"), &indent))
                }
            }
            // 17: todo checkbox (check both style.done and legacy checked)
            17 => {
                let text = render_text_body(&block["todo"], &user_name_map);
                let done = block["todo"]["style"]["done"]
                    .as_bool()
                    .or_else(|| block["todo"]["checked"].as_bool())
                    .unwrap_or(false);
                let mark = if done { "x" } else { " " };
                let current = if text.is_empty() {
                    format!("{indent}- [{mark}]")
                } else {
                    format!("{indent}- [{mark}] {text}")
                };
                let child_text = render_children(children, indent_level + 1, media, state).await?;
                if child_text.is_empty() {
                    Ok(current)
                } else {
                    Ok(format!("{current}\n{child_text}"))
                }
            }
            // 18: embedded bitable
            18 => {
                let token = block["bitable"]["token"].as_str().unwrap_or("");
                let rendered = if token.is_empty() {
                    "<!-- bitable block without token -->".to_owned()
                } else {
                    render_embedded_bitable_markdown(client, token, 200).await?
                };
                let child_text = render_children(children, indent_level, media, state).await?;
                if child_text.is_empty() {
                    Ok(rendered)
                } else {
                    Ok(format!("{rendered}\n\n{child_text}"))
                }
            }
            // 19: callout
            19 => {
                let callout_text = render_text_body(&block["callout"], &user_name_map);
                let child_text = render_children(children, 0, media, state).await?;
                let mut parts = Vec::new();
                if !callout_text.trim().is_empty() {
                    parts.push(format!("💡 {}", callout_text.trim()));
                } else if child_text.is_empty() {
                    parts.push("💡".to_owned());
                }
                if !child_text.is_empty() {
                    parts.push(child_text);
                }
                Ok(prefix_lines(&parts.join("\n\n"), &format!("{indent}> ")))
            }
            // 20: chat_card
            20 => {
                let chat_id = block["chat_card"]["chat_id"].as_str().unwrap_or("");
                Ok(format!("{indent}<!-- chat_card: {chat_id} -->"))
            }
            // 21: diagram
            21 => {
                let dtype = block["diagram"]["diagram_type"].as_i64().unwrap_or(0);
                let child_text = render_children(children, indent_level, media, state).await?;
                let marker = format!("{indent}<!-- diagram block (type={dtype}) -->");
                if child_text.is_empty() {
                    Ok(marker)
                } else {
                    Ok(format!("{marker}\n\n{child_text}"))
                }
            }
            // 22: divider
            22 => {
                let divider = format!("{indent}---");
                let child_text = render_children(children, indent_level, media, state).await?;
                if child_text.is_empty() {
                    Ok(divider)
                } else {
                    Ok(format!("{divider}\n\n{child_text}"))
                }
            }
            // 23: embedded file attachment (downloaded to `files/` with 403 -> preview_download fallback)
            23 => {
                let name = block["file"]["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("附件");
                let token = block["file"]["token"].as_str().unwrap_or("");
                if token.is_empty() {
                    Ok(format!("{indent}[附件：{name}]"))
                } else {
                    media.add_file(token, name);
                    Ok(format!(
                        "{indent}[{}](feishu-file://{token})",
                        escape_markdown_link_label(name)
                    ))
                }
            }
            // 24: grid, 25: grid_column, 33: view (transparent containers)
            24 | 25 | 33 => render_children(children, indent_level, media, state).await,
            // 26: iframe
            26 => {
                let url = block["iframe"]["component"]["url"]
                    .as_str()
                    .or_else(|| block["iframe"]["url"].as_str())
                    .map(decode_feishu_url)
                    .unwrap_or_default();
                if url.is_empty() {
                    Ok(format!("{indent}<!-- iframe -->"))
                } else {
                    Ok(format!("{indent}[嵌入页面]({url})"))
                }
            }
            // 27: image
            27 => {
                let token = block["image"]["token"].as_str().unwrap_or("");
                media.add_image(token);
                let current = format!("{indent}![image]({token})");
                let child_text = render_children(children, indent_level, media, state).await?;
                if child_text.is_empty() {
                    Ok(current)
                } else {
                    Ok(format!("{current}\n\n{child_text}"))
                }
            }
            // 29: mindnote
            29 => {
                let token = block["mindnote"]["token"].as_str().unwrap_or("");
                let host = if state.host.is_empty() {
                    "feishu.cn"
                } else {
                    state.host.as_str()
                };
                if token.is_empty() {
                    Ok(format!("{indent}<!-- mindnote -->"))
                } else {
                    Ok(format!(
                        "{indent}[思维笔记 - 远程脑图，未本地导出](https://{host}/mindnotes/{token})"
                    ))
                }
            }
            // 30: embedded sheet (FormattedValue + FormattedString + embedded images)
            30 => {
                let token = block["sheet"]["token"].as_str().unwrap_or("");
                if token.is_empty() {
                    Ok(format!("{indent}<!-- sheet block without token -->"))
                } else {
                    let md = render_embedded_sheet_markdown(
                        client,
                        token,
                        image_dir,
                        &media.prefer_preview,
                    )
                    .await?;
                    Ok(if indent.is_empty() {
                        md
                    } else {
                        prefix_lines(&md, &indent)
                    })
                }
            }
            // 31: table
            31 => render_table_block(document_id, &block, media, client, image_dir, state).await,
            // 32: table_cell (normally rendered via table, fallback if encountered directly)
            32 => {
                render_table_cell_content(document_id, block_id, media, client, image_dir, state)
                    .await
            }
            // 34: quote_container
            34 => {
                let child_text = render_children(children, 0, media, state).await?;
                if child_text.is_empty() {
                    Ok(String::new())
                } else {
                    Ok(prefix_lines(&child_text, &format!("{indent}> ")))
                }
            }
            // 40: add_ons (e.g. Mermaid/UML widget or doc plugin)
            40 => {
                let record = block["add_ons"]["record"].as_str().unwrap_or("");
                if let Ok(parsed) = serde_json::from_str::<Value>(record) {
                    if let Some(code) = parsed["data"].as_str().filter(|s| !s.trim().is_empty()) {
                        return Ok(format!("{indent}```mermaid\n{}\n{indent}```", code.trim()));
                    }
                }
                let child_text = render_children(children, indent_level, media, state).await?;
                if !child_text.is_empty() {
                    Ok(child_text)
                } else {
                    Ok(format!("{indent}<!-- add_ons block -->"))
                }
            }
            // 42: wiki_catalog
            42 => {
                let wiki_token = block["wiki_catalog"]["wiki_token"].as_str().unwrap_or("");
                let catalog_md = render_wiki_catalog(client, wiki_token, &state.host).await?;
                let child_text = render_children(children, indent_level, media, state).await?;
                match (catalog_md.is_empty(), child_text.is_empty()) {
                    (true, true) => Ok(String::new()),
                    (true, false) => Ok(child_text),
                    (false, true) => Ok(catalog_md),
                    (false, false) => Ok(format!("{catalog_md}\n\n{child_text}")),
                }
            }
            // 43: whiteboard
            43 => {
                let token = block["board"]["token"].as_str().unwrap_or("");
                if token.is_empty() {
                    return Ok(format!("{indent}<!-- whiteboard block without token -->"));
                }
                let compact_wb = state.compact_whiteboard;
                let wb_md = match render_whiteboard(client, token, image_dir, compact_wb).await {
                    Ok(md) => {
                        if compact_wb && md.contains("**白板内容：") {
                            state.whiteboards_compacted += 1;
                        }
                        md
                    }
                    Err(e) if e.cancelled => return Err(e),
                    Err(e) => format!("<!-- whiteboard render failed: {token} ({e}) -->"),
                };
                Ok(if indent.is_empty() {
                    wb_md
                } else {
                    prefix_lines(&wb_md, &indent)
                })
            }
            // 49: source_synced
            49 => {
                let mut src_text = render_text_body(&block["source_synced"], &user_name_map);
                if src_text.trim() == "同步块" {
                    src_text.clear();
                }
                let child_text = render_children(children, indent_level, media, state).await?;
                let parts: Vec<String> = [src_text, child_text]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect();
                Ok(parts.join("\n\n"))
            }
            // 50: reference_synced
            50 => {
                let src_doc = block["reference_synced"]["source_document_id"]
                    .as_str()
                    .unwrap_or("");
                let src_blk = block["reference_synced"]["source_block_id"]
                    .as_str()
                    .unwrap_or("");
                if src_doc.is_empty() || src_blk.is_empty() {
                    return Ok(format!(
                        "{indent}<!-- reference_synced block missing source document info -->"
                    ));
                }
                if let Err(e) = get_document_context(client, src_doc, state).await {
                    if e.cancelled {
                        return Err(e);
                    }
                    return Ok(format!(
                        "{indent}<!-- reference_synced load failed: {src_doc}#{src_blk} ({e}) -->"
                    ));
                }
                let active_key = (src_doc.to_owned(), src_blk.to_owned());
                if !state.active_blocks.insert(active_key.clone()) {
                    return Ok(format!(
                        "{indent}<!-- recursive doc reference skipped: {src_doc}#{src_blk} -->"
                    ));
                }
                let res = render_block_boxed(
                    src_doc,
                    src_blk,
                    indent_level,
                    media,
                    client,
                    image_dir,
                    state,
                )
                .await;
                state.active_blocks.remove(&active_key);
                let content = res?;
                if content.is_empty() {
                    Ok(format!(
                        "{indent}<!-- reference_synced block not found: {src_doc}#{src_blk} -->"
                    ))
                } else {
                    Ok(content)
                }
            }
            other => {
                let child_text = render_children(children, indent_level, media, state).await?;
                let marker = format!("{indent}<!-- unsupported block_type: {other} -->");
                if child_text.is_empty() {
                    Ok(marker)
                } else {
                    Ok(format!("{marker}\n\n{child_text}"))
                }
            }
        }
    })
}

async fn render_table_cell_content(
    document_id: &str,
    cell_id: &str,
    media: &mut DocMediaCollector,
    client: &FeishuClient,
    image_dir: Option<&Path>,
    state: &mut DocxRenderState,
) -> Result<String, ApiError> {
    let child_ids: Vec<String> = state
        .document_cache
        .get(document_id)
        .and_then(|ctx| ctx.block_map.get(cell_id))
        .and_then(|b| b["children"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();

    let mut normalized_parts = Vec::new();
    for cid in &child_ids {
        let part = render_block_boxed(document_id, cid, 0, media, client, image_dir, state).await?;
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let joined: Vec<&str> = trimmed
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if !joined.is_empty() {
            normalized_parts.push(joined.join("<br>"));
        }
    }
    Ok(normalized_parts.join("<br>"))
}

async fn render_table_block(
    document_id: &str,
    block: &Value,
    media: &mut DocMediaCollector,
    client: &FeishuClient,
    image_dir: Option<&Path>,
    state: &mut DocxRenderState,
) -> Result<String, ApiError> {
    let table = &block["table"];
    let prop = &table["property"];
    let row_size = prop["row_size"].as_u64().unwrap_or(0) as usize;
    let col_size = prop["column_size"].as_u64().unwrap_or(0) as usize;
    if row_size == 0 || col_size == 0 {
        return Ok(String::new());
    }
    let cells: Vec<String> = table["cells"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();

    let merges = extract_real_merges(prop, row_size, col_size);

    if merges.is_empty() {
        // Pure unmerged table -> clean GFM Markdown!
        let mut rendered_rows = Vec::with_capacity(row_size);
        for r in 0..row_size {
            let mut row = Vec::with_capacity(col_size);
            for c in 0..col_size {
                let cell_id = cells
                    .get(r * col_size + c)
                    .map(String::as_str)
                    .unwrap_or("");
                let content = if cell_id.is_empty() {
                    String::new()
                } else {
                    render_table_cell_content(document_id, cell_id, media, client, image_dir, state)
                        .await?
                };
                row.push(content.replace('|', "\\|"));
            }
            rendered_rows.push(row);
        }
        if rendered_rows.is_empty() {
            return Ok(String::new());
        }
        let mut lines = Vec::with_capacity(rendered_rows.len() + 1);
        lines.push(format!("| {} |", rendered_rows[0].join(" | ")));
        lines.push(format!("| {} |", vec!["---"; col_size].join(" | ")));
        for row in &rendered_rows[1..] {
            lines.push(format!("| {} |", row.join(" | ")));
        }
        return Ok(lines.join("\n"));
    }

    // Real merged cells -> HTML <table> with exact rowspan/colspan
    let mut covered: HashSet<(usize, usize)> = HashSet::new();
    for (&(r, c), &(rs, cs)) in &merges {
        for ro in 0..rs {
            for co in 0..cs {
                if ro == 0 && co == 0 {
                    continue;
                }
                covered.insert((r + ro, c + co));
            }
        }
    }

    let mut html_lines = vec!["<table>".to_owned()];
    for r in 0..row_size {
        html_lines.push("  <tr>".to_owned());
        for c in 0..col_size {
            if covered.contains(&(r, c)) {
                continue;
            }
            let mut attrs = Vec::new();
            if let Some(&(rs, cs)) = merges.get(&(r, c)) {
                if rs > 1 {
                    attrs.push(format!(r#"rowspan="{rs}""#));
                }
                if cs > 1 {
                    attrs.push(format!(r#"colspan="{cs}""#));
                }
            }
            let attr_str = if attrs.is_empty() {
                String::new()
            } else {
                format!(" {}", attrs.join(" "))
            };
            let cell_id = cells
                .get(r * col_size + c)
                .map(String::as_str)
                .unwrap_or("");
            let content = if cell_id.is_empty() {
                String::new()
            } else {
                render_table_cell_content(document_id, cell_id, media, client, image_dir, state)
                    .await?
            };
            html_lines.push(format!("    <td{attr_str}>{content}</td>"));
        }
        html_lines.push("  </tr>".to_owned());
    }
    html_lines.push("</table>".to_owned());
    Ok(html_lines.join("\n"))
}

async fn render_wiki_catalog(
    client: &FeishuClient,
    wiki_token: &str,
    host: &str,
) -> Result<String, ApiError> {
    if wiki_token.is_empty() {
        return Ok("<!-- wiki_catalog block without wiki_token -->".to_owned());
    }
    let info = match client
        .get_json(
            "wiki/v2/spaces/get_node",
            &[
                ("token", wiki_token.to_owned()),
                ("obj_type", "wiki".to_owned()),
            ],
        )
        .await
    {
        Ok(d) => d,
        Err(e) if e.cancelled => return Err(e),
        Err(e) => {
            return Ok(format!(
                "<!-- wiki_catalog render failed: {wiki_token} ({e}) -->"
            ))
        }
    };
    let node = &info["node"];
    let space_id = node["space_id"].as_str().unwrap_or("");
    let node_token = node["node_token"].as_str().unwrap_or("");
    if space_id.is_empty() || node_token.is_empty() {
        return Ok(format!(
            "<!-- wiki_catalog block missing node info: {wiki_token} -->"
        ));
    }

    let children = match client
        .fetch_all_pages(
            &format!("wiki/v2/spaces/{space_id}/nodes"),
            &[("parent_node_token", node_token.to_owned())],
            50,
            |_, _, _| {},
        )
        .await
    {
        Ok(items) => items,
        Err(e) if e.cancelled => return Err(e),
        Err(e) => {
            return Ok(format!(
                "<!-- wiki_catalog render failed: {wiki_token} ({e}) -->"
            ))
        }
    };
    if children.is_empty() {
        return Ok(String::new());
    }

    let domain = if host.is_empty() { "feishu.cn" } else { host };
    let mut lines = vec!["## 目录".to_owned()];
    for child in children {
        let title = child["title"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| child["node_token"].as_str())
            .or_else(|| child["obj_token"].as_str())
            .unwrap_or("untitled");
        let escaped = escape_markdown_link_label(title);
        if let Some(tok) = child["node_token"].as_str().filter(|s| !s.is_empty()) {
            lines.push(format!("- [{escaped}](https://{domain}/wiki/{tok})"));
        } else {
            lines.push(format!("- {escaped}"));
        }
    }
    Ok(lines.join("\n"))
}

async fn download_one_docx_image(
    client: &FeishuClient,
    token: &str,
    dir: &Path,
    prefer_preview: &AtomicBool,
) -> Result<(String, Result<String, String>), ApiError> {
    match client
        .download_media_with_preview_fallback(token, prefer_preview)
        .await
    {
        Ok((bytes, content_type, _used_preview)) => {
            let ext = guess_extension_from_content_type(&content_type);
            let filename = format!("{token}{ext}");
            let abs = dir.join(&filename);
            if let Err(e) = fs::write(&abs, &bytes) {
                return Ok((token.to_owned(), Err(format!("写入图片失败：{e}"))));
            }
            let rel = encode_markdown_link_destination(&format!("images/{filename}"));
            Ok((token.to_owned(), Ok(rel)))
        }
        Err(e) if e.cancelled => Err(e),
        Err(e) => Ok((token.to_owned(), Err(format!("image download failed: {e}")))),
    }
}

async fn download_docx_images(
    client: &FeishuClient,
    tokens: &[String],
    image_dir: &Path,
    prefer_preview: &Arc<AtomicBool>,
) -> Result<(HashMap<String, String>, Vec<(String, String)>), ApiError> {
    if tokens.is_empty() {
        return Ok((HashMap::new(), vec![]));
    }
    fs::create_dir_all(image_dir)
        .map_err(|e| ApiError::message(format!("无法创建图片目录：{e}")))?;

    let unique: Vec<String> = {
        let mut seen = HashSet::new();
        tokens
            .iter()
            .filter(|t| !t.is_empty() && seen.insert((*t).clone()))
            .cloned()
            .collect()
    };

    let mut ok_map = HashMap::new();
    let mut failures = Vec::new();
    let mut iter = unique.into_iter();

    // Probe the first image sequentially so if this document restricts original downloads (403),
    // `prefer_preview` flips immediately and remaining images skip redundant 403 round-trips!
    if !prefer_preview.load(Ordering::Relaxed) {
        if let Some(first) = iter.next() {
            let (tok, outcome) =
                download_one_docx_image(client, &first, image_dir, prefer_preview).await?;
            match outcome {
                Ok(rel) => {
                    ok_map.insert(tok, rel);
                }
                Err(reason) => failures.push((tok, reason)),
            }
        }
    }

    let results = stream::iter(iter.map(|token| {
        let client = client.clone();
        let dir = image_dir.to_path_buf();
        let pref = prefer_preview.clone();
        async move { download_one_docx_image(&client, &token, &dir, &pref).await }
    }))
    .buffer_unordered(MAX_CONCURRENT_IMAGE_DOWNLOADS)
    .collect::<Vec<_>>()
    .await;

    for item in results {
        let (tok, outcome) = item?;
        match outcome {
            Ok(rel) => {
                ok_map.insert(tok, rel);
            }
            Err(reason) => failures.push((tok, reason)),
        }
    }
    Ok((ok_map, failures))
}

fn resolve_attachment_filename(
    raw_name: &str,
    token: &str,
    content_type: &str,
    used_preview: bool,
    used_names: &mut HashSet<String>,
) -> String {
    let ct_ext = guess_extension_from_content_type(content_type);
    let path = Path::new(raw_name);
    let orig_ext = path
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && s.len() <= 10)
        .map(|s| format!(".{}", s.to_ascii_lowercase()));
    let stem = sanitize_filename(
        path.file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(token),
    );
    let ext = if used_preview
        && ct_ext != ".bin"
        && content_type.to_ascii_lowercase().starts_with("image/")
    {
        ct_ext.to_owned()
    } else if let Some(ext) = orig_ext {
        ext
    } else if ct_ext != ".bin" {
        ct_ext.to_owned()
    } else {
        String::new()
    };

    let mut candidate = format!("{stem}{ext}");
    let mut idx = 2usize;
    while !used_names.insert(candidate.to_ascii_lowercase()) {
        candidate = format!("{stem}_{idx}{ext}");
        idx += 1;
    }
    candidate
}

async fn download_docx_files(
    client: &FeishuClient,
    files: &[(String, String)],
    files_dir: &Path,
    prefer_preview: &Arc<AtomicBool>,
) -> Result<(HashMap<String, String>, Vec<(String, String, String)>), ApiError> {
    if files.is_empty() {
        return Ok((HashMap::new(), vec![]));
    }
    fs::create_dir_all(files_dir)
        .map_err(|e| ApiError::message(format!("无法创建附件目录：{e}")))?;

    let mut ok_map = HashMap::new();
    let mut failures = Vec::new();
    let mut used_names = HashSet::new();

    let downloaded = stream::iter(
        files
            .iter()
            .cloned()
            .enumerate()
            .map(|(idx, (token, name))| {
                let client = client.clone();
                let pref = prefer_preview.clone();
                async move {
                    let outcome = client
                        .download_media_with_preview_fallback(&token, &pref)
                        .await;
                    (idx, token, name, outcome)
                }
            }),
    )
    .buffer_unordered(MAX_CONCURRENT_IMAGE_DOWNLOADS)
    .collect::<Vec<_>>()
    .await;

    let mut ordered = downloaded;
    ordered.sort_by_key(|(idx, _, _, _)| *idx);

    for (_idx, token, name, outcome) in ordered {
        match outcome {
            Ok((bytes, content_type, used_preview)) => {
                let filename = resolve_attachment_filename(
                    &name,
                    &token,
                    &content_type,
                    used_preview,
                    &mut used_names,
                );
                let abs = files_dir.join(&filename);
                if let Err(e) = fs::write(&abs, &bytes) {
                    failures.push((token, name, format!("写入附件失败：{e}")));
                    continue;
                }
                let rel = encode_markdown_link_destination(&format!("files/{filename}"));
                ok_map.insert(token, rel);
            }
            Err(e) if e.cancelled => return Err(e),
            Err(e) => failures.push((token, name, format!("file download failed: {e}"))),
        }
    }

    Ok((ok_map, failures))
}

pub async fn export_document_to_markdown(
    client: &FeishuClient,
    document_id: &str,
    output_folder: &Path,
    state: &mut DocxRenderState,
) -> Result<DocxExportResult, ApiError> {
    get_document_context(client, document_id, state).await?;

    let (title, root_id) = {
        let ctx = state
            .document_cache
            .get(document_id)
            .ok_or_else(|| ApiError::message("文档上下文缺失"))?;
        (ctx.title.clone(), ctx.root_block_id.clone())
    };

    let Some(root_block_id) = root_id else {
        let md = if title.is_empty() {
            String::new()
        } else {
            format!("# {title}\n")
        };
        return Ok(DocxExportResult {
            markdown: md,
            downloaded_images: 0,
        });
    };

    let image_dir = output_folder.join("images");
    let files_dir = output_folder.join("files");
    let mut media = DocMediaCollector::new();
    let active_key = (document_id.to_owned(), root_block_id.clone());
    state.active_blocks.insert(active_key.clone());
    let rendered = render_block_boxed(
        document_id,
        &root_block_id,
        0,
        &mut media,
        client,
        Some(&image_dir),
        state,
    )
    .await;
    state.active_blocks.remove(&active_key);
    let mut markdown = rendered?;

    if !title.is_empty() && !markdown.trim_start().starts_with("# ") {
        markdown = if markdown.is_empty() {
            format!("# {title}")
        } else {
            format!("# {title}\n\n{markdown}")
        };
    }

    let (ok_map, failed_images) = download_docx_images(
        client,
        &media.image_tokens,
        &image_dir,
        &media.prefer_preview,
    )
    .await?;
    let downloaded_images = ok_map.len();
    for (tok, rel) in &ok_map {
        markdown = markdown.replace(&format!("![image]({tok})"), &format!("![image]({rel})"));
    }
    for (tok, reason) in &failed_images {
        markdown = markdown.replace(
            &format!("![image]({tok})"),
            &format!("[image unavailable: {tok}]\n<!-- {reason} -->"),
        );
    }

    let (ok_files, failed_files) = download_docx_files(
        client,
        &media.file_tokens,
        &files_dir,
        &media.prefer_preview,
    )
    .await?;
    for (tok, rel) in &ok_files {
        markdown = markdown.replace(&format!("](feishu-file://{tok})"), &format!("]({rel})"));
    }
    for (tok, name, reason) in &failed_files {
        let escaped_name = escape_markdown_link_label(name);
        markdown = markdown.replace(
            &format!("[{escaped_name}](feishu-file://{tok})"),
            &format!("[附件不可下载：{name} ({tok})]\n<!-- {reason} -->"),
        );
    }

    Ok(DocxExportResult {
        markdown: format!("{}\n", markdown.trim()),
        downloaded_images,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn code_language_maps_official_feishu_ids() {
        assert_eq!(code_language_from_id(8), "csharp");
        assert_eq!(code_language_from_id(28), "json");
        assert_eq!(code_language_from_id(36), "lua");
        assert_eq!(code_language_from_id(49), "python");
        assert_eq!(code_language_from_id(53), "rust");
        assert_eq!(code_language_from_id(63), "typescript");
    }

    #[test]
    fn extract_real_merges_ignores_1x1_entries_for_clean_gfm() {
        let flat_unmerged = json!({
            "row_size": 2,
            "column_size": 2,
            "merge_info": [
                {"row_span": 1, "col_span": 1},
                {"row_span": 1, "col_span": 1},
                {"row_span": 1, "col_span": 1},
                {"row_span": 1, "col_span": 1}
            ]
        });
        assert!(extract_real_merges(&flat_unmerged, 2, 2).is_empty());

        let flat_merged = json!({
            "row_size": 2,
            "column_size": 2,
            "merge_info": [
                {"row_span": 1, "col_span": 2},
                {"row_span": 1, "col_span": 1},
                {"row_span": 1, "col_span": 1},
                {"row_span": 1, "col_span": 1}
            ]
        });
        let m = extract_real_merges(&flat_merged, 2, 2);
        assert_eq!(m.get(&(0, 0)), Some(&(1, 2)));
    }

    #[test]
    fn text_run_decodes_percent_encoded_links_and_preserves_boundary_spaces() {
        let run = json!({
            "content": " 示例文档 ",
            "text_element_style": {
                "bold": true,
                "link": {"url": "https%3A%2F%2Fexample.feishu.cn%2Fwiki%2FOj1Tw"}
            }
        });
        assert_eq!(
            render_text_run(&run),
            "[ **示例文档** ](https://example.feishu.cn/wiki/Oj1Tw)"
        );
    }

    #[tokio::test]
    async fn renders_quote_container_view_and_downloads_file_attachment_with_encoded_parens() {
        use crate::api::CancelToken;
        use crate::auth::{self, CachedTokenEntry, ResolvedCredentials};
        use crate::parsing::parse_query_params;
        use axum::{http::Uri, routing::get, Router};
        use tokio::net::TcpListener;

        let app = Router::new()
            .route(
                "/docx/v1/documents/doc_att",
                get(|| async {
                    (
                        [("content-type", "application/json")],
                        json!({"code": 0, "data": {"document": {"title": "附件与容器测试"}}}).to_string(),
                    )
                }),
            )
            .route(
                "/docx/v1/documents/doc_att/blocks",
                get(|| async {
                    (
                        [("content-type", "application/json")],
                        json!({
                            "code": 0,
                            "data": {
                                "has_more": false,
                                "items": [
                                    {"block_id": "p", "parent_id": "", "block_type": 1, "children": ["q34", "v33"], "page": {"elements": [{"text_run": {"content": "附件与容器测试"}}]}},
                                    {"block_id": "q34", "parent_id": "p", "block_type": 34, "children": ["qt1"]},
                                    {"block_id": "qt1", "parent_id": "q34", "block_type": 2, "text": {"elements": [{"text_run": {"content": "引用容器里的正文"}}]}},
                                    {"block_id": "v33", "parent_id": "p", "block_type": 33, "children": ["f23"]},
                                    {"block_id": "f23", "parent_id": "v33", "block_type": 23, "file": {"token": "file_tok_1", "name": "海钓demo(1).zip"}}
                                ]
                            }
                        })
                        .to_string(),
                    )
                }),
            )
            .route(
                "/drive/v1/medias/file_tok_1/download",
                get(|| async {
                    (
                        axum::http::StatusCode::FORBIDDEN,
                        [("content-type", "application/json")],
                        r#"{"code":1069902,"msg":"forbidden"}"#,
                    )
                }),
            )
            .route(
                "/drive/v1/medias/file_tok_1/preview_download",
                get(|uri: Uri| async move {
                    let q = parse_query_params(&uri.to_string());
                    assert_eq!(q.get("preview_type").map(String::as_str), Some("16"));
                    (
                        axum::http::StatusCode::OK,
                        [("content-type", "application/zip")],
                        b"PK\x03\x04demo".to_vec(),
                    )
                }),
            );

        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = FeishuClient::with_base_url(
            reqwest::Client::new(),
            format!("http://{addr}"),
            ResolvedCredentials {
                app_id: "cli_test".into(),
                app_secret: "sec".into(),
                scopes: vec![],
                use_standalone_cache: false,
                source_label: "test",
            },
            CachedTokenEntry {
                access_token: "tok".into(),
                expire: auth::now_secs() + 3600.0,
                refresh_token: String::new(),
                refresh_expire: 0.0,
                user_name: String::new(),
                open_id: String::new(),
            },
            Arc::new(CancelToken::default()),
        );

        let tmp = tempfile::tempdir().unwrap();
        let mut state = DocxRenderState::default();
        let res = export_document_to_markdown(&client, "doc_att", tmp.path(), &mut state)
            .await
            .unwrap();
        assert!(res.markdown.contains("> 引用容器里的正文"));
        assert!(
            res.markdown
                .contains("files/%E6%B5%B7%E9%92%93demo%281%29.zip"),
            "ASCII parens in file attachment link must be percent-encoded: {}",
            res.markdown
        );
        assert!(tmp.path().join("files").join("海钓demo(1).zip").is_file());
        server.abort();
    }
}
