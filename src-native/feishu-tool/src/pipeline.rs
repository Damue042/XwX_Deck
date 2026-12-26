//! Feishu recursive export orchestrator strictly following `docs/feishu-markdown-export-design.md`:
//! 1. Root Wiki left-sidebar subtree (`include_wiki_children = true` by default) is completely decoupled
//!    from external body-link recursion (`max_depth = Some(0)` by default).
//! 2. `include_wiki_children` applies ONLY to the user's root Wiki subtree, never to external crawled links.
//! 3. Write-first crash/cancel safety: each Markdown doc is flushed to disk immediately after rendering its
//!    own body & images; link rewriting updates the `.md` atomically in place afterwards.
//! 4. Dual-key path aliases (`wiki:<node_token>` + object key `docx:`/`sheet:`/`bitable:`) are registered
//!    for every tree node BEFORE unified tree-wide relative link rewriting.
use super::api::{ApiError, FeishuClient};
use super::bitable::export_bitable_to_output_dir;
use super::compact::{compact_directory, CompactionStats};
use super::docx::{export_document_to_markdown, DocxRenderState};
use super::parsing::{
    annotate_remote_mindnote_links, build_markdown_link, encode_markdown_link_destination,
    escape_markdown_link_label, extract_host, extract_last_path_segment, has_url_fragment,
    parse_source, relative_path_posix, resolve_unique_output_path, ParsedSource,
    MARKDOWN_FEISHU_LINK_RE,
};
use super::sheet::export_sheet_to_output_dir;
use super::vlm::{process_directory_vlm, VlmMode, VlmStats, VlmTarget};
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

static IMAGE_UNAVAILABLE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)\[image unavailable: (?P<token>[^\]]+)\]\s*\r?\n<!-- (?P<reason>.*?) -->\s*")
        .expect("image unavailable regex")
});
static HTTP_STATUS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)HTTP\s+(\d+)").expect("http status regex"));
static MULTI_NL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\n{3,}").expect("multi nl regex"));

pub type ProgressSink = Arc<dyn Fn(Value) + Send + Sync>;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceDescriptor {
    pub key: String,
    pub kind: String, // "wiki" | "docx" | "sheet" | "bitable"
    pub token: String,
    pub title: String,
    pub wiki_node_token: Option<String>,
    pub document_id: Option<String>,
    pub app_token: Option<String>,
    pub table_id: Option<String>,
    pub view_id: Option<String>,
    pub sheet_id: Option<String>,
    pub space_id: Option<String>,
    pub has_child: bool,
    pub host: String,
}

impl SourceDescriptor {
    /// All canonical keys that can refer to this resource in Feishu Markdown links
    /// (`wiki:<node_token>` AND the underlying `docx:` / `sheet:` / `bitable:` object key).
    pub fn alias_keys(&self) -> Vec<String> {
        let mut keys = vec![self.key.clone()];
        if let Some(wk) = &self.wiki_node_token {
            let wk_key = format!("wiki:{wk}");
            if !keys.contains(&wk_key) {
                keys.push(wk_key);
            }
        }
        if let Some(doc_id) = &self.document_id {
            let k = format!("docx:{doc_id}");
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
        if self.kind == "sheet" {
            let k_simple = format!("sheet:{}", self.token);
            let k_whole = format!("sheet:{}:", self.token);
            if !keys.contains(&k_simple) {
                keys.push(k_simple);
            }
            if !keys.contains(&k_whole) {
                keys.push(k_whole);
            }
        }
        if self.kind == "bitable" {
            let app = self.app_token.as_deref().unwrap_or(&self.token);
            let k_simple = format!("base:{app}");
            let k_bt = format!("bitable:{app}::");
            if !keys.contains(&k_simple) {
                keys.push(k_simple);
            }
            if !keys.contains(&k_bt) {
                keys.push(k_bt);
            }
        }
        keys
    }
}

#[derive(Clone, Debug)]
pub struct ExportOptions {
    /// Max recursion depth for external body reference links (`Some(0)` = do not crawl links outside root wiki tree; `None` = unlimited).
    pub max_depth: Option<usize>,
    /// Export the root wiki node's left-sidebar subtree (`true` by default; decoupled from `max_depth`).
    pub include_wiki_children: bool,
    pub compact_sheet: bool,
    pub compact_whiteboard: bool,
    pub vlm_mode: VlmMode,
    pub vlm_target: Option<VlmTarget>,
    pub vlm_model: String,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            max_depth: Some(3),
            include_wiki_children: true,
            compact_sheet: true,
            compact_whiteboard: true,
            vlm_mode: VlmMode::None,
            vlm_target: None,
            vlm_model: String::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionWarningItem {
    pub label: String,
    pub url: String,
    pub error_code: Option<i64>,
    pub reason: String,
    pub action: String,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSummary {
    pub exported_docs: usize,
    pub exported_sheets: usize,
    pub exported_bitables: usize,
    pub downloaded_images: usize,
    pub weak_fallback_docs: Vec<String>,
    pub permission_warnings: Vec<PermissionWarningItem>,
    pub failed_image_count: usize,
    pub compaction: CompactionStats,
    pub vlm: VlmStats,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SingleRootExportResult {
    pub source: String,
    pub title: String,
    pub kind: String,
    pub ok: bool,
    pub output_path: Option<String>,
    pub output_dir: String,
    pub error: Option<String>,
    pub summary: ExportSummary,
}

struct PendingTreeDoc {
    owner_key: String,
    alias_keys: Vec<String>,
    output_path: PathBuf,
    markdown: String,
}

struct ExportState {
    max_depth: Option<usize>,
    include_wiki_children: bool,
    output_paths: HashMap<String, PathBuf>,
    assigned_paths: HashMap<PathBuf, String>,
    in_progress: HashSet<String>,
    depth_skipped: HashSet<String>,
    docx_state: DocxRenderState,
    permission_by_owner: HashMap<String, Vec<PermissionWarningItem>>,
    pending_tree_docs: Vec<PendingTreeDoc>,
    root_output_path: Option<PathBuf>,
    root_title: Option<String>,
    summary: ExportSummary,
    progress: ProgressSink,
    root_index: usize,
    job_id: String,
}

impl ExportState {
    fn emit_log(&self, phase: &str, message: impl Into<String>) {
        let msg = message.into();
        let mut payload = json!({
            "jobId": self.job_id,
            "sourceIndex": self.root_index,
            "phase": phase,
            "message": msg,
            "exportedDocs": self.summary.exported_docs + self.summary.exported_sheets + self.summary.exported_bitables,
        });
        if let Some(title) = &self.root_title {
            payload["rootTitle"] = json!(title);
        }
        (self.progress)(payload);
    }

    fn register_output_aliases(&mut self, desc: &SourceDescriptor, path: &Path) {
        for key in desc.alias_keys() {
            self.output_paths
                .entry(key)
                .or_insert_with(|| path.to_path_buf());
        }
        // Always ensure primary key points to the exact path.
        self.output_paths
            .insert(desc.key.clone(), path.to_path_buf());
    }

    fn lookup_known_output(&self, desc: &SourceDescriptor) -> Option<PathBuf> {
        if let Some(p) = self.output_paths.get(&desc.key) {
            return Some(p.clone());
        }
        if let Some(wk) = &desc.wiki_node_token {
            if let Some(p) = self.output_paths.get(&format!("wiki:{wk}")) {
                return Some(p.clone());
            }
        }
        if desc.kind == "sheet" && desc.sheet_id.is_some() {
            if let Some(whole) = self.output_paths.get(&format!("sheet:{}:", desc.token)) {
                return Some(whole.clone());
            }
        }
        None
    }

    fn lookup_link_target(&self, kind: &str, token: &str, url: &str) -> Option<PathBuf> {
        let simple = format!("{kind}:{token}");
        if let Some(p) = self.output_paths.get(&simple) {
            return Some(p.clone());
        }
        match kind {
            "sheets" => {
                if let Ok(ParsedSource::Sheet {
                    spreadsheet_token,
                    sheet_id,
                }) = parse_source(url)
                {
                    let exact = format!(
                        "sheet:{}:{}",
                        spreadsheet_token,
                        sheet_id.as_deref().unwrap_or("")
                    );
                    if let Some(p) = self.output_paths.get(&exact) {
                        return Some(p.clone());
                    }
                    if let Some(p) = self
                        .output_paths
                        .get(&format!("sheet:{spreadsheet_token}:"))
                    {
                        return Some(p.clone());
                    }
                    if let Some(p) = self.output_paths.get(&format!("sheet:{spreadsheet_token}")) {
                        return Some(p.clone());
                    }
                }
            }
            "base" => {
                if let Ok(ParsedSource::Base {
                    app_token,
                    table_id,
                    view_id,
                }) = parse_source(url)
                {
                    let exact = format!(
                        "bitable:{}:{}:{}",
                        app_token,
                        table_id.as_deref().unwrap_or(""),
                        view_id.as_deref().unwrap_or("")
                    );
                    if let Some(p) = self.output_paths.get(&exact) {
                        return Some(p.clone());
                    }
                    if let Some(p) = self.output_paths.get(&format!("bitable:{app_token}::")) {
                        return Some(p.clone());
                    }
                    if let Some(p) = self.output_paths.get(&format!("base:{app_token}")) {
                        return Some(p.clone());
                    }
                }
            }
            _ => {}
        }
        None
    }

    fn record_permission_warning(&mut self, owner_key: &str, item: PermissionWarningItem) {
        let list = self
            .permission_by_owner
            .entry(owner_key.to_owned())
            .or_default();
        let dup = list
            .iter()
            .any(|x| x.label == item.label && x.url == item.url && x.reason == item.reason);
        if !dup {
            list.push(item.clone());
            self.summary.permission_warnings.push(item);
        }
    }
}

fn atomic_write_markdown(path: &Path, content: &str) -> Result<(), ApiError> {
    let parent = path
        .parent()
        .ok_or_else(|| ApiError::message("无效 Markdown 输出路径"))?;
    fs::create_dir_all(parent).map_err(|e| ApiError::message(format!("创建输出目录失败：{e}")))?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .map_err(|e| ApiError::message(format!("创建临时 Markdown 文件失败：{e}")))?;
    tmp.write_all(content.as_bytes())
        .map_err(|e| ApiError::message(format!("写入 Markdown 文件失败：{e}")))?;
    tmp.as_file()
        .sync_all()
        .map_err(|e| ApiError::message(format!("同步 Markdown 文件失败：{e}")))?;
    tmp.persist(path)
        .map_err(|e| ApiError::message(format!("更新 Markdown 文件失败：{}", e.error)))?;
    Ok(())
}

pub async fn resolve_source_descriptor(
    client: &FeishuClient,
    raw_source: &str,
) -> Result<SourceDescriptor, ApiError> {
    let host = extract_host(raw_source);
    let parsed = parse_source(raw_source).map_err(ApiError::message)?;
    match parsed {
        ParsedSource::Docx { token } => {
            let data = client
                .get_json(&format!("docx/v1/documents/{token}"), &[])
                .await?;
            let title = data["document"]["title"].as_str().unwrap_or("").to_owned();
            Ok(SourceDescriptor {
                key: format!("docx:{token}"),
                kind: "docx".into(),
                token: token.clone(),
                title,
                wiki_node_token: None,
                document_id: Some(token),
                app_token: None,
                table_id: None,
                view_id: None,
                sheet_id: None,
                space_id: None,
                has_child: false,
                host,
            })
        }
        ParsedSource::Base {
            app_token,
            table_id,
            view_id,
        } => {
            let data = client
                .get_json(&format!("bitable/v1/apps/{app_token}"), &[])
                .await?;
            let title = data["app"]["name"].as_str().unwrap_or("").to_owned();
            let key = format!(
                "bitable:{}:{}:{}",
                app_token,
                table_id.as_deref().unwrap_or(""),
                view_id.as_deref().unwrap_or("")
            );
            Ok(SourceDescriptor {
                key,
                kind: "bitable".into(),
                token: app_token.clone(),
                title,
                wiki_node_token: None,
                document_id: None,
                app_token: Some(app_token),
                table_id,
                view_id,
                sheet_id: None,
                space_id: None,
                has_child: false,
                host,
            })
        }
        ParsedSource::Sheet {
            spreadsheet_token,
            sheet_id,
        } => {
            let data = client
                .get_json(&format!("sheets/v3/spreadsheets/{spreadsheet_token}"), &[])
                .await?;
            let title = data["spreadsheet"]["title"]
                .as_str()
                .unwrap_or("")
                .to_owned();
            let key = format!(
                "sheet:{}:{}",
                spreadsheet_token,
                sheet_id.as_deref().unwrap_or("")
            );
            Ok(SourceDescriptor {
                key,
                kind: "sheet".into(),
                token: spreadsheet_token,
                title,
                wiki_node_token: None,
                document_id: None,
                app_token: None,
                table_id: None,
                view_id: None,
                sheet_id,
                space_id: None,
                has_child: false,
                host,
            })
        }
        ParsedSource::Wiki {
            wiki_token,
            table_id,
            view_id,
            sheet_id,
        } => {
            let data = client
                .get_json(
                    "wiki/v2/spaces/get_node",
                    &[
                        ("token", wiki_token.clone()),
                        ("obj_type", "wiki".to_owned()),
                    ],
                )
                .await?;
            let node = &data["node"];
            let obj_token = node["obj_token"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ApiError::message("wiki 节点未返回可导出的 obj_token"))?
                .to_owned();
            let obj_type = node["obj_type"].as_str().unwrap_or("");
            let title = node["title"].as_str().unwrap_or("").to_owned();
            let space_id = node["space_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let has_child = node["has_child"].as_bool().unwrap_or(false);

            match obj_type {
                "mindnote" => Err(ApiError::message("独立脑图节点暂不支持导出")),
                "bitable" => Ok(SourceDescriptor {
                    key: format!(
                        "bitable:{}:{}:{}",
                        obj_token,
                        table_id.as_deref().unwrap_or(""),
                        view_id.as_deref().unwrap_or("")
                    ),
                    kind: "bitable".into(),
                    token: obj_token.clone(),
                    title,
                    wiki_node_token: Some(wiki_token),
                    document_id: None,
                    app_token: Some(obj_token),
                    table_id,
                    view_id,
                    sheet_id: None,
                    space_id,
                    has_child,
                    host,
                }),
                "sheet" => Ok(SourceDescriptor {
                    key: format!("sheet:{}:{}", obj_token, sheet_id.as_deref().unwrap_or("")),
                    kind: "sheet".into(),
                    token: obj_token,
                    title,
                    wiki_node_token: Some(wiki_token),
                    document_id: None,
                    app_token: None,
                    table_id: None,
                    view_id: None,
                    sheet_id,
                    space_id,
                    has_child,
                    host,
                }),
                "docx" => Ok(SourceDescriptor {
                    key: format!("wiki:{wiki_token}"),
                    kind: "wiki".into(),
                    token: wiki_token.clone(),
                    title,
                    wiki_node_token: Some(wiki_token),
                    document_id: Some(obj_token),
                    app_token: None,
                    table_id: None,
                    view_id: None,
                    sheet_id: None,
                    space_id,
                    has_child,
                    host,
                }),
                other => Err(ApiError::message(format!(
                    "wiki 节点类型 {other} 不是 docx、bitable 或 sheet，暂不支持导出"
                ))),
            }
        }
    }
}

/// Export a source node:
/// - When `in_root_wiki_tree == true`: exports the node, IMMEDIATELY writes initial `.md` to disk,
///   expands its left-sidebar wiki children (if `include_wiki_children == true`, decoupled from `max_depth`),
///   and queues Markdown docs for unified Phase-2 relative link rewriting once the full tree is registered.
/// - When `in_root_wiki_tree == false` (crawling an external body reference link): NEVER expands left-sidebar
///   wiki subtrees; writes initial `.md` immediately, then rewrites external links up to `max_depth` and updates in place.
type ExportSourceFuture<'a> = std::pin::Pin<
    Box<
        dyn std::future::Future<Output = Result<(PathBuf, SourceDescriptor), ApiError>> + Send + 'a,
    >,
>;

fn export_source_boxed<'a>(
    client: &'a FeishuClient,
    source: &'a str,
    output_dir: &'a Path,
    in_root_wiki_tree: bool,
    ext_depth: usize,
    tree_level: usize,
    state: &'a mut ExportState,
) -> ExportSourceFuture<'a> {
    Box::pin(async move {
        client.cancel_token().check()?;
        let desc = resolve_source_descriptor(client, source).await?;
        let source_key = desc.key.clone();

        if let Some(existing) = state.lookup_known_output(&desc) {
            state.register_output_aliases(&desc, &existing);
            return Ok((existing, desc));
        }

        if state.in_progress.contains(&source_key) {
            let path = resolve_unique_output_path(
                output_dir,
                &desc.title,
                &desc.token,
                &state.assigned_paths,
                ".md",
            );
            return Ok((path, desc));
        }

        state.in_progress.insert(source_key.clone());
        let display_title = if desc.title.is_empty() {
            desc.token.as_str()
        } else {
            desc.title.as_str()
        };
        if in_root_wiki_tree && tree_level == 0 && !desc.title.is_empty() {
            state.root_title = Some(desc.title.clone());
        }
        let step_msg = if in_root_wiki_tree {
            if tree_level == 0 {
                format!("正在导出《{display_title}》")
            } else {
                format!("正在导出子页面《{display_title}》")
            }
        } else {
            format!("正在导出外链《{display_title}》")
        };
        state.emit_log("exporting", step_msg);

        let result: Result<PathBuf, ApiError> = async {
            match desc.kind.as_str() {
                "sheet" => {
                    let outcome = export_sheet_to_output_dir(
                        client,
                        &desc.token,
                        desc.sheet_id.as_deref(),
                        output_dir,
                        &desc.title,
                        &mut state.assigned_paths,
                    )
                    .await?;
                    state.summary.exported_sheets += 1;
                    state.summary.failed_image_count += outcome.failed_media_count;
                    if outcome.weak_fallback {
                        state.summary.weak_fallback_docs.push(display_title.to_owned());
                    }
                    state.register_output_aliases(&desc, &outcome.output_path);
                    if in_root_wiki_tree && tree_level == 0 {
                        state.root_output_path = Some(outcome.output_path.clone());
                    }
                    state.emit_log(
                        "exporting",
                        format!("已导出《{display_title}》"),
                    );
                    // Even a sheet node inside a Wiki tree can have child Wiki nodes!
                    if in_root_wiki_tree && state.include_wiki_children && desc.has_child {
                        let _ = expand_wiki_children(
                            client,
                            &desc,
                            output_dir,
                            outcome.output_path.parent().unwrap_or(output_dir),
                            tree_level,
                            state,
                        )
                        .await?;
                    }
                    Ok(outcome.output_path)
                }
                "bitable" => {
                    let app_token = desc.app_token.as_deref().unwrap_or(&desc.token);
                    let mut failed_media = 0usize;
                    let progress_sink = state.progress.clone();
                    let job_id = state.job_id.clone();
                    let root_index = state.root_index;
                    let title_owned = display_title.to_owned();
                    let (out_path, _rows) = export_bitable_to_output_dir(
                        client,
                        app_token,
                        desc.table_id.as_deref(),
                        desc.view_id.as_deref(),
                        output_dir,
                        &desc.title,
                        &mut state.assigned_paths,
                        &mut failed_media,
                        move |page, loaded, total| {
                            if page > 1 || total.is_some_and(|t| t > 500) {
                                let total_part = total
                                    .map(|t| format!(" / {t}"))
                                    .unwrap_or_default();
                                (progress_sink)(json!({
                                    "jobId": job_id,
                                    "sourceIndex": root_index,
                                    "phase": "exporting",
                                    "message": format!("读取《{title_owned}》第 {page} 页（已读取 {loaded}{total_part} 行）"),
                                }));
                            }
                        },
                    )
                    .await?;
                    state.summary.exported_bitables += 1;
                    state.summary.failed_image_count += failed_media;
                    state.register_output_aliases(&desc, &out_path);
                    if in_root_wiki_tree && tree_level == 0 {
                        state.root_output_path = Some(out_path.clone());
                    }
                    state.emit_log("exporting", format!("已导出《{display_title}》"));
                    if in_root_wiki_tree && state.include_wiki_children && desc.has_child {
                        let _ = expand_wiki_children(
                            client,
                            &desc,
                            output_dir,
                            out_path.parent().unwrap_or(output_dir),
                            tree_level,
                            state,
                        )
                        .await?;
                    }
                    Ok(out_path)
                }
                _ => {
                    // docx or wiki -> docx
                    let doc_id = desc
                        .document_id
                        .as_deref()
                        .unwrap_or(&desc.token)
                        .to_owned();
                    let out_path = resolve_unique_output_path(
                        output_dir,
                        &desc.title,
                        &desc.token,
                        &state.assigned_paths,
                        ".md",
                    );
                    state.register_output_aliases(&desc, &out_path);
                    if in_root_wiki_tree && tree_level == 0 {
                        state.root_output_path = Some(out_path.clone());
                    }
                    state
                        .assigned_paths
                        .insert(out_path.clone(), desc.token.clone());
                    let folder = out_path.parent().unwrap_or(output_dir);
                    fs::create_dir_all(folder)
                        .map_err(|e| ApiError::message(format!("创建输出目录失败：{e}")))?;

                    state.docx_state.host = desc.host.clone();
                    let doc_res =
                        export_document_to_markdown(client, &doc_id, folder, &mut state.docx_state)
                            .await?;
                    state.summary.exported_docs += 1;
                    state.summary.downloaded_images += doc_res.downloaded_images;

                    let mut markdown = extract_image_warnings(&doc_res.markdown, &source_key, state);

                    // WRITE-FIRST SAFETY: flush initial Markdown immediately right after rendering
                    // body + images, BEFORE expanding children or recursing into external links!
                    let initial_disk_md =
                        compose_markdown_with_warnings(&markdown, &source_key, client.app_id(), state);
                    atomic_write_markdown(&out_path, &initial_disk_md)?;
                    if in_root_wiki_tree && tree_level == 0 {
                        state.root_output_path = Some(out_path.clone());
                    }

                    if in_root_wiki_tree {
                        // Phase 1: Expand ONLY the root wiki node's left-sidebar subtree (decoupled from max_depth).
                        if state.include_wiki_children && desc.has_child {
                            let sub_links = expand_wiki_children(
                                client,
                                &desc,
                                output_dir,
                                folder,
                                tree_level,
                                state,
                            )
                            .await?;
                            if !sub_links.is_empty() {
                                markdown.push_str("\n\n## 子页面\n\n");
                                markdown.push_str(&sub_links.join("\n"));
                                markdown.push('\n');
                                // Refresh on disk immediately so child TOC is preserved even if later siblings cancel.
                                let updated_disk = compose_markdown_with_warnings(
                                    &markdown,
                                    &source_key,
                                    client.app_id(),
                                    state,
                                );
                                atomic_write_markdown(&out_path, &updated_disk)?;
                            }
                        }

                        // Queue for Phase 2 unified link rewriting once ALL tree nodes & aliases are registered.
                        state.pending_tree_docs.push(PendingTreeDoc {
                            owner_key: source_key.clone(),
                            alias_keys: desc.alias_keys(),
                            output_path: out_path.clone(),
                            markdown,
                        });
                    } else {
                        // External crawled document: NEVER expand its wiki sidebar tree;
                        // rewrite its body links up to `max_depth` and update on disk atomically.
                        let rewritten = rewrite_nested_doc_links(
                            &markdown,
                            client,
                            output_dir,
                            &out_path,
                            ext_depth,
                            &source_key,
                            &desc.alias_keys(),
                            state,
                        )
                        .await?;
                        let final_md = compose_markdown_with_warnings(
                            &rewritten,
                            &source_key,
                            client.app_id(),
                            state,
                        );
                        atomic_write_markdown(&out_path, &final_md)?;
                    }

                    state.emit_log("exporting", format!("已导出《{display_title}》"));
                    Ok(out_path)
                }
            }
        }
        .await;

        state.in_progress.remove(&source_key);
        let path = result?;
        Ok((path, desc))
    })
}

fn expand_wiki_children<'a>(
    client: &'a FeishuClient,
    parent_desc: &'a SourceDescriptor,
    output_dir: &'a Path,
    parent_folder: &'a Path,
    parent_tree_level: usize,
    state: &'a mut ExportState,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<String>, ApiError>> + Send + 'a>>
{
    Box::pin(async move {
        let (Some(space_id), Some(parent_node_token)) =
            (&parent_desc.space_id, &parent_desc.wiki_node_token)
        else {
            return Ok(vec![]);
        };

        let child_nodes = match client
            .fetch_all_pages(
                &format!("wiki/v2/spaces/{space_id}/nodes"),
                &[("parent_node_token", parent_node_token.clone())],
                50,
                |_, _, _| {},
            )
            .await
        {
            Ok(items) => items,
            Err(e) if e.cancelled => return Err(e),
            Err(e) => {
                if e.is_permission_error() {
                    state.record_permission_warning(
                        &parent_desc.key,
                        PermissionWarningItem {
                            label: format!("目录树子页面列表（{}）", parent_desc.title),
                            url: format!("https://{}/wiki/{parent_node_token}", parent_desc.host),
                            error_code: e.code.or(e.http_status.map(i64::from)),
                            reason: e.to_string(),
                            action: "请资源负责人手动共享目录权限后重试。".into(),
                        },
                    );
                }
                return Ok(vec![]);
            }
        };

        let mut sub_links = Vec::new();
        for child in child_nodes {
            client.cancel_token().check()?;
            let Some(ctok) = child["node_token"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let ctitle = child["title"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(ctok);
            let cobj_type = child["obj_type"].as_str().unwrap_or("");
            let child_has_children = child["has_child"].as_bool().unwrap_or(false);
            let child_url = format!("https://{}/wiki/{ctok}", parent_desc.host);

            // Gracefully skip unsupported node types (e.g. standalone mindnote) without aborting siblings.
            if cobj_type == "mindnote" {
                state.record_permission_warning(
                    &parent_desc.key,
                    PermissionWarningItem {
                        label: ctitle.to_owned(),
                        url: child_url.clone(),
                        error_code: None,
                        reason: "独立脑图节点暂不支持本地导出，已保留远程链接。".into(),
                        action: "请在飞书中直接查看该脑图节点。".into(),
                    },
                );
                sub_links.push(format!(
                    "- [{} - 远程脑图，未本地导出]({child_url})",
                    escape_markdown_link_label(ctitle)
                ));
                if child_has_children {
                    let container = SourceDescriptor {
                        key: format!("wiki:{ctok}"),
                        kind: "wiki".into(),
                        token: ctok.to_owned(),
                        title: ctitle.to_owned(),
                        wiki_node_token: Some(ctok.to_owned()),
                        document_id: None,
                        app_token: None,
                        table_id: None,
                        view_id: None,
                        sheet_id: None,
                        space_id: Some(space_id.clone()),
                        has_child: true,
                        host: parent_desc.host.clone(),
                    };
                    let nested = expand_wiki_children(
                        client,
                        &container,
                        output_dir,
                        parent_folder,
                        parent_tree_level + 1,
                        state,
                    )
                    .await?;
                    sub_links.extend(nested);
                }
                continue;
            }

            match export_source_boxed(
                client,
                &child_url,
                output_dir,
                true, // stays inside root wiki tree!
                0,
                parent_tree_level + 1,
                state,
            )
            .await
            {
                Ok((child_path, _)) => {
                    let rel = relative_path_posix(&child_path, parent_folder);
                    sub_links.push(format!("- {}", build_markdown_link(ctitle, &rel)));
                }
                Err(e) if e.cancelled => return Err(e),
                Err(e) => {
                    state.record_permission_warning(
                        &parent_desc.key,
                        PermissionWarningItem {
                            label: ctitle.to_owned(),
                            url: child_url.clone(),
                            error_code: e.code.or(e.http_status.map(i64::from)),
                            reason: e.to_string(),
                            action: if e.is_permission_error() {
                                "请资源负责人手动共享给当前应用后重试。".into()
                            } else {
                                "该子页面导出失败，已跳过并保留远程链接。".into()
                            },
                        },
                    );
                    sub_links.push(format!(
                        "- [{}]({child_url})",
                        escape_markdown_link_label(ctitle)
                    ));
                    if child_has_children {
                        let container = SourceDescriptor {
                            key: format!("wiki:{ctok}"),
                            kind: "wiki".into(),
                            token: ctok.to_owned(),
                            title: ctitle.to_owned(),
                            wiki_node_token: Some(ctok.to_owned()),
                            document_id: None,
                            app_token: None,
                            table_id: None,
                            view_id: None,
                            sheet_id: None,
                            space_id: Some(space_id.clone()),
                            has_child: true,
                            host: parent_desc.host.clone(),
                        };
                        let nested = expand_wiki_children(
                            client,
                            &container,
                            output_dir,
                            parent_folder,
                            parent_tree_level + 1,
                            state,
                        )
                        .await?;
                        sub_links.extend(nested);
                    }
                }
            }
        }

        Ok(sub_links)
    })
}

#[allow(clippy::too_many_arguments)]
async fn rewrite_nested_doc_links(
    markdown: &str,
    client: &FeishuClient,
    output_dir: &Path,
    current_output_path: &Path,
    current_ext_depth: usize,
    owner_key: &str,
    owner_aliases: &[String],
    state: &mut ExportState,
) -> Result<String, ApiError> {
    let matches: Vec<(usize, usize, String, String, String)> = MARKDOWN_FEISHU_LINK_RE
        .captures_iter(markdown)
        .filter_map(|caps| {
            let full = caps.get(0)?;
            Some((
                full.start(),
                full.len(),
                caps[1].to_owned(),
                caps[2].to_owned(),
                caps[3].to_owned(),
            ))
        })
        .collect();

    if matches.is_empty() {
        return Ok(annotate_remote_mindnote_links(markdown));
    }

    let current_dir = current_output_path.parent().unwrap_or(output_dir);
    let mut out = String::with_capacity(markdown.len());
    let mut cursor = 0usize;

    for (start, len, label, url, kind) in matches {
        client.cancel_token().check()?;
        out.push_str(&markdown[cursor..start]);
        cursor = start + len;

        let target_token = extract_last_path_segment(&url);
        let simple_key = format!("{kind}:{target_token}");
        if has_url_fragment(&url)
            && (owner_key == simple_key || owner_aliases.iter().any(|k| k == &simple_key))
        {
            out.push_str(&label);
            continue;
        }

        // First: always rewrite links targeting ANY already-exported tree node (parent/child/sibling/sheet/bitable),
        // even when `max_depth == Some(0)`!
        if let Some(known_path) = state.lookup_link_target(&kind, &target_token, &url) {
            let rel = relative_path_posix(&known_path, current_dir);
            out.push_str(&format!(
                "[{}]({})",
                escape_markdown_link_label(&label),
                encode_markdown_link_destination(&rel)
            ));
            continue;
        }

        // Second: target is OUTSIDE the exported tree -> obey `max_depth` strictly!
        if let Some(max_d) = state.max_depth {
            if current_ext_depth >= max_d {
                if state.depth_skipped.insert(url.clone()) {
                    state.emit_log(
                        "exporting",
                        format!("树外参考链接保留原地址（外链深度上限 {max_d}）：{label}"),
                    );
                }
                out.push_str(&markdown[start..start + len]);
                continue;
            }
        }

        // Third: crawl external reference link with `in_root_wiki_tree = false`
        // so its own Wiki sidebar subtree is NEVER expanded!
        match export_source_boxed(
            client,
            &url,
            output_dir,
            false,
            current_ext_depth + 1,
            0,
            state,
        )
        .await
        {
            Ok((linked_path, _)) => {
                let rel = relative_path_posix(&linked_path, current_dir);
                out.push_str(&format!(
                    "[{}]({})",
                    escape_markdown_link_label(&label),
                    encode_markdown_link_destination(&rel)
                ));
            }
            Err(e) if e.cancelled => return Err(e),
            Err(e) => {
                if e.is_permission_error() {
                    state.record_permission_warning(
                        owner_key,
                        PermissionWarningItem {
                            label: label.clone(),
                            url: url.clone(),
                            error_code: e.code.or(e.http_status.map(i64::from)),
                            reason: e.to_string(),
                            action: "请资源负责人手动共享给当前应用后重试。".into(),
                        },
                    );
                }
                out.push_str(&markdown[start..start + len]);
            }
        }
    }

    out.push_str(&markdown[cursor..]);
    Ok(annotate_remote_mindnote_links(&out))
}

fn compose_markdown_with_warnings(
    markdown: &str,
    owner_key: &str,
    app_id: &str,
    state: &ExportState,
) -> String {
    if let Some(warnings) = state.permission_by_owner.get(owner_key) {
        if !warnings.is_empty() {
            let block = build_permission_warning_block(warnings, app_id);
            return format!("{block}\n\n{markdown}");
        }
    }
    markdown.to_owned()
}

fn extract_image_warnings(markdown: &str, owner_key: &str, state: &mut ExportState) -> String {
    let mut warnings_found = Vec::new();
    let cleaned = IMAGE_UNAVAILABLE_RE
        .replace_all(markdown, |caps: &regex::Captures<'_>| {
            let token = caps["token"].to_owned();
            let reason = caps["reason"].trim().to_owned();
            let error_code = HTTP_STATUS_RE
                .captures(&reason)
                .and_then(|c| c[1].parse::<i64>().ok());
            warnings_found.push(PermissionWarningItem {
                label: format!("图片素材 {token}"),
                url: String::new(),
                error_code,
                reason,
                action: "请为当前应用开放素材下载权限后重试。".into(),
            });
            ""
        })
        .into_owned();

    state.summary.failed_image_count += warnings_found.len();
    for item in warnings_found {
        state.record_permission_warning(owner_key, item);
    }

    let collapsed = MULTI_NL_RE.replace_all(&cleaned, "\n\n").into_owned();
    format!("{}\n", collapsed.trim())
}

fn build_permission_warning_block(items: &[PermissionWarningItem], app_id: &str) -> String {
    let mut lines = vec![
        "> [!WARNING]".to_owned(),
        "> 权限请求".to_owned(),
        ">".to_owned(),
        "> 以下资源当前无权限访问或未本地导出。".to_owned(),
    ];
    if !app_id.is_empty() {
        lines.push(format!("> 应用 App ID：{app_id}"));
    }
    for item in items {
        let code_text = item
            .error_code
            .map(|c| c.to_string())
            .unwrap_or_else(|| "unknown".into());
        lines.push(">".to_owned());
        lines.push(format!("> - 标题：{}", item.label));
        if !item.url.is_empty() {
            lines.push(format!("> - 链接：{}", item.url));
        }
        lines.push(format!("> - 错误码：{code_text}"));
        lines.push(format!("> - 操作：{}", item.action));
    }
    lines.join("\n")
}

/// Export one root Feishu source into `target_dir`, run unified link rewrite, compaction, and optional VLM.
#[allow(clippy::too_many_arguments)]
pub async fn run_single_root_export(
    http: &reqwest::Client,
    client: &FeishuClient,
    source: &str,
    target_dir: &Path,
    options: &ExportOptions,
    job_id: &str,
    root_index: usize,
    progress: ProgressSink,
) -> SingleRootExportResult {
    let mut state = ExportState {
        max_depth: options.max_depth,
        include_wiki_children: options.include_wiki_children,
        output_paths: HashMap::new(),
        assigned_paths: HashMap::new(),
        in_progress: HashSet::new(),
        depth_skipped: HashSet::new(),
        docx_state: DocxRenderState {
            compact_whiteboard: options.compact_whiteboard,
            ..DocxRenderState::default()
        },
        permission_by_owner: HashMap::new(),
        pending_tree_docs: Vec::new(),
        root_output_path: None,
        root_title: None,
        summary: ExportSummary::default(),
        progress: progress.clone(),
        root_index,
        job_id: job_id.to_owned(),
    };

    if let Err(e) = fs::create_dir_all(target_dir) {
        return SingleRootExportResult {
            source: source.to_owned(),
            title: String::new(),
            kind: String::new(),
            ok: false,
            output_path: None,
            output_dir: target_dir.to_string_lossy().into_owned(),
            error: Some(format!("无法创建输出目录：{e}")),
            summary: state.summary,
        };
    }

    // Phase 1: Export root document + its entire Wiki left-sidebar subtree (with immediate disk writes).
    let (root_path, desc) =
        match export_source_boxed(client, source, target_dir, true, 0, 0, &mut state).await {
            Ok(res) => res,
            Err(e) => {
                // Keep any already-written initial `.md` and finished children on disk!
                let existing_root = state
                    .root_output_path
                    .as_ref()
                    .or_else(|| state.pending_tree_docs.first().map(|d| &d.output_path))
                    .map(|p| p.to_string_lossy().into_owned());
                return SingleRootExportResult {
                    source: source.to_owned(),
                    title: String::new(),
                    kind: String::new(),
                    ok: false,
                    output_path: existing_root,
                    output_dir: target_dir.to_string_lossy().into_owned(),
                    error: Some(e.to_string()),
                    summary: state.summary,
                };
            }
        };

    // Phase 2: Now that EVERY tree node (root + all children + sheets/bitables) is registered with
    // both `wiki:` and object-key aliases, uniformly rewrite relative links across all tree Markdown docs!
    let tree_docs = std::mem::take(&mut state.pending_tree_docs);
    if !tree_docs.is_empty() {
        state.emit_log("exporting", "正在整理文档内链");
    }
    for doc in tree_docs {
        match rewrite_nested_doc_links(
            &doc.markdown,
            client,
            target_dir,
            &doc.output_path,
            0,
            &doc.owner_key,
            &doc.alias_keys,
            &mut state,
        )
        .await
        {
            Ok(rewritten) => {
                let final_md = compose_markdown_with_warnings(
                    &rewritten,
                    &doc.owner_key,
                    client.app_id(),
                    &state,
                );
                if let Err(err) = atomic_write_markdown(&doc.output_path, &final_md) {
                    return SingleRootExportResult {
                        source: source.to_owned(),
                        title: desc.title,
                        kind: desc.kind,
                        ok: false,
                        output_path: Some(root_path.to_string_lossy().into_owned()),
                        output_dir: target_dir.to_string_lossy().into_owned(),
                        error: Some(err.to_string()),
                        summary: state.summary,
                    };
                }
            }
            Err(e) => {
                return SingleRootExportResult {
                    source: source.to_owned(),
                    title: desc.title,
                    kind: desc.kind,
                    ok: false,
                    output_path: Some(root_path.to_string_lossy().into_owned()),
                    output_dir: target_dir.to_string_lossy().into_owned(),
                    error: Some(e.to_string()),
                    summary: state.summary,
                };
            }
        }
    }

    // Post-process 1: In-place sparse sheet & remaining whiteboard compaction
    if options.compact_sheet || options.compact_whiteboard {
        state.emit_log("compacting", "正在整理表格与白板");
        let dir_clone = target_dir.to_path_buf();
        let cs = options.compact_sheet;
        let cw = options.compact_whiteboard;
        match tokio::task::spawn_blocking(move || compact_directory(&dir_clone, cs, cw)).await {
            Ok(Ok(mut comp_stats)) => {
                comp_stats.whiteboards_compacted += state.docx_state.whiteboards_compacted;
                state.summary.compaction = comp_stats;
            }
            Ok(Err(err)) => {
                state.summary.compaction.whiteboards_compacted +=
                    state.docx_state.whiteboards_compacted;
                state.summary.compaction.errors.push(err);
            }
            Err(err) => {
                state.summary.compaction.whiteboards_compacted +=
                    state.docx_state.whiteboards_compacted;
                state
                    .summary
                    .compaction
                    .errors
                    .push(format!("紧凑化任务异常：{err}"));
            }
        }
    }

    // Post-process 2: Optional VLM image/whiteboard recognition
    if options.vlm_mode != VlmMode::None {
        if let Some(target) = &options.vlm_target {
            if !options.vlm_model.is_empty() {
                state.emit_log("vlm", "正在准备图片识别");
                let sink = progress.clone();
                let jid = job_id.to_owned();
                let root_title_vlm = state.root_title.clone();
                let exported_total = state.summary.exported_docs
                    + state.summary.exported_sheets
                    + state.summary.exported_bitables;
                match process_directory_vlm(
                    http,
                    target_dir,
                    options.vlm_mode,
                    target,
                    &options.vlm_model,
                    client.cancel_token(),
                    move |done, total, msg| {
                        let mut payload = json!({
                            "jobId": jid,
                            "sourceIndex": root_index,
                            "phase": "vlm",
                            "imgIndex": done,
                            "imgTotal": total,
                            "exportedDocs": exported_total,
                            "message": format!("{msg} {done} / {total}"),
                        });
                        if let Some(title) = &root_title_vlm {
                            payload["rootTitle"] = json!(title);
                        }
                        (sink)(payload);
                    },
                )
                .await
                {
                    Ok(vlm_stats) => {
                        state.summary.vlm = vlm_stats;
                    }
                    Err(e) if e.cancelled => {
                        return SingleRootExportResult {
                            source: source.to_owned(),
                            title: desc.title,
                            kind: desc.kind,
                            ok: false,
                            output_path: Some(root_path.to_string_lossy().into_owned()),
                            output_dir: target_dir.to_string_lossy().into_owned(),
                            error: Some("已取消导出（已完成部分已保留）".into()),
                            summary: state.summary,
                        };
                    }
                    Err(e) => {
                        state.summary.vlm.failures.push(e.to_string());
                    }
                }
            }
        }
    }

    state.emit_log("done", format!("导出完成：{}", desc.title));
    SingleRootExportResult {
        source: source.to_owned(),
        title: desc.title,
        kind: desc.kind,
        ok: true,
        output_path: Some(root_path.to_string_lossy().into_owned()),
        output_dir: target_dir.to_string_lossy().into_owned(),
        error: None,
        summary: state.summary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::CancelToken;
    use crate::auth::{self, CachedTokenEntry, ResolvedCredentials};
    use crate::parsing::parse_query_params;
    use axum::{
        http::Uri,
        routing::{get, post},
        Router,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    fn json_resp(v: Value) -> ([(&'static str, &'static str); 1], String) {
        ([("content-type", "application/json")], v.to_string())
    }

    #[tokio::test]
    async fn default_export_expands_root_wiki_tree_rewrites_aliases_and_does_not_crawl_external_links(
    ) {
        let external_child_queries = Arc::new(AtomicUsize::new(0));
        let ext_counter = external_child_queries.clone();

        let app = Router::new()
            .route(
                "/wiki/v2/spaces/get_node",
                get(|uri: Uri| async move {
                    let q = parse_query_params(&uri.to_string());
                    match q.get("token").map(String::as_str) {
                        Some("wk_root") => json_resp(json!({
                            "code": 0,
                            "data": {"node": {"obj_type": "docx", "obj_token": "doc_root", "title": "海钓主案", "space_id": "sp1", "has_child": true}}
                        })),
                        Some("wk_unlinked_child") => json_resp(json!({
                            "code": 0,
                            "data": {"node": {"obj_type": "docx", "obj_token": "doc_child", "title": "未在正文引用的子大纲", "space_id": "sp1", "has_child": false}}
                        })),
                        Some("wk_child_sheet") => json_resp(json!({
                            "code": 0,
                            "data": {"node": {"obj_type": "sheet", "obj_token": "sht_child", "title": "树内子表格", "space_id": "sp1", "has_child": false}}
                        })),
                        Some("wk_ext_ref") => json_resp(json!({
                            "code": 0,
                            "data": {"node": {"obj_type": "docx", "obj_token": "doc_ext", "title": "外部参考规范", "space_id": "sp2", "has_child": true}}
                        })),
                        _ => json_resp(json!({"code": 131006, "msg": "permission denied"})),
                    }
                }),
            )
            .route(
                "/wiki/v2/spaces/sp1/nodes",
                get(|uri: Uri| async move {
                    let q = parse_query_params(&uri.to_string());
                    if q.get("parent_node_token").map(String::as_str) == Some("wk_root") {
                        json_resp(json!({
                            "code": 0,
                            "data": {
                                "has_more": false,
                                "items": [
                                    {"node_token": "wk_unlinked_child", "obj_type": "docx", "title": "未在正文引用的子大纲"},
                                    {"node_token": "wk_child_sheet", "obj_type": "sheet", "title": "树内子表格"},
                                    {"node_token": "wk_child_mind", "obj_type": "mindnote", "title": "脑图子节点"},
                                    {"node_token": "wk_child_denied", "obj_type": "docx", "title": "无权限子节点"}
                                ]
                            }
                        }))
                    } else {
                        json_resp(json!({"code": 0, "data": {"has_more": false, "items": []}}))
                    }
                }),
            )
            .route(
                "/wiki/v2/spaces/sp2/nodes",
                get(move || {
                    let c = ext_counter.clone();
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        json_resp(json!({"code": 0, "data": {"has_more": false, "items": []}}))
                    }
                }),
            )
            .route(
                "/docx/v1/documents/doc_root",
                get(|| async {
                    json_resp(json!({"code": 0, "data": {"document": {"title": "海钓主案"}}}))
                }),
            )
            .route(
                "/docx/v1/documents/doc_root/blocks",
                get(|| async {
                    json_resp(json!({
                        "code": 0,
                        "data": {
                            "has_more": false,
                            "items": [
                                {"block_id": "p1", "parent_id": "", "block_type": 1, "children": ["b1"], "page": {"elements": [{"text_run": {"content": "海钓主案"}}]}},
                                {"block_id": "b1", "parent_id": "p1", "block_type": 2, "text": {"elements": [
                                    {"mention_doc": {"title": "树内子表格(按sheet链接)", "token": "sht_child", "url": "https://example.feishu.cn/sheets/sht_child"}},
                                    {"text_run": {"content": " 以及 "}},
                                    {"mention_doc": {"title": "外部参考规范", "token": "wk_ext_ref", "url": "https://example.feishu.cn/wiki/wk_ext_ref"}}
                                ]}}
                            ]
                        }
                    }))
                }),
            )
            .route(
                "/docx/v1/documents/doc_child",
                get(|| async {
                    json_resp(json!({"code": 0, "data": {"document": {"title": "未在正文引用的子大纲"}}}))
                }),
            )
            .route(
                "/docx/v1/documents/doc_child/blocks",
                get(|| async {
                    json_resp(json!({
                        "code": 0,
                        "data": {
                            "has_more": false,
                            "items": [
                                {"block_id": "cp1", "parent_id": "", "block_type": 1, "children": ["cb1"], "page": {"elements": [{"text_run": {"content": "未在正文引用的子大纲"}}]}},
                                {"block_id": "cb1", "parent_id": "cp1", "block_type": 2, "text": {"elements": [
                                    {"mention_doc": {"title": "引用兄弟表格", "token": "wk_child_sheet", "url": "https://example.feishu.cn/wiki/wk_child_sheet"}}
                                ]}}
                            ]
                        }
                    }))
                }),
            )
            .route(
                "/docx/v1/documents/doc_ext",
                get(|| async {
                    json_resp(json!({"code": 0, "data": {"document": {"title": "外部参考规范"}}}))
                }),
            )
            .route(
                "/docx/v1/documents/doc_ext/blocks",
                get(|| async {
                    json_resp(json!({
                        "code": 0,
                        "data": {
                            "has_more": false,
                            "items": [
                                {"block_id": "ep1", "parent_id": "", "block_type": 1, "children": [], "page": {"elements": [{"text_run": {"content": "外部参考规范"}}]}}
                            ]
                        }
                    }))
                }),
            )
            .route(
                "/drive/v1/export_tasks",
                post(|| async { json_resp(json!({"code": 0, "data": {"ticket": "tk_110"}})) }),
            )
            .route(
                "/drive/v1/export_tasks/tk_110",
                get(|| async {
                    json_resp(json!({"code": 0, "data": {"result": {"job_status": 110, "job_error_msg": "no permission"}}}))
                }),
            )
            .route(
                "/sheets/v3/spreadsheets/sht_child/sheets/query",
                get(|| async {
                    json_resp(json!({"code": 0, "data": {"sheets": [{"sheet_id": "s1", "title": "Sheet1", "hidden": false, "grid_properties": {"row_count": 2, "column_count": 2}}]}}))
                }),
            )
            .route(
                "/sheets/v2/spreadsheets/sht_child/values/s1!A1:B2",
                get(|| async {
                    json_resp(json!({"code": 0, "data": {"valueRange": {"values": [["A", "B"], ["1", "2"]]}}}))
                }),
            );

        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let http = reqwest::Client::new();
        let make_client = || {
            FeishuClient::with_base_url(
                http.clone(),
                format!("http://{addr}"),
                ResolvedCredentials {
                    app_id: "cli_mock".into(),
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
            )
        };

        // 1. Explicit max_depth=Some(0) with include_wiki_children=true:
        //    expands full root wiki tree and rewrites dual-key aliases, while NOT crawling out-of-tree links.
        let tmp = tempfile::tempdir().unwrap();
        let client = make_client();
        let opts_tree_only = ExportOptions {
            max_depth: Some(0),
            include_wiki_children: true,
            ..ExportOptions::default()
        };
        let res = run_single_root_export(
            &http,
            &client,
            "https://example.feishu.cn/wiki/wk_root",
            tmp.path(),
            &opts_tree_only,
            "job-tree-only",
            0,
            Arc::new(|_| {}),
        )
        .await;
        assert!(res.ok, "expected ok, got {:?}", res.error);
        // Root + unlinked wiki child exported; mindnote & denied child skipped gracefully; external link NOT crawled!
        assert_eq!(res.summary.exported_docs, 2);
        assert_eq!(res.summary.exported_sheets, 1);
        assert!(!tmp.path().join("外部参考规范").exists());
        assert!(tmp
            .path()
            .join("未在正文引用的子大纲")
            .join("未在正文引用的子大纲.md")
            .exists());

        // Root doc: link via `/sheets/sht_child` (object alias of wiki child!) MUST rewrite to local relative path!
        // Link to external `wk_ext_ref` MUST stay remote!
        let root_md = fs::read_to_string(res.output_path.unwrap()).unwrap();
        assert!(!root_md.contains("https://example.feishu.cn/sheets/sht_child"));
        assert!(root_md.contains("https://example.feishu.cn/wiki/wk_ext_ref"));
        assert!(root_md.contains("## 子页面"));

        // Sibling child doc: link to sibling `wk_child_sheet` MUST rewrite to local relative path!
        let child_md = fs::read_to_string(
            tmp.path()
                .join("未在正文引用的子大纲")
                .join("未在正文引用的子大纲.md"),
        )
        .unwrap();
        assert!(!child_md.contains("https://example.feishu.cn/wiki/wk_child_sheet"));
        assert!(child_md.contains("../"));

        // 2. Default options (max_depth=Some(3), include_wiki_children=true):
        //    external link `wk_ext_ref` IS crawled, but its own wiki sidebar (`sp2/nodes`) MUST NEVER be expanded!
        let tmp2 = tempfile::tempdir().unwrap();
        let client2 = make_client();
        let opts2 = ExportOptions::default();
        assert_eq!(opts2.max_depth, Some(3));
        assert!(opts2.include_wiki_children);
        let res2 = run_single_root_export(
            &http,
            &client2,
            "https://example.feishu.cn/wiki/wk_root",
            tmp2.path(),
            &opts2,
            "job-default-ext3",
            0,
            Arc::new(|_| {}),
        )
        .await;
        assert!(res2.ok);
        assert!(tmp2
            .path()
            .join("外部参考规范")
            .join("外部参考规范.md")
            .exists());
        assert_eq!(
            external_child_queries.load(Ordering::SeqCst),
            0,
            "external wiki links must never expand their own sidebar subtrees"
        );

        server.abort();
    }

    #[tokio::test]
    async fn write_first_preserves_root_markdown_when_cancelled_during_child_export() {
        let cancel = Arc::new(CancelToken::default());
        let cancel_trigger = cancel.clone();

        let app = Router::new()
            .route(
                "/wiki/v2/spaces/get_node",
                get(move |uri: Uri| {
                    let c = cancel_trigger.clone();
                    async move {
                        let q = parse_query_params(&uri.to_string());
                        match q.get("token").map(String::as_str) {
                            Some("wk_root") => json_resp(json!({
                                "code": 0,
                                "data": {"node": {"obj_type": "docx", "obj_token": "doc_root", "title": "主文档先落盘", "space_id": "sp1", "has_child": true}}
                            })),
                            Some("wk_child_slow") => {
                                // Simulate user clicking Cancel while child is being fetched!
                                c.cancel();
                                json_resp(json!({"code": 0, "data": {"node": {"obj_type": "docx", "obj_token": "doc_c", "title": "子文档"}}}))
                            }
                            _ => json_resp(json!({"code": 404, "msg": "not found"})),
                        }
                    }
                }),
            )
            .route(
                "/wiki/v2/spaces/sp1/nodes",
                get(|| async {
                    json_resp(json!({
                        "code": 0,
                        "data": {
                            "has_more": false,
                            "items": [{"node_token": "wk_child_slow", "obj_type": "docx", "title": "子文档"}]
                        }
                    }))
                }),
            )
            .route(
                "/docx/v1/documents/doc_root",
                get(|| async {
                    json_resp(json!({"code": 0, "data": {"document": {"title": "主文档先落盘"}}}))
                }),
            )
            .route(
                "/docx/v1/documents/doc_root/blocks",
                get(|| async {
                    json_resp(json!({
                        "code": 0,
                        "data": {
                            "has_more": false,
                            "items": [
                                {"block_id": "p1", "parent_id": "", "block_type": 1, "children": ["b1"], "page": {"elements": [{"text_run": {"content": "主文档先落盘"}}]}},
                                {"block_id": "b1", "parent_id": "p1", "block_type": 2, "text": {"elements": [{"text_run": {"content": "正文已写入磁盘"}}]}}
                            ]
                        }
                    }))
                }),
            );

        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let http = reqwest::Client::new();
        let client = FeishuClient::with_base_url(
            http.clone(),
            format!("http://{addr}"),
            ResolvedCredentials {
                app_id: "cli_mock".into(),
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
            cancel,
        );

        let tmp = tempfile::tempdir().unwrap();
        let res = run_single_root_export(
            &http,
            &client,
            "https://example.feishu.cn/wiki/wk_root",
            tmp.path(),
            &ExportOptions::default(),
            "job-cancel",
            0,
            Arc::new(|_| {}),
        )
        .await;

        assert!(!res.ok);
        assert!(
            res.output_path.is_some(),
            "cancelled result should still point to already-written root Markdown"
        );
        let root_md_path = tmp.path().join("主文档先落盘").join("主文档先落盘.md");
        assert!(
            root_md_path.is_file(),
            "root Markdown must already exist on disk even after cancel"
        );
        let body = fs::read_to_string(&root_md_path).unwrap();
        assert!(body.contains("正文已写入磁盘"));
        server.abort();
    }
}
