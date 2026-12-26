//! Feishu Spreadsheet (电子表格) exporter:
//! 1. Attempts official `drive/v1/export_tasks` -> `.xlsx`, fail-fast on terminal `job_status` (110/122),
//!    then converts `.xlsx` natively via XwX Deck's Rust `excel.rs` engine!
//! 2. On permission error, automatically falls back to direct-read Markdown (merging raw media `fileToken`
//!    and `FormattedValue` + `FormattedString` cells) with automatic `403` -> `preview_download` media fallback.
use super::api::{ApiError, FeishuClient};
use super::bitable::{
    build_markdown_table_document, contains_tabular_media, render_tabular_cell_value,
};
use super::parsing::{
    build_markdown_link, column_letter, resolve_unique_output_path, sanitize_filename,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct SheetInfo {
    pub sheet_id: String,
    pub title: String,
    pub hidden: bool,
    pub row_count: usize,
    pub col_count: usize,
}

#[derive(Clone, Debug)]
pub struct SheetExportOutcome {
    pub output_path: PathBuf,
    pub weak_fallback: bool,
    pub sheet_count: usize,
    pub failed_media_count: usize,
}

pub async fn export_sheet_via_export_task(
    client: &FeishuClient,
    spreadsheet_token: &str,
    timeout_secs: u64,
) -> Result<Vec<u8>, ApiError> {
    let created = client
        .post_json(
            "drive/v1/export_tasks",
            &json!({
                "token": spreadsheet_token,
                "type": "sheet",
                "file_extension": "xlsx",
            }),
        )
        .await?;
    let ticket = created["ticket"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::message("创建电子表格导出任务成功，但未返回 ticket"))?
        .to_owned();

    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    while Instant::now() < deadline {
        client.cancel_token().check()?;
        let task = client
            .get_json(
                &format!("drive/v1/export_tasks/{ticket}"),
                &[("token", spreadsheet_token.to_owned())],
            )
            .await?;
        let result = &task["result"];
        if let Some(file_token) = result["file_token"].as_str().filter(|s| !s.is_empty()) {
            let (bytes, _) = client
                .get_bytes(
                    &format!("drive/v1/export_tasks/file/{file_token}/download"),
                    &[],
                )
                .await?;
            return Ok(bytes);
        }
        if let Some(job_status) = result["job_status"].as_i64() {
            // 0 = success, 1 = initializing, 2 = processing; any other value is terminal failure.
            if !matches!(job_status, 0..=2) {
                let err_msg = result["job_error_msg"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("export_task failed with job_status={job_status}"));
                let http_status = if matches!(job_status, 110 | 122) {
                    Some(403)
                } else {
                    None
                };
                return Err(ApiError::api(http_status, Some(job_status), err_msg));
            }
        }
        client.cancel_token().sleep(Duration::from_secs(1)).await?;
    }

    Err(ApiError::message(format!(
        "电子表格导出任务超时（ticket={ticket}）"
    )))
}

async fn resolve_export_sheets(
    client: &FeishuClient,
    spreadsheet_token: &str,
    sheet_id: Option<&str>,
) -> Result<Vec<SheetInfo>, ApiError> {
    let data = client
        .get_json(
            &format!("sheets/v3/spreadsheets/{spreadsheet_token}/sheets/query"),
            &[],
        )
        .await?;
    let raw_sheets = data["sheets"].as_array().ok_or_else(|| {
        ApiError::message(format!("电子表格 {spreadsheet_token} 未返回工作表列表"))
    })?;

    let mut sheets: Vec<SheetInfo> = raw_sheets
        .iter()
        .map(|s| SheetInfo {
            sheet_id: s["sheet_id"].as_str().unwrap_or("").to_owned(),
            title: s["title"].as_str().unwrap_or("").to_owned(),
            hidden: s["hidden"].as_bool().unwrap_or(false),
            row_count: s["grid_properties"]["row_count"].as_u64().unwrap_or(0) as usize,
            col_count: s["grid_properties"]["column_count"].as_u64().unwrap_or(0) as usize,
        })
        .collect();

    if let Some(target_id) = sheet_id.filter(|s| !s.is_empty()) {
        sheets.retain(|s| s.sheet_id == target_id);
        if sheets.is_empty() {
            return Err(ApiError::message(format!(
                "电子表格 {spreadsheet_token} 不存在工作表 {target_id}"
            )));
        }
    }

    sheets.retain(|s| !s.hidden);
    if sheets.is_empty() {
        return Err(ApiError::message(format!(
            "电子表格 {spreadsheet_token} 不存在可导出的可见工作表"
        )));
    }
    Ok(sheets)
}

fn merge_sheet_cell_values(raw_rows: &[Value], text_rows: &[Value]) -> Vec<Vec<Value>> {
    let row_count = raw_rows.len().max(text_rows.len());
    let mut merged = Vec::with_capacity(row_count);
    for r in 0..row_count {
        let raw_row = raw_rows.get(r).and_then(Value::as_array);
        let text_row = text_rows.get(r).and_then(Value::as_array);
        let col_count = raw_row
            .map_or(0, Vec::len)
            .max(text_row.map_or(0, Vec::len));
        let mut row = Vec::with_capacity(col_count);
        for c in 0..col_count {
            let rv = raw_row.and_then(|v| v.get(c)).unwrap_or(&Value::Null);
            let tv = text_row.and_then(|v| v.get(c)).unwrap_or(&Value::Null);
            if contains_tabular_media(rv) {
                row.push(rv.clone());
            } else {
                row.push(tv.clone());
            }
        }
        merged.push(row);
    }
    merged
}

async fn read_sheet_values_chunked(
    client: &FeishuClient,
    spreadsheet_token: &str,
    sheet: &SheetInfo,
    extra_query: &[(&str, &str)],
) -> Result<Vec<Value>, ApiError> {
    if sheet.row_count == 0 || sheet.col_count == 0 {
        return Ok(vec![]);
    }
    // Cap absurdly huge empty trailing sheets safely while reading in chunks of 2000 rows
    // to stay well under Feishu's 10 MB per-request response limit.
    let end_col = column_letter(sheet.col_count);
    let max_row = sheet.row_count.min(20_000);
    let chunk_size = 2_000usize;
    let mut all_rows = Vec::new();

    let mut start = 1usize;
    while start <= max_row {
        client.cancel_token().check()?;
        let end = (start + chunk_size - 1).min(max_row);
        let range = format!("{}!A{start}:{end_col}{end}", sheet.sheet_id);
        let query: Vec<(&str, String)> = extra_query
            .iter()
            .map(|(k, v)| (*k, (*v).to_owned()))
            .collect();
        let data = client
            .get_json(
                &format!("sheets/v2/spreadsheets/{spreadsheet_token}/values/{range}"),
                &query,
            )
            .await?;
        let chunk_rows = data["valueRange"]["values"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let non_empty_in_chunk = chunk_rows.iter().any(|r| {
            r.as_array().is_some_and(|cells| {
                cells
                    .iter()
                    .any(|c| !c.is_null() && c.as_str().is_none_or(|s| !s.trim().is_empty()))
            })
        });
        all_rows.extend(chunk_rows);
        if !non_empty_in_chunk && start > 2_000 {
            break;
        }
        start = end + 1;
    }

    Ok(all_rows)
}

async fn export_single_sheet_direct_markdown(
    client: &FeishuClient,
    spreadsheet_token: &str,
    sheet: &SheetInfo,
    sheet_output_dir: &Path,
    failed_media: &mut usize,
    prefer_preview: &AtomicBool,
) -> Result<String, ApiError> {
    let merged = if sheet.row_count == 0 || sheet.col_count == 0 {
        vec![]
    } else {
        // Pass 1 (raw): preserves embedded cell image `fileToken` objects.
        // Pass 2 (formatted): evaluates formulas (e.g. COUNTIFS) and formats date serials cleanly.
        let raw_rows = read_sheet_values_chunked(client, spreadsheet_token, sheet, &[]).await?;
        let text_rows = read_sheet_values_chunked(
            client,
            spreadsheet_token,
            sheet,
            &[
                ("valueRenderOption", "FormattedValue"),
                ("dateTimeRenderOption", "FormattedString"),
            ],
        )
        .await?;
        merge_sheet_cell_values(&raw_rows, &text_rows)
    };

    let asset_dir = sheet_output_dir.join("images");
    let mut asset_cache = HashMap::new();
    let mut rendered_rows = Vec::with_capacity(merged.len());
    for row in &merged {
        client.cancel_token().check()?;
        let mut out_row = Vec::with_capacity(row.len());
        for cell in row {
            let text = render_tabular_cell_value(
                client,
                cell,
                &asset_dir,
                &mut asset_cache,
                failed_media,
                prefer_preview,
            )
            .await?;
            out_row.push(text);
        }
        rendered_rows.push(out_row);
    }

    let heading = if sheet.title.is_empty() {
        sheet.sheet_id.as_str()
    } else {
        sheet.title.as_str()
    };
    Ok(build_markdown_table_document(
        heading,
        rendered_rows,
        "(empty sheet)",
        Some("通过飞书表格读取接口直接生成；file_token 图片会尝试下载，未包含批注、合并单元格和格式信息。"),
    ))
}

fn write_or_merge_workbook_index(
    workbook_md: &Path,
    display_title: &str,
    entries: &[(String, String)],
) -> Result<(), ApiError> {
    let mut existing_bullets: Vec<String> = Vec::new();
    if let Ok(prev) = fs::read_to_string(workbook_md) {
        for line in prev.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("- [") && !existing_bullets.iter().any(|b| b == trimmed) {
                existing_bullets.push(trimmed.to_owned());
            }
        }
    }
    for (label, rel) in entries {
        let bullet = format!("- {}", build_markdown_link(label, rel));
        if !existing_bullets.iter().any(|b| b == &bullet) {
            existing_bullets.push(bullet);
        }
    }
    let mut index_lines = vec![format!("# {display_title}"), String::new()];
    index_lines.extend(existing_bullets);
    index_lines.push(String::new());
    fs::write(workbook_md, index_lines.join("\n").as_bytes())
        .map_err(|e| ApiError::message(format!("写入表格目录页失败：{e}")))
}

/// Export standalone Feishu Spreadsheet to `<output_dir>/<title>/<title>.md`.
pub async fn export_sheet_to_output_dir(
    client: &FeishuClient,
    spreadsheet_token: &str,
    sheet_id: Option<&str>,
    output_dir: &Path,
    title: &str,
    assigned_paths: &mut HashMap<PathBuf, String>,
) -> Result<SheetExportOutcome, ApiError> {
    let display_title = if title.trim().is_empty() {
        spreadsheet_token
    } else {
        title
    };

    // 1. Try official `.xlsx` export task first, converting locally with XwX Deck's Rust excel engine!
    match export_sheet_via_export_task(client, spreadsheet_token, 120).await {
        Ok(xlsx_bytes) => {
            let md_path = resolve_unique_output_path(
                output_dir,
                display_title,
                spreadsheet_token,
                assigned_paths,
                ".md",
            );
            assigned_paths.insert(md_path.clone(), spreadsheet_token.to_owned());
            let folder = md_path.parent().unwrap_or(output_dir);
            fs::create_dir_all(folder)
                .map_err(|e| ApiError::message(format!("创建表格目录失败：{e}")))?;
            let xlsx_path = md_path.with_extension("xlsx");
            fs::write(&xlsx_path, &xlsx_bytes)
                .map_err(|e| ApiError::message(format!("写入导出 xlsx 失败：{e}")))?;

            let xlsx_clone = xlsx_path.clone();
            let md_clone = md_path.clone();
            let converted = tokio::task::spawn_blocking(move || {
                crate::xlsx::convert_xlsx_to_markdown(&xlsx_clone, &md_clone)
            })
            .await
            .map_err(|e| ApiError::message(format!("表格转换线程失败：{e}")))?;

            match converted {
                Ok((sheet_count, _rows, _imgs, _warnings)) => {
                    // Remove intermediate xlsx once Markdown + assets are cleanly generated.
                    let _ = fs::remove_file(&xlsx_path);
                    return Ok(SheetExportOutcome {
                        output_path: md_path,
                        weak_fallback: false,
                        sheet_count,
                        failed_media_count: 0,
                    });
                }
                Err(_) => {
                    // Keep the .xlsx if conversion hit an exotic workbook quirk, and fall back to direct read.
                    let _ = fs::remove_file(&xlsx_path);
                }
            }
        }
        Err(e) if e.cancelled => return Err(e),
        Err(e) if !e.should_fallback_export_task() => return Err(e),
        Err(_fallback_err) => {
            let sheets = resolve_export_sheets(client, spreadsheet_token, sheet_id).await?;
            let workbook_md = resolve_unique_output_path(
                output_dir,
                display_title,
                spreadsheet_token,
                assigned_paths,
                ".md",
            );
            assigned_paths.insert(workbook_md.clone(), spreadsheet_token.to_owned());
            let folder = workbook_md.parent().unwrap_or(output_dir);
            fs::create_dir_all(folder)
                .map_err(|e| ApiError::message(format!("创建表格目录失败：{e}")))?;

            let mut failed_media = 0usize;
            let prefer_preview = AtomicBool::new(false);
            let mut entries = Vec::with_capacity(sheets.len());
            for (idx, sheet) in sheets.iter().enumerate() {
                let raw_name = if !sheet.title.is_empty() {
                    sheet.title.as_str()
                } else if !sheet.sheet_id.is_empty() {
                    sheet.sheet_id.as_str()
                } else {
                    "Sheet"
                };
                let safe_name = if raw_name == "Sheet" {
                    format!("Sheet{}", idx + 1)
                } else {
                    sanitize_filename(raw_name)
                };
                let sheet_dir = folder.join(&safe_name);
                fs::create_dir_all(&sheet_dir)
                    .map_err(|e| ApiError::message(format!("创建子工作表目录失败：{e}")))?;
                let md_text = export_single_sheet_direct_markdown(
                    client,
                    spreadsheet_token,
                    sheet,
                    &sheet_dir,
                    &mut failed_media,
                    &prefer_preview,
                )
                .await?;
                let sheet_md_path = sheet_dir.join(format!("{safe_name}.md"));
                fs::write(&sheet_md_path, md_text.as_bytes())
                    .map_err(|e| ApiError::message(format!("写入子工作表失败：{e}")))?;
                entries.push((
                    if sheet.title.is_empty() {
                        safe_name.clone()
                    } else {
                        sheet.title.clone()
                    },
                    format!("{safe_name}/{safe_name}.md"),
                ));
            }

            write_or_merge_workbook_index(&workbook_md, display_title, &entries)?;

            return Ok(SheetExportOutcome {
                output_path: workbook_md,
                weak_fallback: true,
                sheet_count: sheets.len(),
                failed_media_count: failed_media,
            });
        }
    }

    // Fallback path if local xlsx conversion failed after export_task download
    let sheets = resolve_export_sheets(client, spreadsheet_token, sheet_id).await?;
    let workbook_md = resolve_unique_output_path(
        output_dir,
        display_title,
        spreadsheet_token,
        assigned_paths,
        ".md",
    );
    assigned_paths.insert(workbook_md.clone(), spreadsheet_token.to_owned());
    let folder = workbook_md.parent().unwrap_or(output_dir);
    fs::create_dir_all(folder).map_err(|e| ApiError::message(format!("创建表格目录失败：{e}")))?;
    let mut failed_media = 0usize;
    let prefer_preview = AtomicBool::new(false);
    let mut entries = Vec::with_capacity(sheets.len());
    for (idx, sheet) in sheets.iter().enumerate() {
        let fallback_name = format!("Sheet{}", idx + 1);
        let safe_name = sanitize_filename(if !sheet.title.is_empty() {
            sheet.title.as_str()
        } else {
            &fallback_name
        });
        let sheet_dir = folder.join(&safe_name);
        fs::create_dir_all(&sheet_dir)
            .map_err(|e| ApiError::message(format!("创建子工作表目录失败：{e}")))?;
        let md_text = export_single_sheet_direct_markdown(
            client,
            spreadsheet_token,
            sheet,
            &sheet_dir,
            &mut failed_media,
            &prefer_preview,
        )
        .await?;
        fs::write(
            sheet_dir.join(format!("{safe_name}.md")),
            md_text.as_bytes(),
        )
        .map_err(|e| ApiError::message(format!("写入子工作表失败：{e}")))?;
        entries.push((
            if sheet.title.is_empty() {
                safe_name.clone()
            } else {
                sheet.title.clone()
            },
            format!("{safe_name}/{safe_name}.md"),
        ));
    }
    write_or_merge_workbook_index(&workbook_md, display_title, &entries)?;
    Ok(SheetExportOutcome {
        output_path: workbook_md,
        weak_fallback: true,
        sheet_count: sheets.len(),
        failed_media_count: failed_media,
    })
}

/// Render an embedded DocX sheet block (`block_type == 30`, token = `<spreadsheet_token>_<sheet_id>`).
pub async fn render_embedded_sheet_markdown(
    client: &FeishuClient,
    token: &str,
    image_dir: Option<&Path>,
    prefer_preview: &AtomicBool,
) -> Result<String, ApiError> {
    let Some((spreadsheet_token, sheet_id)) = token.rsplit_once('_') else {
        return Ok(format!("<!-- sheet: {token} -->"));
    };
    let sheets = match resolve_export_sheets(client, spreadsheet_token, Some(sheet_id)).await {
        Ok(s) => s,
        Err(e) if e.cancelled => return Err(e),
        Err(e) => return Ok(format!("<!-- sheet render failed: {token} ({e}) -->")),
    };
    let Some(sheet) = sheets.first() else {
        return Ok(format!("<!-- empty sheet: {token} -->"));
    };
    let parent_dir = image_dir
        .and_then(Path::parent)
        .unwrap_or_else(|| Path::new("."));
    let mut failed = 0usize;
    match export_single_sheet_direct_markdown(
        client,
        spreadsheet_token,
        sheet,
        parent_dir,
        &mut failed,
        prefer_preview,
    )
    .await
    {
        Ok(md) => Ok(md),
        Err(e) if e.cancelled => Err(e),
        Err(e) => Ok(format!("<!-- sheet render failed: {token} ({e}) -->")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::CancelToken;
    use crate::auth::{self, CachedTokenEntry, ResolvedCredentials};
    use crate::parsing::parse_query_params;
    use axum::{http::Uri, routing::get, Router};
    use std::sync::Arc;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn sheet_direct_read_uses_formatted_value_and_downloads_embedded_image_via_preview() {
        let app = Router::new()
            .route(
                "/sheets/v3/spreadsheets/sht_1/sheets/query",
                get(|| async {
                    (
                        [("content-type", "application/json")],
                        json!({
                            "code": 0,
                            "data": {"sheets": [{"sheet_id": "s1", "title": "配置表", "hidden": false, "grid_properties": {"row_count": 2, "column_count": 3}}]}
                        })
                        .to_string(),
                    )
                }),
            )
            .route(
                "/sheets/v2/spreadsheets/sht_1/values/s1!A1:C2",
                get(|uri: Uri| async move {
                    let q = parse_query_params(&uri.to_string());
                    let body = if q.get("valueRenderOption").map(String::as_str) == Some("FormattedValue")
                    {
                        assert_eq!(
                            q.get("dateTimeRenderOption").map(String::as_str),
                            Some("FormattedString")
                        );
                        json!({
                            "code": 0,
                            "data": {"valueRange": {"values": [
                                ["指标", "统计", "示意图"],
                                ["总鱼种", "90", ""]
                            ]}}
                        })
                    } else {
                        json!({
                            "code": 0,
                            "data": {"valueRange": {"values": [
                                ["指标", "统计", "示意图"],
                                ["总鱼种", "=COUNTIFS(A2:A99,\">0\")", {"type": "embed-image", "fileToken": "img_tok_1", "width": 100, "height": 100}]
                            ]}}
                        })
                    };
                    ([("content-type", "application/json")], body.to_string())
                }),
            )
            .route(
                "/drive/v1/medias/img_tok_1/download",
                get(|| async {
                    (
                        axum::http::StatusCode::FORBIDDEN,
                        [("content-type", "application/json")],
                        r#"{"code":1069902,"msg":"forbidden"}"#,
                    )
                }),
            )
            .route(
                "/drive/v1/medias/img_tok_1/preview_download",
                get(|uri: Uri| async move {
                    let q = parse_query_params(&uri.to_string());
                    assert_eq!(q.get("preview_type").map(String::as_str), Some("16"));
                    (
                        axum::http::StatusCode::OK,
                        [("content-type", "image/png")],
                        b"\x89PNG\r\n\x1a\n".to_vec(),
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
        let img_dir = tmp.path().join("images");
        let prefer_preview = AtomicBool::new(false);
        let md =
            render_embedded_sheet_markdown(&client, "sht_1_s1", Some(&img_dir), &prefer_preview)
                .await
                .unwrap();
        assert!(
            md.contains("| 总鱼种 | 90 |"),
            "formula must be evaluated via FormattedValue: {md}"
        );
        assert!(
            !md.contains("COUNTIFS"),
            "raw formula source must not leak into Markdown"
        );
        assert!(
            md.contains("![img_tok_1](images/img_tok_1_img_tok_.png)"),
            "embedded image must download via preview_download: {md}"
        );
        assert!(img_dir.join("img_tok_1_img_tok_.png").is_file());
        server.abort();
    }
}
