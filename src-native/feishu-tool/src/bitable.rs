//! Feishu Bitable (多维表格) exporter with loop-guarded snake_case pagination,
//! clean Feishu field formatting, and media/attachment downloads.
use super::api::{ApiError, FeishuClient};
use super::parsing::{
    encode_markdown_link_destination, escape_markdown_link_label,
    guess_extension_from_content_type, resolve_unique_output_path, sanitize_filename,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

const IMAGE_EXTS: &[&str] = &[".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".svg"];

#[derive(Clone, Debug)]
pub struct MediaDownloadResult {
    pub rel_path: Option<String>,
    pub is_image: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TabularMediaItem {
    pub token: String,
    pub name: String,
}

/// Extract attachment/image `file_token` entries from a Feishu sheet or bitable cell value.
pub fn extract_tabular_media_items(value: &Value) -> Vec<TabularMediaItem> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    collect_media_items(value, &mut items, &mut seen);
    items
}

fn collect_media_items(
    value: &Value,
    items: &mut Vec<TabularMediaItem>,
    seen: &mut HashSet<String>,
) {
    match value {
        Value::String(s) => {
            let trimmed = s.trim();
            if (trimmed.contains("file_token") || trimmed.contains("fileToken"))
                && (trimmed.starts_with('{') || trimmed.starts_with('['))
            {
                if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
                    collect_media_items(&parsed, items, seen);
                }
            }
        }
        Value::Object(map) => {
            let token = map
                .get("file_token")
                .or_else(|| map.get("fileToken"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(tok) = token {
                if seen.insert(tok.to_owned()) {
                    let name = ["name", "file_name", "title"]
                        .iter()
                        .find_map(|k| {
                            map.get(*k)
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                        })
                        .unwrap_or(tok)
                        .to_owned();
                    items.push(TabularMediaItem {
                        token: tok.to_owned(),
                        name,
                    });
                }
                return;
            }
            for v in map.values() {
                collect_media_items(v, items, seen);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_media_items(v, items, seen);
            }
        }
        _ => {}
    }
}

pub fn contains_tabular_media(value: &Value) -> bool {
    !extract_tabular_media_items(value).is_empty()
}

pub async fn download_tabular_media(
    client: &FeishuClient,
    item: &TabularMediaItem,
    asset_dir: &Path,
    cache: &mut HashMap<String, MediaDownloadResult>,
    failed_counter: &mut usize,
    prefer_preview: &AtomicBool,
) -> Result<MediaDownloadResult, ApiError> {
    if let Some(cached) = cache.get(&item.token) {
        return Ok(cached.clone());
    }
    fs::create_dir_all(asset_dir)
        .map_err(|e| ApiError::message(format!("无法创建图片目录：{e}")))?;

    match client
        .download_media_with_preview_fallback(&item.token, prefer_preview)
        .await
    {
        Ok((bytes, content_type, used_preview)) => {
            let ext = resolve_media_extension(&content_type, &item.name, used_preview);
            let stem = sanitize_filename(
                Path::new(&item.name)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&item.token),
            );
            let tok_prefix: String = item.token.chars().take(8).collect();
            let file_name = format!("{stem}_{}{ext}", sanitize_filename(&tok_prefix));
            let abs_path = asset_dir.join(&file_name);
            fs::write(&abs_path, &bytes)
                .map_err(|e| ApiError::message(format!("写入附件文件失败：{e}")))?;
            let is_image = content_type.to_ascii_lowercase().starts_with("image/")
                || IMAGE_EXTS.contains(&ext.to_ascii_lowercase().as_str());
            let rel = encode_markdown_link_destination(&format!("images/{file_name}"));
            let res = MediaDownloadResult {
                rel_path: Some(rel),
                is_image,
                error: None,
            };
            cache.insert(item.token.clone(), res.clone());
            Ok(res)
        }
        Err(e) if e.cancelled => Err(e),
        Err(e) => {
            *failed_counter += 1;
            let res = MediaDownloadResult {
                rel_path: None,
                is_image: false,
                error: Some(e.to_string()),
            };
            cache.insert(item.token.clone(), res.clone());
            Ok(res)
        }
    }
}

fn resolve_media_extension(content_type: &str, preferred_name: &str, used_preview: bool) -> String {
    let ct_ext = guess_extension_from_content_type(content_type);
    if ct_ext != ".bin" && (used_preview || content_type.to_ascii_lowercase().starts_with("image/"))
    {
        return ct_ext.to_owned();
    }
    if let Some(ext) = Path::new(preferred_name)
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && s.len() <= 8)
    {
        return format!(".{}", ext.to_ascii_lowercase());
    }
    ct_ext.to_owned()
}

/// Format a Feishu Bitable/Sheet cell value into crisp human- and LLM-readable Markdown text.
pub fn format_tabular_value(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Object(map) => {
            // Link object: {"link": "https://...", "text": "..."}
            if let Some(link) = map
                .get("link")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                let text = map
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(link);
                return format!("[{}]({link})", escape_markdown_link_label(text));
            }
            // Person / user object: {"name": "...", "en_name": "...", "id": "..."}
            if let Some(name) = map
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                if map.contains_key("id")
                    || map.contains_key("open_id")
                    || map.contains_key("email")
                {
                    return name.to_owned();
                }
            }
            // Formula / lookup wrapper: {"type": ..., "value": [...]}
            if let Some(inner) = map.get("value") {
                if map.contains_key("type") && map.len() <= 3 {
                    return format_tabular_value(inner);
                }
            }
            // Rich text segment: {"text": "...", "type": "text"|"url"|"mention"}
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                if let Some(link) = map
                    .get("link")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    return format!("[{}]({link})", escape_markdown_link_label(text));
                }
                if map.get("type").is_some() || map.len() == 1 {
                    return text.to_owned();
                }
            }
            // Linked record: {"record_ids": [...], "text": "...", "text_arr": [...]}
            if let Some(arr) = map.get("text_arr").and_then(Value::as_array) {
                let joined: Vec<String> = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
                if !joined.is_empty() {
                    return joined.join(", ");
                }
            }
            serde_json::to_string(value).unwrap_or_default()
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                return String::new();
            }
            // Rich text array from Bitable text/url/mention fields
            let all_rich_segments = arr.iter().all(|item| {
                item.as_object()
                    .is_some_and(|m| m.contains_key("text") && m.get("file_token").is_none())
            });
            if all_rich_segments {
                let mut buf = String::new();
                for seg in arr {
                    let text = seg["text"].as_str().unwrap_or("");
                    if let Some(link) = seg["link"].as_str().filter(|s| !s.is_empty()) {
                        buf.push_str(&format!("[{}]({link})", escape_markdown_link_label(text)));
                    } else {
                        buf.push_str(text);
                    }
                }
                return buf;
            }
            // Multi-select string array or user array
            let parts: Vec<String> = arr
                .iter()
                .map(format_tabular_value)
                .filter(|s| !s.is_empty())
                .collect();
            parts.join(", ")
        }
    }
}

pub async fn render_tabular_cell_value(
    client: &FeishuClient,
    value: &Value,
    asset_dir: &Path,
    asset_cache: &mut HashMap<String, MediaDownloadResult>,
    failed_media: &mut usize,
    prefer_preview: &AtomicBool,
) -> Result<String, ApiError> {
    let media_items = extract_tabular_media_items(value);
    if media_items.is_empty() {
        return Ok(format_tabular_value(value));
    }

    let mut rendered = Vec::with_capacity(media_items.len());
    for item in &media_items {
        let res = download_tabular_media(
            client,
            item,
            asset_dir,
            asset_cache,
            failed_media,
            prefer_preview,
        )
        .await?;
        if res.error.is_some() {
            rendered.push(format!("image unavailable: {}", item.token));
            continue;
        }
        let label = escape_markdown_link_label(&item.name);
        let rel = res.rel_path.unwrap_or_default();
        if res.is_image {
            rendered.push(format!("![{label}]({rel})"));
        } else {
            rendered.push(format!("[{label}]({rel})"));
        }
    }
    Ok(rendered.join("\n"))
}

pub fn escape_markdown_cell(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "<br>")
}

pub fn build_markdown_table_document(
    title: &str,
    mut rows: Vec<Vec<String>>,
    empty_message: &str,
    note: Option<&str>,
) -> String {
    while rows
        .last()
        .is_some_and(|r| r.iter().all(|c| c.trim().is_empty()))
    {
        rows.pop();
    }
    let max_col = rows
        .iter()
        .filter_map(|r| {
            r.iter()
                .rposition(|c| !c.trim().is_empty())
                .map(|idx| idx + 1)
        })
        .max()
        .unwrap_or(0);

    let mut lines = vec![format!("# {title}"), String::new()];
    if let Some(n) = note {
        lines.push(format!("> {n}"));
        lines.push(String::new());
    }
    if rows.is_empty() || max_col == 0 {
        lines.push(empty_message.to_owned());
        return format!("{}\n", lines.join("\n").trim_end());
    }

    let format_row = |row: &[String]| -> String {
        let cells: Vec<String> = (0..max_col)
            .map(|i| escape_markdown_cell(row.get(i).map(String::as_str).unwrap_or("")))
            .collect();
        format!("| {} |", cells.join(" | "))
    };

    lines.push(format_row(&rows[0]));
    lines.push(format!("| {} |", vec!["---"; max_col].join(" | ")));
    for row in &rows[1..] {
        lines.push(format_row(row));
    }
    format!("{}\n", lines.join("\n").trim_end())
}

pub async fn resolve_bitable_table(
    client: &FeishuClient,
    app_token: &str,
    preferred_table_id: Option<&str>,
) -> Result<(String, String), ApiError> {
    let tables = client
        .fetch_all_pages(
            &format!("bitable/v1/apps/{app_token}/tables"),
            &[],
            100,
            |_, _, _| {},
        )
        .await?;
    if tables.is_empty() {
        return Err(ApiError::message(format!(
            "多维表格 {app_token} 未返回任何数据表"
        )));
    }
    if let Some(pref) = preferred_table_id {
        for t in &tables {
            if t["table_id"].as_str() == Some(pref) {
                let name = t["name"].as_str().unwrap_or(pref).to_owned();
                return Ok((pref.to_owned(), name));
            }
        }
        return Err(ApiError::message(format!(
            "多维表格 {app_token} 不存在数据表 {pref}"
        )));
    }

    if let Ok(app_data) = client
        .get_json(&format!("bitable/v1/apps/{app_token}"), &[])
        .await
    {
        if let Some(default_id) = app_data["app"]["default_table_id"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            for t in &tables {
                if t["table_id"].as_str() == Some(default_id) {
                    let name = t["name"].as_str().unwrap_or(default_id).to_owned();
                    return Ok((default_id.to_owned(), name));
                }
            }
        }
    }

    let first = &tables[0];
    let tid = first["table_id"].as_str().unwrap_or("").to_owned();
    let name = first["name"].as_str().unwrap_or(&tid).to_owned();
    Ok((tid, name))
}

pub async fn collect_bitable_records<F>(
    client: &FeishuClient,
    app_token: &str,
    table_id: &str,
    view_id: Option<&str>,
    on_progress: F,
) -> Result<(Vec<String>, Vec<Value>), ApiError>
where
    F: FnMut(usize, usize, Option<u64>),
{
    let field_items = client
        .fetch_all_pages(
            &format!("bitable/v1/apps/{app_token}/tables/{table_id}/fields"),
            &[],
            100,
            |_, _, _| {},
        )
        .await?;
    let mut field_names = Vec::new();
    for field in &field_items {
        if let Some(name) = field["field_name"].as_str().filter(|s| !s.is_empty()) {
            let owned = name.to_owned();
            if !field_names.contains(&owned) {
                field_names.push(owned);
            }
        }
    }

    let mut base_query = vec![("user_id_type", "open_id".to_owned())];
    if let Some(vid) = view_id.filter(|s| !s.is_empty()) {
        base_query.push(("view_id", vid.to_owned()));
    }
    // Always uses snake_case `page_size`, `page_token`, and `user_id_type`!
    let records = client
        .fetch_all_pages(
            &format!("bitable/v1/apps/{app_token}/tables/{table_id}/records"),
            &base_query,
            500,
            on_progress,
        )
        .await?;

    let mut record_fields = Vec::with_capacity(records.len());
    for rec in records {
        let fields = if rec["fields"].is_object() {
            rec["fields"].clone()
        } else {
            Value::Object(Default::default())
        };
        record_fields.push(fields);
    }

    if field_names.is_empty() {
        if let Some(first_map) = record_fields.first().and_then(Value::as_object) {
            field_names = first_map.keys().cloned().collect();
        }
    }

    Ok((field_names, record_fields))
}

/// Export standalone Bitable to `<output_dir>/<title>/<title>.md`.
#[allow(clippy::too_many_arguments)]
pub async fn export_bitable_to_output_dir<F>(
    client: &FeishuClient,
    app_token: &str,
    table_id: Option<&str>,
    view_id: Option<&str>,
    output_dir: &Path,
    title: &str,
    assigned_paths: &mut HashMap<PathBuf, String>,
    failed_media: &mut usize,
    on_progress: F,
) -> Result<(PathBuf, usize), ApiError>
where
    F: FnMut(usize, usize, Option<u64>),
{
    let (resolved_table_id, table_name) =
        resolve_bitable_table(client, app_token, table_id).await?;
    let (field_names, record_fields) =
        collect_bitable_records(client, app_token, &resolved_table_id, view_id, on_progress)
            .await?;

    let token_key = [
        Some(app_token),
        Some(resolved_table_id.as_str()),
        view_id.filter(|s| !s.is_empty()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(":");

    let output_path =
        resolve_unique_output_path(output_dir, title, &token_key, assigned_paths, ".md");
    assigned_paths.insert(output_path.clone(), token_key);
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| ApiError::message(format!("创建输出目录失败：{e}")))?;
    }

    let document_title = if !title.is_empty() && !table_name.is_empty() && table_name != title {
        format!("{title} / {table_name}")
    } else if !title.is_empty() {
        title.to_owned()
    } else if !table_name.is_empty() {
        table_name
    } else {
        resolved_table_id.clone()
    };

    let asset_dir = output_path.parent().unwrap_or(output_dir).join("images");
    let mut asset_cache = HashMap::new();
    let prefer_preview = AtomicBool::new(false);
    let row_count = record_fields.len();

    let mut md_rows = Vec::with_capacity(row_count + 1);
    if !field_names.is_empty() {
        md_rows.push(field_names.clone());
    }
    for fields in &record_fields {
        client.cancel_token().check()?;
        let mut row = Vec::with_capacity(field_names.len());
        for col_name in &field_names {
            let val = fields.get(col_name).unwrap_or(&Value::Null);
            let cell = render_tabular_cell_value(
                client,
                val,
                &asset_dir,
                &mut asset_cache,
                failed_media,
                &prefer_preview,
            )
            .await?;
            row.push(cell);
        }
        md_rows.push(row);
    }

    let markdown = build_markdown_table_document(
        &document_title,
        md_rows,
        "(empty table)",
        Some(
            "通过多维表格记录读取接口直接生成；file_token 图片会尝试下载，复杂字段已做可读化整理。",
        ),
    );
    fs::write(&output_path, markdown.as_bytes())
        .map_err(|e| ApiError::message(format!("写入多维表格 Markdown 失败：{e}")))?;
    Ok((output_path, row_count))
}

/// Render an embedded DocX bitable block (`block_type == 18`) inline as Markdown.
pub async fn render_embedded_bitable_markdown(
    client: &FeishuClient,
    token: &str,
    max_rows: usize,
) -> Result<String, ApiError> {
    let Some(idx) = token.find("_tbl") else {
        return Ok(format!(
            "<!-- bitable token format unsupported: {token} -->"
        ));
    };
    let app_token = &token[..idx];
    let table_id = &token[idx + 1..];

    let (field_names, records) =
        match collect_bitable_records(client, app_token, table_id, None, |_, _, _| {}).await {
            Ok(res) => res,
            Err(e) if e.cancelled => return Err(e),
            Err(e) => return Ok(format!("<!-- bitable render failed: {token} ({e}) -->")),
        };

    if field_names.is_empty() {
        return Ok(format!("<!-- empty bitable: {token} -->"));
    }

    let truncated = records.len() > max_rows;
    let take_records = if truncated {
        &records[..max_rows]
    } else {
        &records[..]
    };

    let mut lines = vec![
        format!(
            "| {} |",
            field_names
                .iter()
                .map(|n| escape_markdown_cell(n))
                .collect::<Vec<_>>()
                .join(" | ")
        ),
        format!("| {} |", vec!["---"; field_names.len()].join(" | ")),
    ];
    for fields in take_records {
        let cells: Vec<String> = field_names
            .iter()
            .map(|name| {
                let val = fields.get(name).unwrap_or(&Value::Null);
                escape_markdown_cell(&format_tabular_value(val))
            })
            .collect();
        lines.push(format!("| {} |", cells.join(" | ")));
    }
    if truncated {
        lines.push(format!(
            "<!-- bitable rows truncated: showing {max_rows} of {} rows -->",
            records.len()
        ));
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn formats_rich_bitable_cells_cleanly() {
        assert_eq!(
            format_tabular_value(&json!([
                {"text": "设计案", "type": "text"},
                {"text": "示例文档", "link": "https://example.feishu.cn/wiki/abc", "type": "url"}
            ])),
            "设计案[示例文档](https://example.feishu.cn/wiki/abc)"
        );
        assert_eq!(
            format_tabular_value(&json!([{"id": "ou_1", "name": "示例用户"}])),
            "示例用户"
        );
        assert_eq!(
            format_tabular_value(&json!(["标签A", "标签B"])),
            "标签A, 标签B"
        );
    }
}
