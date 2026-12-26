//! Host dispatcher for Excel / CSV workbook conversion using the embedded `xwx-feishu` worker.
//! Preserves path/symlink safety, output ownership tracking, and instant live cancellation.
use super::*;
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex as StdMutex},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

pub type Progress = Arc<dyn Fn(Value) + Send + Sync>;

#[derive(Clone)]
pub struct Excel {
    root: PathBuf,
    isolated: bool,
    inner: Arc<StdMutex<Inner>>,
}

#[derive(Default)]
struct Inner {
    jobs: HashMap<String, mpsc::Sender<()>>,
    outputs: BTreeSet<PathBuf>,
}

impl Excel {
    pub fn new(root: PathBuf, isolated: bool) -> Self {
        let outputs = read(&root.join("excel-outputs.json"))
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<Vec<PathBuf>>(&s).ok())
            .unwrap_or_default()
            .into_iter()
            .collect();
        Self {
            root,
            isolated,
            inner: Arc::new(StdMutex::new(Inner {
                outputs,
                ..Default::default()
            })),
        }
    }

    fn reload_outputs(&self) {
        if let Ok(Some(raw)) = read(&self.root.join("excel-outputs.json")) {
            if let Ok(list) = serde_json::from_str::<Vec<PathBuf>>(&raw) {
                if let Ok(mut guard) = self.inner.lock() {
                    for p in list {
                        guard.outputs.insert(p);
                    }
                }
            }
        }
    }

    fn path(&self, path: &Path) -> Result<()> {
        if !path.is_absolute()
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err("表格路径必须为绝对路径，不能包含上级目录".into());
        }
        if self.isolated && !path.starts_with(&self.root) {
            return Err("隔离转换只允许测试目录中的文件".into());
        }
        for part in path.ancestors() {
            if fs::symlink_metadata(part).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err("转换路径经过符号链接，原文件已保留".into());
            }
        }
        Ok(())
    }

    pub fn cancel(&self, id: &str) -> Result<()> {
        if let Some(tx) = self.inner.lock().map_err(err)?.jobs.get(id) {
            let _ = tx.try_send(());
        }
        Ok(())
    }

    pub fn output_path(&self, input: &Value) -> Result<PathBuf> {
        self.reload_outputs();
        let path = PathBuf::from(input.as_str().ok_or("无效输出路径")?);
        self.path(&path)?;
        if !self.inner.lock().map_err(err)?.outputs.contains(&path) {
            return Err("只允许打开本工具生成的文件".into());
        }
        let m = fs::symlink_metadata(&path).map_err(err)?;
        if !m.is_file() || m.len() > 32 * 1024 * 1024 {
            return Err("输出文件不是普通 Markdown 或超过读取上限".into());
        }
        Ok(path)
    }

    pub fn read_output(&self, input: &Value) -> Result<Value> {
        let path = self.output_path(input)?;
        let content = fs::read_to_string(&path).map_err(err)?;
        Ok(json!(content))
    }

    pub async fn run(
        &self,
        mut input: Value,
        provider: Option<Provider>,
        progress: Progress,
    ) -> Result<Value> {
        let id = text(&input, "jobId").to_owned();
        if id.is_empty() || id.len() > 128 {
            return Err("无效转换任务 ID".into());
        }
        let vlm = input["vlmEnabled"] == true;
        let model = text(&input, "modelId").trim().to_owned();
        if vlm && (provider.is_none() || model.is_empty()) {
            return Err("请先选择图片识别服务和模型，或关闭图片识别后继续转换".into());
        }
        if vlm
            && provider
                .as_ref()
                .is_some_and(|p| !p.subscription_account_id.is_empty())
        {
            return Err("订阅账号的图片识别接入尚未验证，请选择 API 服务后继续".into());
        }

        if let Some(obj) = input.as_object_mut() {
            obj.insert("dataRoot".into(), json!(self.root.to_string_lossy()));
            obj.insert("isolated".into(), json!(self.isolated));
            if let Some(p) = &provider {
                let protocols = super::vision_protocols(&self.root, p, &model);
                obj.insert(
                    "provider".into(),
                    json!({
                        "id": p.id,
                        "adapter": p.adapter,
                        "baseUrl": p.base_url,
                        "bearerToken": p.bearer_token,
                        "subscriptionAccountId": p.subscription_account_id,
                        "protocols": protocols,
                    }),
                );
            }
        }

        let (cancel_tx, mut cancel_rx) = mpsc::channel::<()>(1);
        {
            let mut state = self.inner.lock().map_err(err)?;
            if state.jobs.contains_key(&id) {
                return Err("此转换任务正在运行".into());
            }
            state.jobs.insert(id.clone(), cancel_tx);
        }

        let worker_bin = std::env::current_exe().map_err(err)?;
        let mut cmd = tokio::process::Command::new(&worker_bin);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        cmd.args(["--worker", "convertExcel"])
            .env("XWX_DECK_FEISHU_WORKER", "1")
            .env("XWX_DECK_CANCEL_ON_EOF", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = self.inner.lock().map(|mut s| s.jobs.remove(&id));
                return Err(format!("无法启动文档转换组件：{e}"));
            }
        };

        let mut stdin = child.stdin.take().ok_or("文档组件输入通道未打开")?;
        let mut payload_bytes = serde_json::to_vec(&input).map_err(err)?;
        payload_bytes.push(b'\n');
        stdin
            .write_all(&payload_bytes)
            .await
            .map_err(|e| format!("无法发送表格任务到文档组件：{e}"))?;
        let _ = stdin.flush().await;

        let stdin_holder = Arc::new(tokio::sync::Mutex::new(Some(stdin)));
        let cancel_stdin = stdin_holder.clone();
        let cancel_task = tokio::spawn(async move {
            if cancel_rx.recv().await.is_some() {
                if let Some(s) = cancel_stdin.lock().await.as_mut() {
                    let _ = s.write_all(b"{\"cmd\":\"cancel\"}\n").await;
                    let _ = s.flush().await;
                }
            }
        });

        let stdout = child.stdout.take().ok_or("文档组件输出通道未打开")?;
        let stderr = child.stderr.take();
        let stderr_task = tokio::spawn(async move {
            let mut buf = String::new();
            if let Some(mut e) = stderr {
                let _ = e.read_to_string(&mut buf).await;
            }
            buf
        });

        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let mut final_result: Option<Result<Value>> = None;

        loop {
            line.clear();
            match reader.read_line(&mut line).await {
                Ok(0) | Err(_) => break,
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
                                progress(p.clone());
                            }
                        }
                        Some("result") => {
                            if ev.get("ok").and_then(Value::as_bool) == Some(true) {
                                final_result =
                                    Some(Ok(ev.get("data").cloned().unwrap_or(Value::Null)));
                            } else {
                                final_result = Some(Err(ev
                                    .get("error")
                                    .and_then(Value::as_str)
                                    .unwrap_or("表格转换失败")
                                    .to_owned()));
                            }
                            break;
                        }
                        _ => {}
                    }
                }
            }
        }

        cancel_task.abort();
        drop(stdin_holder.lock().await.take());
        if tokio::time::timeout(Duration::from_secs(2), child.wait())
            .await
            .is_err()
        {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        let stderr_text = stderr_task.await.unwrap_or_default();
        let _ = self.inner.lock().map(|mut s| s.jobs.remove(&id));
        self.reload_outputs();

        if let Some(res) = final_result {
            res
        } else {
            let msg = stderr_text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("文档转换组件异常退出");
            Err(msg.to_owned())
        }
    }
}
