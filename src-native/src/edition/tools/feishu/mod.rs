//! Thin on-demand launcher for the standalone `xwx-feishu` export worker.
//! Heavy Feishu API/DocX/Sheet/Bitable/Board/VLM code lives in `src-native/feishu-tool/`
//! and is downloaded on demand when the user triggers a Feishu action.
mod assets;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{Emitter, Manager as TauriManager};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

pub const PROGRESS_EVENT: &str = "xwxdeck-feishu-progress";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FeishuConfig {
    pub version: u32,
    pub app_id: String,
    pub app_secret: String,
    pub output_dir: String,
    pub max_depth: i32,
    pub include_wiki_children: bool,
    pub compact_sheet: bool,
    pub compact_whiteboard: bool,
    pub vlm_mode: String,
}

impl FeishuConfig {
    pub fn default_config() -> Self {
        Self {
            version: 3,
            app_id: String::new(),
            app_secret: String::new(),
            output_dir: String::new(),
            max_depth: 3,
            include_wiki_children: true,
            compact_sheet: true,
            compact_whiteboard: true,
            vlm_mode: "none".to_owned(),
        }
    }

    pub fn normalized(mut self) -> Self {
        if self.version < 3 {
            self.version = 3;
            self.max_depth = 3;
            self.include_wiki_children = true;
            self.compact_sheet = true;
            self.compact_whiteboard = true;
            if !matches!(self.vlm_mode.as_str(), "none" | "whiteboards" | "all") {
                self.vlm_mode = "none".to_owned();
            }
        }
        self.app_id = self.app_id.trim().to_owned();
        self.app_secret = self.app_secret.trim().to_owned();
        self.output_dir = self.output_dir.trim().to_owned();
        if self.max_depth < -1 {
            self.max_depth = -1;
        }
        if !matches!(self.vlm_mode.as_str(), "none" | "whiteboards" | "all") {
            self.vlm_mode = "none".to_owned();
        }
        self
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VlmTarget {
    pub adapter: String,
    pub base_url: String,
    pub bearer_token: String,
    pub is_subscription: bool,
    pub protocols: Vec<String>,
}

fn default_output_dir(root: &Path) -> String {
    if std::env::args().any(|a| matches!(a.as_str(), "--pilot-root" | "--data-root")) {
        return root.join("MarkdownExport").to_string_lossy().into_owned();
    }
    #[cfg(windows)]
    if let Ok(exe) = std::env::current_exe() {
        if let Some(install_dir) = exe.parent() {
            return install_dir
                .join("MarkdownExport")
                .to_string_lossy()
                .into_owned();
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home)
            .join("Documents/XwX Deck/MarkdownExport")
            .to_string_lossy()
            .into_owned();
    }
    root.join("MarkdownExport").to_string_lossy().into_owned()
}

fn config_path(root: &Path) -> PathBuf {
    root.join("feishu-export-config.json")
}

fn load_config(root: &Path) -> FeishuConfig {
    let path = config_path(root);
    let mut cfg = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<FeishuConfig>(&s).ok())
        .map(FeishuConfig::normalized)
        .unwrap_or_else(FeishuConfig::default_config);
    if cfg.output_dir.is_empty() {
        cfg.output_dir = default_output_dir(root);
    }
    cfg
}

fn save_config(root: &Path, cfg: &FeishuConfig) -> Result<(), String> {
    fs::create_dir_all(root).map_err(|e| format!("无法创建配置目录：{e}"))?;
    let body = serde_json::to_string_pretty(&cfg.clone().normalized())
        .map_err(|e| format!("序列化配置失败：{e}"))?;
    let path = config_path(root);
    let mut tmp =
        tempfile::NamedTempFile::new_in(root).map_err(|e| format!("创建临时文件失败：{e}"))?;
    use std::io::Write;
    tmp.write_all(body.as_bytes())
        .map_err(|e| format!("写入配置失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o600));
    }
    tmp.as_file()
        .sync_all()
        .map_err(|e| format!("刷新配置失败：{e}"))?;
    tmp.persist(&path)
        .map_err(|e| format!("保存配置失败：{}", e.error))?;
    Ok(())
}

#[derive(Default)]
pub struct Manager {
    jobs: Mutex<HashMap<String, mpsc::Sender<()>>>,
    auth_cancel: Mutex<Option<mpsc::Sender<()>>>,
    outputs: Mutex<BTreeSet<PathBuf>>,
}

impl Manager {
    fn outputs_manifest_path(root: &Path) -> PathBuf {
        root.join("feishu-outputs.json")
    }

    fn load_recorded_outputs(&self, root: &Path) {
        let path = Self::outputs_manifest_path(root);
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(list) = serde_json::from_str::<Vec<PathBuf>>(&raw) {
                if let Ok(mut guard) = self.outputs.lock() {
                    for p in list {
                        guard.insert(p);
                    }
                }
            }
        }
    }

    fn record_output(&self, root: &Path, output_path: &Path) {
        self.load_recorded_outputs(root);
        if let Ok(mut guard) = self.outputs.lock() {
            guard.insert(output_path.to_path_buf());
            if let Ok(json_text) = serde_json::to_string(&*guard) {
                let _ = fs::write(Self::outputs_manifest_path(root), json_text);
            }
        }
    }

    fn validate_owned_output(&self, root: &Path, raw_path: &str) -> Result<PathBuf, String> {
        let path = PathBuf::from(raw_path);
        if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err("输出路径必须为绝对路径，不能包含上级目录".into());
        }
        self.load_recorded_outputs(root);
        let owned = self
            .outputs
            .lock()
            .map_err(|_| "状态锁异常")?
            .contains(&path);
        if !owned {
            return Err("只允许读取或打开本工具生成的导出结果".into());
        }
        Ok(path)
    }

    fn cancel_job(&self, job_id: &str) {
        if let Ok(guard) = self.jobs.lock() {
            if let Some(tx) = guard.get(job_id) {
                let _ = tx.try_send(());
            }
        }
    }

    fn cancel_auth(&self) {
        if let Ok(mut guard) = self.auth_cancel.lock() {
            if let Some(tx) = guard.take() {
                let _ = tx.try_send(());
            }
        }
    }
}

async fn run_worker_op(
    app: &tauri::AppHandle,
    op: &str,
    payload: Value,
    cancel_rx: Option<mpsc::Receiver<()>>,
    job_id_for_download: Option<&str>,
) -> Result<Value, String> {
    let app_dl = app.clone();
    let dl_job = job_id_for_download.map(str::to_owned);
    let mut cmd = assets::ensure_worker(move |done, total| {
        if let Some(job_id) = &dl_job {
            let pct = done
                .saturating_mul(100)
                .checked_div(total)
                .unwrap_or(0)
                .min(100);
            let msg = if pct >= 100 {
                "正在校验飞书导出组件".to_owned()
            } else {
                format!("正在下载飞书导出组件（{pct}%）")
            };
            let _ = app_dl.emit(
                PROGRESS_EVENT,
                json!({
                    "jobId": job_id,
                    "sourceIndex": 0,
                    "phase": "downloading",
                    "downloadPercent": pct,
                    "message": msg,
                }),
            );
        }
    })
    .await?;

    cmd.args(["--worker", op])
        .env("XWX_DECK_FEISHU_CANCEL_ON_EOF", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("无法启动飞书导出组件：{e}"))?;
    let mut stdin = child.stdin.take().ok_or("飞书导出组件输入通道未打开")?;
    let mut line_bytes = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
    line_bytes.push(b'\n');
    stdin
        .write_all(&line_bytes)
        .await
        .map_err(|e| format!("无法发送任务到飞书导出组件：{e}"))?;
    let _ = stdin.flush().await;

    let stdin_holder = Arc::new(tokio::sync::Mutex::new(Some(stdin)));
    let cancel_task = cancel_rx.map(|mut rx| {
        let stdin_cancel = stdin_holder.clone();
        tokio::spawn(async move {
            if rx.recv().await.is_some() {
                if let Some(mut s) = stdin_cancel.lock().await.take() {
                    let _ = s.write_all(b"{\"cmd\":\"cancel\"}\n").await;
                    let _ = s.flush().await;
                }
            }
        })
    });

    let stdout = child.stdout.take().ok_or("飞书导出组件输出通道未打开")?;
    let stderr = child.stderr.take();
    let stderr_task = tokio::spawn(async move {
        let mut buf = String::new();
        if let Some(mut err) = stderr {
            use tokio::io::AsyncReadExt;
            let _ = err.read_to_string(&mut buf).await;
        }
        buf
    });

    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let mut final_result: Option<Result<Value, String>> = None;

    loop {
        line.clear();
        match reader.read_line(&mut line).await {
            Ok(0) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(ev) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                match ev.get("event").and_then(Value::as_str) {
                    Some("progress") => {
                        if let Some(p) = ev.get("payload") {
                            let _ = app.emit(PROGRESS_EVENT, p.clone());
                        }
                    }
                    Some("openUrl") => {
                        if let Some(url) = ev.get("url").and_then(Value::as_str) {
                            let _ = app.opener().open_url(url, None::<&str>);
                        }
                    }
                    Some("result") => {
                        if ev.get("ok").and_then(Value::as_bool) == Some(true) {
                            final_result = Some(Ok(ev.get("data").cloned().unwrap_or(Value::Null)));
                        } else {
                            let msg = ev
                                .get("error")
                                .and_then(Value::as_str)
                                .unwrap_or("飞书导出失败")
                                .to_owned();
                            final_result = Some(Err(msg));
                        }
                        // Do not keep holding stdin open waiting for stdout EOF after receiving
                        // the terminal result event.
                        break;
                    }
                    _ => {}
                }
            }
            Err(_) => break,
        }
    }

    if let Some(task) = cancel_task {
        task.abort();
    }
    drop(stdin_holder.lock().await.take());
    if tokio::time::timeout(Duration::from_secs(2), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
        let _ = child.wait().await;
    }
    let stderr_text = stderr_task.await.unwrap_or_default();

    if let Some(res) = final_result {
        res
    } else {
        let msg = stderr_text
            .lines()
            .map(str::trim)
            .rfind(|l| !l.is_empty())
            .unwrap_or("飞书导出组件意外退出");
        Err(msg.to_owned())
    }
}

fn attach_custom_app_creds(mut payload: Value, cfg: &FeishuConfig) -> Value {
    if !cfg.app_id.is_empty() && !cfg.app_secret.is_empty() {
        if !payload.is_object() {
            payload = json!({});
        }
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("appId".into(), json!(cfg.app_id));
            obj.insert("appSecret".into(), json!(cfg.app_secret));
        }
    }
    payload
}

pub(crate) async fn call(
    app: &tauri::AppHandle,
    pilot: &crate::Shared,
    root: PathBuf,
    args: &[Value],
) -> Result<Value, String> {
    let action = args
        .first()
        .and_then(Value::as_str)
        .ok_or("缺少飞书导出操作名称")?;
    let data = args.get(1).cloned().unwrap_or(Value::Null);
    let mgr = app.state::<Manager>();

    match action {
        "getConfig" => {
            let cfg = load_config(&root);
            Ok(serde_json::to_value(cfg).map_err(|e| e.to_string())?)
        }
        "saveConfig" => {
            let mut cfg = load_config(&root);
            if let Some(v) = data.get("appId").and_then(Value::as_str) {
                cfg.app_id = v.trim().to_owned();
            }
            if let Some(v) = data.get("appSecret").and_then(Value::as_str) {
                cfg.app_secret = v.trim().to_owned();
            }
            if cfg.app_id.is_empty() != cfg.app_secret.is_empty() {
                return Err("请同时填写 App ID 和 App Secret，或同时清空".into());
            }
            if let Some(v) = data.get("outputDir").and_then(Value::as_str) {
                cfg.output_dir = v.trim().to_owned();
            }
            if let Some(v) = data.get("maxDepth").and_then(Value::as_i64) {
                cfg.max_depth = (v as i32).max(-1);
            }
            if let Some(v) = data.get("includeWikiChildren").and_then(Value::as_bool) {
                cfg.include_wiki_children = v;
            }
            if let Some(v) = data.get("compactSheet").and_then(Value::as_bool) {
                cfg.compact_sheet = v;
            }
            if let Some(v) = data.get("compactWhiteboard").and_then(Value::as_bool) {
                cfg.compact_whiteboard = v;
            }
            if let Some(v) = data.get("vlmMode").and_then(Value::as_str) {
                cfg.vlm_mode = v.trim().to_owned();
            }
            let normalized = cfg.normalized();
            save_config(&root, &normalized)?;
            Ok(serde_json::to_value(normalized).map_err(|e| e.to_string())?)
        }
        "getAuthStatus" => {
            // Never trigger a network download just to inspect status when opening the Tools page.
            if assets::resolve_installed().await.is_none() {
                return Ok(json!({
                    "authorized": false,
                    "canRefresh": false,
                    "userName": "",
                    "openId": "",
                    "appId": "",
                    "credentialSource": "not-installed",
                    "expiresAt": Value::Null,
                    "error": Value::Null,
                    "toolInstalled": false,
                }));
            }
            let cfg = load_config(&root);
            let payload = attach_custom_app_creds(Value::Null, &cfg);
            run_worker_op(app, "getAuthStatus", payload, None, None).await
        }
        "cancelAuth" => {
            mgr.cancel_auth();
            Ok(Value::Null)
        }
        "authorize" => {
            let (tx, rx) = mpsc::channel(1);
            {
                let mut slot = mgr.auth_cancel.lock().map_err(|_| "状态锁异常")?;
                if let Some(prev) = slot.replace(tx) {
                    let _ = prev.try_send(());
                }
            }
            let cfg = load_config(&root);
            let payload = attach_custom_app_creds(data, &cfg);
            let res = run_worker_op(app, "authorize", payload, Some(rx), Some("__auth__")).await;
            if let Ok(mut slot) = mgr.auth_cancel.lock() {
                *slot = None;
            }
            res
        }
        "clearAuth" => {
            let cfg = load_config(&root);
            let payload = attach_custom_app_creds(Value::Null, &cfg);
            run_worker_op(app, "clearAuth", payload, None, None).await
        }
        "chooseOutputDir" => {
            let initial = data
                .get("currentDir")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .filter(|p| p.is_dir());
            let mut dialog = app.dialog().file().set_title("选择文档导出目录");
            if let Some(dir) = initial {
                dialog = dialog.set_directory(dir);
            }
            let picked = dialog
                .blocking_pick_folder()
                .map(|p| p.into_path().map_err(|_| "无效目录路径".to_owned()))
                .transpose()?;
            Ok(json!(picked))
        }
        "diagnose" => {
            if data.get("silent").and_then(Value::as_bool) == Some(true)
                && assets::resolve_installed().await.is_none()
            {
                return Ok(json!({"items": [], "needsInstall": true}));
            }
            let cfg = load_config(&root);
            let payload = attach_custom_app_creds(data, &cfg);
            run_worker_op(app, "diagnose", payload, None, None).await
        }
        "cancelExport" => {
            let job_id = data
                .get("jobId")
                .and_then(Value::as_str)
                .or_else(|| data.as_str())
                .ok_or("缺少导出任务 ID")?;
            mgr.cancel_job(job_id);
            Ok(Value::Null)
        }
        "startExport" => {
            let job_id = data["jobId"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 128)
                .ok_or("无效导出任务 ID")?
                .to_owned();
            let output_root_str = data["outputDir"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("请先选择导出目录")?;
            let output_root = PathBuf::from(output_root_str);
            if !output_root.is_absolute()
                || output_root
                    .components()
                    .any(|c| matches!(c, Component::ParentDir))
            {
                return Err("导出目录必须为绝对路径，不能包含上级目录".into());
            }

            let cfg = load_config(&root);
            let max_depth = data["maxDepth"]
                .as_i64()
                .map(|v| v as i32)
                .unwrap_or(cfg.max_depth);
            let include_wiki_children = data["includeWikiChildren"]
                .as_bool()
                .unwrap_or(cfg.include_wiki_children);
            let compact_sheet = data["compactSheet"].as_bool().unwrap_or(cfg.compact_sheet);
            let compact_whiteboard = data["compactWhiteboard"]
                .as_bool()
                .unwrap_or(cfg.compact_whiteboard);
            let vlm_mode = data["vlmMode"]
                .as_str()
                .unwrap_or(&cfg.vlm_mode)
                .trim()
                .to_ascii_lowercase();
            let vlm_model = data["modelId"].as_str().unwrap_or("").trim().to_owned();

            let vlm_target = if matches!(vlm_mode.as_str(), "all" | "whiteboards" | "whiteboard") {
                let target = {
                    let p = pilot.lock().await;
                    p.feishu_vlm_context(&data, &vlm_model)
                };
                if target.is_none() || vlm_model.is_empty() {
                    return Err("已启用 VLM 识图，请先在设置中选择识别服务和视觉模型，或清除识别模型后继续。".into());
                }
                if target.as_ref().is_some_and(|t| t.is_subscription) {
                    return Err("订阅账号的图片识别接入尚未验证，请选择 API 服务后继续".into());
                }
                target
            } else {
                None
            };

            let (tx, rx) = mpsc::channel(1);
            {
                let mut jobs = mgr.jobs.lock().map_err(|_| "状态锁异常")?;
                if jobs.contains_key(&job_id) {
                    return Err("该导出任务正在运行".into());
                }
                jobs.insert(job_id.clone(), tx);
            }

            let worker_payload = attach_custom_app_creds(
                json!({
                    "jobId": job_id,
                    "sources": data.get("sources").cloned().unwrap_or(Value::Null),
                    "text": data.get("text").cloned().unwrap_or(Value::Null),
                    "outputDir": output_root_str,
                    "maxDepth": max_depth,
                    "includeWikiChildren": include_wiki_children,
                    "compactSheet": compact_sheet,
                    "compactWhiteboard": compact_whiteboard,
                    "vlmMode": vlm_mode,
                    "vlmModel": vlm_model,
                    "vlmTarget": vlm_target,
                    "forceAuth": data["forceAuth"].as_bool().unwrap_or(false),
                }),
                &cfg,
            );

            let res =
                run_worker_op(app, "startExport", worker_payload, Some(rx), Some(&job_id)).await;
            let _ = mgr.jobs.lock().map(|mut j| j.remove(&job_id));

            if let Ok(ref batch) = res {
                if let Some(results) = batch.get("results").and_then(Value::as_array) {
                    for item in results {
                        if let Some(p) = item.get("outputPath").and_then(Value::as_str) {
                            mgr.record_output(&root, Path::new(p));
                        }
                    }
                }
            }
            res
        }
        "readOutput" => {
            let raw = data
                .get("outputPath")
                .and_then(Value::as_str)
                .or_else(|| data.as_str())
                .ok_or("缺少输出文件路径")?;
            let path = mgr.validate_owned_output(&root, raw)?;
            let meta = fs::symlink_metadata(&path).map_err(|e| format!("无法读取文件：{e}"))?;
            if !meta.is_file() || meta.len() > 16 * 1024 * 1024 {
                return Err(
                    "文件不是普通 Markdown 或超过 16 MB 预览上限，请打开所在文件夹查看".into(),
                );
            }
            let content =
                fs::read_to_string(&path).map_err(|e| format!("读取 Markdown 失败：{e}"))?;
            Ok(json!(content))
        }
        "openOutput" => {
            let raw = data
                .get("outputPath")
                .and_then(Value::as_str)
                .or_else(|| data.as_str())
                .ok_or("缺少输出路径")?;
            let path = mgr.validate_owned_output(&root, raw)?;
            let target = if path.is_dir() {
                path.as_path()
            } else {
                path.parent().unwrap_or(path.as_path())
            };
            app.opener()
                .open_path(target.to_string_lossy(), None::<&str>)
                .map_err(|_| "无法打开输出目录".to_owned())?;
            Ok(Value::Null)
        }
        _ => Err(format!("不支持的飞书导出操作：{action}")),
    }
}

/// Delegates `XwX Deck --feishu-export ...` directly to the on-demand `xwx-feishu` worker binary.
pub(crate) fn run_cli(raw_args: &[String]) -> ! {
    let result = tauri::async_runtime::block_on(async {
        let mut cmd = assets::ensure_worker(|_, _| {}).await?;
        cmd.args(raw_args)
            .status()
            .await
            .map_err(|e| format!("无法运行飞书导出组件：{e}"))
    });
    match result {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_falls_back_to_install_dir_and_preserves_explicit_output_dir() {
        let dir = tempfile::tempdir().unwrap();
        let loaded = load_config(dir.path());
        #[cfg(windows)]
        {
            let expected = std::env::current_exe()
                .unwrap()
                .parent()
                .unwrap()
                .join("MarkdownExport")
                .to_string_lossy()
                .into_owned();
            assert_eq!(loaded.output_dir, expected);
        }
        assert!(!loaded.output_dir.is_empty());

        let mut custom = loaded.clone();
        custom.output_dir = dir
            .path()
            .join("CustomExports")
            .to_string_lossy()
            .into_owned();
        custom.app_id = "  cli_custom_demo  ".into();
        custom.app_secret = "  sec_custom_demo  ".into();
        save_config(dir.path(), &custom).unwrap();
        let reloaded = load_config(dir.path());
        assert_eq!(reloaded.output_dir, custom.output_dir);
        assert_eq!(reloaded.app_id, "cli_custom_demo");
        assert_eq!(reloaded.app_secret, "sec_custom_demo");

        let mut cleared = reloaded;
        cleared.app_id.clear();
        cleared.app_secret.clear();
        save_config(dir.path(), &cleared).unwrap();
        let restored = load_config(dir.path());
        assert!(restored.app_id.is_empty());
        assert!(restored.app_secret.is_empty());
    }
}
