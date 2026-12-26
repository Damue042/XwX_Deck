//! Standalone Feishu-to-Markdown on-demand worker & CLI (`xwx-feishu`).
//! Invoked on demand by XwX Deck (`--worker <op>`) or directly from the command line.
use futures_util::stream::{self, StreamExt};
use serde_json::{json, Value};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::Notify;
use xwx_feishu::api::{CancelToken, FeishuClient};
use xwx_feishu::auth;
use xwx_feishu::parsing::parse_source_list;
use xwx_feishu::pipeline::{
    resolve_source_descriptor, run_single_root_export, ExportOptions, ProgressSink,
};
use xwx_feishu::vlm::{VlmMode, VlmTarget};

const MAX_CONCURRENT_ROOTS: usize = 3;
const MAX_CONCURRENT_DIAGNOSE: usize = 4;

fn emit_json_line(out_lock: &Mutex<()>, value: &Value) {
    let _guard = out_lock.lock().ok();
    let mut stdout = io::stdout().lock();
    if let Ok(line) = serde_json::to_string(value) {
        let _ = writeln!(stdout, "{line}");
        let _ = stdout.flush();
    }
}

#[tokio::main]
pub async fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some((first, rest)) = args.split_first() {
        if first == "--self-info" {
            println!(
                "{}",
                json!({
                    "toolId": "doc-export",
                    "version": env!("CARGO_PKG_VERSION"),
                    "protocolVersion": 1,
                    "capabilities": ["feishu", "excel", "csv"]
                })
            );
            return;
        }
        if first == "--worker" {
            let op = rest.first().map(String::as_str).unwrap_or("");
            run_worker(op).await;
            return;
        }
    }
    run_cli(&args).await;
}

async fn run_worker(op: &str) {
    let out_lock = Arc::new(Mutex::new(()));
    let stdin = tokio::io::stdin();
    let mut reader = BufReader::new(stdin);
    let mut first_line = String::new();
    let payload: Value = match reader.read_line(&mut first_line).await {
        Ok(0) => Value::Null,
        Ok(_) => {
            let trimmed = first_line.trim_start_matches('\u{feff}').trim();
            if trimmed.is_empty() {
                Value::Null
            } else {
                match serde_json::from_str(trimmed) {
                    Ok(v) => v,
                    Err(e) => {
                        emit_json_line(
                            &out_lock,
                            &json!({"event": "result", "ok": false, "error": format!("任务输入 JSON 无效：{e}")}),
                        );
                        std::process::exit(1);
                    }
                }
            }
        }
        Err(e) => {
            emit_json_line(
                &out_lock,
                &json!({"event": "result", "ok": false, "error": format!("读取任务输入失败：{e}")}),
            );
            std::process::exit(1);
        }
    };

    let cancel_token = Arc::new(CancelToken::default());
    let auth_cancel = Arc::new(Notify::new());
    let cancel_on_eof = std::env::var_os("XWX_DECK_FEISHU_CANCEL_ON_EOF").is_some()
        || std::env::var_os("XWX_DECK_CANCEL_ON_EOF").is_some();
    let watcher_cancel = cancel_token.clone();
    let watcher_auth = auth_cancel.clone();
    tokio::spawn(async move {
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line).await {
                Ok(0) | Err(_) => {
                    if cancel_on_eof {
                        watcher_cancel.cancel();
                        watcher_auth.notify_waiters();
                    }
                    break;
                }
                Ok(_) => {
                    if let Ok(v) =
                        serde_json::from_str::<Value>(line.trim_start_matches('\u{feff}').trim())
                    {
                        if v.get("cmd").and_then(Value::as_str) == Some("cancel") {
                            watcher_cancel.cancel();
                            watcher_auth.notify_waiters();
                            break;
                        }
                    }
                }
            }
        }
    });

    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .user_agent(concat!("XwX-Deck-Feishu/", env!("CARGO_PKG_VERSION")))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    // Unwrap worker envelope `{ op, data, dataRoot, runtimeConfig }` if present.
    let (effective_op, effective_data, runtime_config) =
        if payload.get("moduleId").is_some() && payload.get("data").is_some() {
            let inner_op = payload["op"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(op);
            (
                inner_op.to_owned(),
                payload["data"].clone(),
                payload.get("runtimeConfig").cloned().unwrap_or(Value::Null),
            )
        } else {
            (op.to_owned(), payload.clone(), Value::Null)
        };

    let result = dispatch_worker_op(
        &effective_op,
        &effective_data,
        &runtime_config,
        &http,
        cancel_token,
        auth_cancel,
        out_lock.clone(),
    )
    .await;

    match result {
        Ok(data) => {
            emit_json_line(
                &out_lock,
                &json!({"event": "result", "ok": true, "data": data}),
            );
            let _ = io::stdout().flush();
            // `tokio::io::stdin()` uses an internal blocking thread that waits for EOF;
            // exit explicitly once the final result line is flushed so an open cancel
            // pipe from the desktop host can never deadlock process shutdown.
            std::process::exit(0);
        }
        Err(error) => {
            emit_json_line(
                &out_lock,
                &json!({"event": "result", "ok": false, "error": error}),
            );
            let _ = io::stdout().flush();
            std::process::exit(1);
        }
    }
}

async fn dispatch_worker_op(
    op: &str,
    data: &Value,
    runtime_config: &Value,
    http: &reqwest::Client,
    cancel_token: Arc<CancelToken>,
    auth_cancel: Arc<Notify>,
    out_lock: Arc<Mutex<()>>,
) -> Result<Value, String> {
    let open_browser = {
        let lock = out_lock.clone();
        move |url: &str| -> Result<(), String> {
            emit_json_line(&lock, &json!({"event": "openUrl", "url": url}));
            Ok(())
        }
    };

    let explicit_app_id = data
        .get("appId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let explicit_app_secret = data
        .get("appSecret")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let explicit_cfg = if explicit_app_id.is_some() || explicit_app_secret.is_some() {
        Some(auth::FeishuConfig {
            app_id: explicit_app_id.unwrap_or("").to_owned(),
            app_secret: explicit_app_secret.unwrap_or("").to_owned(),
            ..auth::FeishuConfig::default_config()
        })
    } else {
        None
    };

    match op {
        "convertExcel" => {
            let root = PathBuf::from(data["dataRoot"].as_str().unwrap_or("."));
            let isolated = data["isolated"] == true;
            let excel = xwx_feishu::excel::Excel::new(root, isolated);
            let mut provider: Option<xwx_feishu::excel::Provider> = data
                .get("provider")
                .filter(|v| !v.is_null())
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            if let Some(p) = provider.as_mut() {
                if let Some(sp) = runtime_config["excelSystemPrompt"].as_str() {
                    if !sp.trim().is_empty() {
                        p.system_prompt_override = Some(sp.to_owned());
                    }
                }
                if let Some(up) = runtime_config["excelUserPrompt"].as_str() {
                    if !up.trim().is_empty() {
                        p.user_prompt_override = Some(up.to_owned());
                    }
                }
            }
            let job_id = data["jobId"].as_str().unwrap_or("").to_owned();
            let cancel_excel = excel.clone();
            let cancel_jid = job_id.clone();
            let cancel_watch = cancel_token.clone();
            let cancel_bridge = tokio::spawn(async move {
                while !cancel_watch.is_cancelled() {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                let _ = cancel_excel.cancel(&cancel_jid);
            });
            let lock = out_lock.clone();
            let progress = Arc::new(move |ev: Value| {
                emit_json_line(&lock, &json!({"event": "progress", "payload": ev}));
            });
            let res = excel.run(data.clone(), provider, progress).await;
            cancel_bridge.abort();
            res
        }
        "getAuthStatus" => {
            let status = auth::inspect_status(http, explicit_cfg.as_ref()).await;
            let mut value = serde_json::to_value(status).map_err(|e| e.to_string())?;
            if let Some(obj) = value.as_object_mut() {
                obj.insert("toolInstalled".into(), json!(true));
            }
            Ok(value)
        }
        "authorize" => {
            let force = data.get("force").and_then(Value::as_bool).unwrap_or(true);
            let creds = auth::resolve_credentials(
                http,
                explicit_app_id,
                explicit_app_secret,
                explicit_cfg.as_ref(),
            )
            .await?;
            auth::ensure_valid_token(http, &creds, force, open_browser, auth_cancel).await?;
            let status = auth::inspect_status(http, explicit_cfg.as_ref()).await;
            let mut value = serde_json::to_value(status).map_err(|e| e.to_string())?;
            if let Some(obj) = value.as_object_mut() {
                obj.insert("toolInstalled".into(), json!(true));
            }
            Ok(value)
        }
        "clearAuth" => {
            if let Ok(creds) = auth::resolve_credentials(
                http,
                explicit_app_id,
                explicit_app_secret,
                explicit_cfg.as_ref(),
            )
            .await
            {
                auth::clear_cached_token(&creds.app_id, creds.use_standalone_cache)?;
            }
            let status = auth::inspect_status(http, explicit_cfg.as_ref()).await;
            let mut value = serde_json::to_value(status).map_err(|e| e.to_string())?;
            if let Some(obj) = value.as_object_mut() {
                obj.insert("toolInstalled".into(), json!(true));
            }
            Ok(value)
        }
        "diagnose" => {
            let sources = extract_sources_param(data)?;
            let silent = data["silent"].as_bool().unwrap_or(false);
            let creds = auth::resolve_credentials(
                http,
                explicit_app_id,
                explicit_app_secret,
                explicit_cfg.as_ref(),
            )
            .await?;
            let token = if silent {
                match auth::load_valid_token_silent(http, &creds).await {
                    Some(t) => t,
                    None => return Ok(json!({"items": [], "needsAuth": true})),
                }
            } else {
                auth::ensure_valid_token(http, &creds, false, open_browser, auth_cancel).await?
            };
            let client = FeishuClient::new(http.clone(), creds, token, cancel_token);
            let mut indexed: Vec<(usize, Value)> =
                stream::iter(sources.into_iter().enumerate().map(|(idx, src)| {
                    let client = client.clone();
                    async move {
                        let item = match resolve_source_descriptor(&client, &src).await {
                            Ok(desc) => json!({"source": src, "ok": true, "descriptor": desc}),
                            Err(e) => json!({"source": src, "ok": false, "error": e.to_string()}),
                        };
                        (idx, item)
                    }
                }))
                .buffer_unordered(MAX_CONCURRENT_DIAGNOSE)
                .collect()
                .await;
            indexed.sort_by_key(|(idx, _)| *idx);
            let items: Vec<Value> = indexed.into_iter().map(|(_, item)| item).collect();
            Ok(json!({"items": items}))
        }
        "startExport" => {
            let job_id = data["jobId"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 128)
                .ok_or("无效导出任务 ID")?
                .to_owned();
            let sources = extract_sources_param(data)?;
            let output_root_str = data["outputDir"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("请先选择导出目录")?;
            let output_root = PathBuf::from(output_root_str);

            let max_depth_raw = data["maxDepth"].as_i64().map(|v| v as i32).unwrap_or(3);
            let max_depth = if max_depth_raw < 0 {
                None
            } else {
                Some(max_depth_raw as usize)
            };
            let include_wiki_children = data["includeWikiChildren"].as_bool().unwrap_or(true);
            let compact_sheet = data["compactSheet"].as_bool().unwrap_or(true);
            let compact_whiteboard = data["compactWhiteboard"].as_bool().unwrap_or(true);
            let vlm_mode = VlmMode::from_str_opt(data["vlmMode"].as_str().unwrap_or("none"));
            let vlm_model = data["vlmModel"].as_str().unwrap_or("").trim().to_owned();
            let vlm_target: Option<VlmTarget> =
                if let Some(v) = data.get("vlmTarget").filter(|v| !v.is_null()) {
                    Some(
                        serde_json::from_value(v.clone())
                            .map_err(|e| format!("无效识图服务参数：{e}"))?,
                    )
                } else {
                    None
                };

            let creds = auth::resolve_credentials(
                http,
                explicit_app_id,
                explicit_app_secret,
                explicit_cfg.as_ref(),
            )
            .await?;
            let token = auth::ensure_valid_token(
                http,
                &creds,
                data["forceAuth"].as_bool().unwrap_or(false),
                open_browser,
                auth_cancel,
            )
            .await?;

            let client = FeishuClient::new(http.clone(), creds, token, cancel_token.clone());
            let options = ExportOptions {
                max_depth,
                include_wiki_children,
                compact_sheet,
                compact_whiteboard,
                vlm_mode,
                vlm_target,
                vlm_model,
            };
            let progress_lock = out_lock.clone();
            let progress: ProgressSink = Arc::new(move |payload| {
                emit_json_line(
                    &progress_lock,
                    &json!({"event": "progress", "payload": payload}),
                );
            });

            let multi = sources.len() > 1;
            let total = sources.len();
            let options = Arc::new(options);
            let mut indexed_results =
                stream::iter(sources.into_iter().enumerate().map(|(idx, src)| {
                    let http = http.clone();
                    let client = client.clone();
                    let options = options.clone();
                    let progress = progress.clone();
                    let cancel = cancel_token.clone();
                    let job_id = job_id.clone();
                    let target_dir = if multi {
                        output_root.join(format!("{:03}", idx + 1))
                    } else {
                        output_root.clone()
                    };
                    async move {
                        if cancel.is_cancelled() {
                            return None;
                        }
                        let res = run_single_root_export(
                            &http,
                            &client,
                            &src,
                            &target_dir,
                            &options,
                            &job_id,
                            idx,
                            progress,
                        )
                        .await;
                        Some((idx, res))
                    }
                }))
                .buffer_unordered(MAX_CONCURRENT_ROOTS)
                .filter_map(|item| async move { item })
                .collect::<Vec<_>>()
                .await;
            indexed_results.sort_by_key(|(idx, _)| *idx);
            let results: Vec<_> = indexed_results.into_iter().map(|(_, res)| res).collect();

            let succeeded = results.iter().filter(|r| r.ok).count();
            let failed = results.len() - succeeded;
            Ok(json!({
                "jobId": job_id,
                "canceled": cancel_token.is_cancelled(),
                "total": total,
                "succeeded": succeeded,
                "failed": failed,
                "outputDir": output_root.to_string_lossy(),
                "results": results,
            }))
        }
        _ => Err(format!("不支持的飞书导出操作：{op}")),
    }
}

fn extract_sources_param(data: &Value) -> Result<Vec<String>, String> {
    if let Some(arr) = data.get("sources").and_then(Value::as_array) {
        let mut out = Vec::new();
        for item in arr {
            if let Some(s) = item.as_str() {
                for parsed in parse_source_list(s) {
                    if !out.contains(&parsed) {
                        out.push(parsed);
                    }
                }
            }
        }
        if !out.is_empty() {
            return Ok(out);
        }
    }
    if let Some(raw) = data.get("text").and_then(Value::as_str) {
        let out = parse_source_list(raw);
        if !out.is_empty() {
            return Ok(out);
        }
    }
    Err("请至少输入一个飞书文档链接或 token".into())
}

async fn run_cli(raw_args: &[String]) {
    let mut app_id: Option<String> = None;
    let mut app_secret: Option<String> = None;
    let mut max_depth: i32 = 3;
    let mut wiki_children = true;
    let mut compact_sheet = true;
    let mut compact_whiteboard = true;
    let mut force_auth = false;
    let mut diagnose = false;
    let mut positional: Vec<String> = Vec::new();

    let mut i = 0;
    while i < raw_args.len() {
        match raw_args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "用法：xwx-feishu [选项] <source> <output_dir>\n\
                     选项：\n\
                       --app-id ID             显式指定飞书应用 app_id（默认自动使用公司 Vault）\n\
                       --app-secret SECRET     显式指定飞书应用 app_secret\n\
                       --max-depth N           正文外部参考链接最大递归深度（0=不爬取外链，-1=不限，默认 3）\n\
                       --wiki-children         导出知识库左侧目录树子文档（默认开启）\n\
                       --no-wiki-children      仅导出当前文档，不展开知识库目录树\n\
                       --no-compact-sheet      禁用稀疏表格原地紧凑化\n\
                       --no-compact-whiteboard 禁用白板 JSON 外置与结构化摘要\n\
                       --force-auth            忽略本地缓存，重新打开浏览器授权\n\
                       --diagnose              仅解析源文档信息，不写出文件"
                );
                std::process::exit(0);
            }
            "--app-id" if i + 1 < raw_args.len() => {
                app_id = Some(raw_args[i + 1].clone());
                i += 2;
            }
            "--app-secret" if i + 1 < raw_args.len() => {
                app_secret = Some(raw_args[i + 1].clone());
                i += 2;
            }
            "--max-depth" if i + 1 < raw_args.len() => {
                max_depth = raw_args[i + 1].parse::<i32>().unwrap_or(3);
                i += 2;
            }
            "--wiki-children" => {
                wiki_children = true;
                i += 1;
            }
            "--no-wiki-children" => {
                wiki_children = false;
                i += 1;
            }
            "--no-compact-sheet" => {
                compact_sheet = false;
                i += 1;
            }
            "--no-compact-whiteboard" => {
                compact_whiteboard = false;
                i += 1;
            }
            "--force-auth" => {
                force_auth = true;
                i += 1;
            }
            "--diagnose" => {
                diagnose = true;
                i += 1;
            }
            other if other.starts_with("--") => {
                eprintln!("未知参数：{other}");
                std::process::exit(2);
            }
            val => {
                positional.push(val.to_owned());
                i += 1;
            }
        }
    }

    if positional.len() < 2 && !(diagnose && positional.len() == 1) {
        eprintln!("缺少必填参数：<source> 和 <output_dir>。使用 --help 查看帮助。");
        std::process::exit(2);
    }
    let source = positional[0].clone();
    let output_dir = positional
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    let result: Result<(), String> = async {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .user_agent(concat!("XwX-Deck-Feishu/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| e.to_string())?;
        let creds =
            auth::resolve_credentials(&http, app_id.as_deref(), app_secret.as_deref(), None)
                .await?;
        let token = auth::ensure_valid_token(
            &http,
            &creds,
            force_auth,
            open_url_os,
            Arc::new(Notify::new()),
        )
        .await?;
        let client =
            FeishuClient::new(http.clone(), creds, token, Arc::new(CancelToken::default()));
        if diagnose {
            let desc = resolve_source_descriptor(&client, &source)
                .await
                .map_err(|e| e.to_string())?;
            println!(
                "{}",
                serde_json::to_string_pretty(&desc).unwrap_or_default()
            );
            return Ok(());
        }
        let options = ExportOptions {
            max_depth: if max_depth < 0 {
                None
            } else {
                Some(max_depth as usize)
            },
            include_wiki_children: wiki_children,
            compact_sheet,
            compact_whiteboard,
            vlm_mode: VlmMode::None,
            vlm_target: None,
            vlm_model: String::new(),
        };
        let progress: ProgressSink = Arc::new(|ev| {
            if let Some(msg) = ev["message"].as_str() {
                println!("[feishu-export] {msg}");
            }
        });
        let abs_out = if output_dir.is_absolute() {
            output_dir
        } else {
            std::env::current_dir()
                .map_err(|e| e.to_string())?
                .join(output_dir)
        };
        let res = run_single_root_export(
            &http, &client, &source, &abs_out, &options, "cli", 0, progress,
        )
        .await;
        if !res.ok {
            return Err(res.error.unwrap_or_else(|| "导出失败".into()));
        }
        println!("导出完成：{}", res.output_path.as_deref().unwrap_or(""));
        Ok(())
    }
    .await;

    if let Err(err) = result {
        eprintln!("导出失败：{err}");
        std::process::exit(1);
    }
}

fn open_url_os(url: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}
