//! 桌面工作台与各客户端 MCP 子进程共享的按用户设备租约和确认通道。
//! 进程退出时由操作系统自动释放文件锁，路径和文件格式与 macOS iOS worker 保持一致。
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn agents_dir() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("XWX_DEVICE_AGENTS_DIR").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    let home = std::env::var_os(if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "HOME"
    })
    .ok_or_else(|| "找不到用户目录".to_owned())?;
    Ok(PathBuf::from(home).join(".xwxdeck").join("device-agents"))
}

fn base(device: &str) -> Result<PathBuf, String> {
    if device.is_empty() || device.len() > 120 {
        return Err("无效设备标识".into());
    }
    let key: String = device.bytes().map(|v| format!("{v:02x}")).collect();
    Ok(agents_dir()?.join(key))
}

fn open_lock(path: &Path) -> Result<File, String> {
    fs::create_dir_all(path.parent().ok_or("缺少设备目录")?).map_err(|e| e.to_string())?;
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path.with_extension("lock"))
        .map_err(|e| e.to_string())
}

fn random_id() -> Result<String, String> {
    let mut random = [0u8; 12];
    getrandom::fill(&mut random).map_err(|e| e.to_string())?;
    Ok(random.iter().map(|v| format!("{v:02x}")).collect())
}

fn read_json(path: &Path) -> Result<Option<Value>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn write_private(path: &Path, value: &Value) -> Result<(), String> {
    let tmp = path.with_extension(format!("{}.tmp", random_id()?));
    let mut options = OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(&tmp)
        .and_then(|mut f| f.write_all(value.to_string().as_bytes()))
        .and_then(|_| fs::rename(&tmp, path))
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        })
}

pub(crate) struct Lease {
    path: PathBuf,
    stop: PathBuf,
    _lock: File,
}

impl Lease {
    pub(crate) fn claim(device: &str, agent: &str, title: &str) -> Result<Self, String> {
        let path = base(device)?;
        let lock = open_lock(&path)?;
        lock.try_lock()
            .map_err(|_| "设备正在被另一个客户端使用".to_owned())?;
        let generation = random_id()?;
        let stop = path.with_extension(format!("{generation}.stop"));
        let _ = fs::remove_file(path.with_extension("ask"));
        let note = json!({
            "device": device,
            "agent": agent,
            "title": title,
            "state": "working",
            "generation": generation,
        });
        write_private(&path, &note)?;
        Ok(Self {
            path,
            stop,
            _lock: lock,
        })
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stop.exists()
    }

    pub(crate) async fn ask(
        &self,
        kind: &str,
        text: &str,
        details: &str,
        id: Option<&str>,
    ) -> Result<(String, Option<Value>), String> {
        self.ask_for(kind, text, details, id, Duration::from_secs(45))
            .await
    }

    async fn ask_for(
        &self,
        kind: &str,
        text: &str,
        details: &str,
        id: Option<&str>,
        wait: Duration,
    ) -> Result<(String, Option<Value>), String> {
        let pending = self.path.with_extension("ask");
        let id = match id.filter(|id| !id.is_empty()) {
            Some(id) => {
                if id.len() > 40 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
                    return Err("ask_id 无效".into());
                }
                let waiting = read_json(&pending)?.is_some_and(|ask| ask["id"] == id);
                if !waiting && !self.path.with_extension(format!("{id}.answer")).is_file() {
                    return Err("这次询问已结束或不存在，请重新发起".into());
                }
                id.to_owned()
            }
            None => {
                let id = random_id()?;
                let ask = json!({
                    "id": id,
                    "kind": kind,
                    "text": text.chars().take(300).collect::<String>(),
                    "details": details.chars().take(2000).collect::<String>(),
                });
                write_private(&pending, &ask)?;
                id
            }
        };
        let answer = self.path.with_extension(format!("{id}.answer"));
        let deadline = Instant::now() + wait;
        loop {
            if let Some(reply) = read_json(&answer)? {
                let _ = fs::remove_file(&answer);
                return Ok((id, Some(reply)));
            }
            if self.stopped() {
                return Err("任务已在 Deck 中停止".into());
            }
            if Instant::now() >= deadline {
                return Ok((id, None));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_file(&self.stop);
        let _ = fs::remove_file(self.path.with_extension("ask"));
    }
}

pub(crate) fn answer(device: &str, id: &str, approved: bool, note: &str) -> Result<(), String> {
    let path = base(device)?;
    let pending = path.with_extension("ask");
    if !read_json(&pending)?.is_some_and(|ask| ask["id"] == id) {
        return Err("AI 已不再等待这次回应".into());
    }
    write_private(
        &path.with_extension(format!("{id}.answer")),
        &json!({
            "approved": approved,
            "note": note.chars().take(1000).collect::<String>(),
        }),
    )?;
    let _ = fs::remove_file(pending);
    Ok(())
}

pub(crate) fn current(device: &str) -> Result<Option<Value>, String> {
    let path = base(device)?;
    if !path.is_file() {
        return Ok(None);
    }
    let lock = open_lock(&path)?;
    match lock.try_lock() {
        Ok(()) => return Ok(None),
        Err(std::fs::TryLockError::WouldBlock) => {}
        Err(std::fs::TryLockError::Error(e)) => return Err(e.to_string()),
    }
    let mut task = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if let Some(ask) = read_json(&path.with_extension("ask"))? {
        task["ask"] = ask;
    }
    Ok(Some(task))
}

pub(crate) async fn stop(device: &str, generation: &str) -> Result<(), String> {
    if generation.is_empty()
        || generation.len() > 40
        || !generation.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err("无效的任务标识".into());
    }
    let path = base(device)?;
    let same = || -> Result<bool, String> {
        Ok(current(device)?.is_some_and(|task| task["generation"] == generation))
    };
    if !same()? {
        return Ok(());
    }
    let marker = path.with_extension(format!("{generation}.stop"));
    fs::write(&marker, []).map_err(|e| e.to_string())?;
    for _ in 0..100 {
        if !same()? {
            let _ = fs::remove_file(&marker);
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err("设备驱动仍在完成当前操作，停止请求已送达。".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn android_lease_supports_conflict_ask_handoff_and_stop() {
        let id = format!("android:test-{}", random_id().unwrap());
        let lease = Lease::claim(&id, "Codex", "检查设置").unwrap();
        assert!(Lease::claim(&id, "Claude", "其他任务").is_err());

        let shown = current(&id).unwrap().unwrap();
        assert_eq!(shown["agent"], "Codex");
        assert_eq!(shown["title"], "检查设置");
        let generation = shown["generation"].as_str().unwrap().to_owned();

        let (ask_id, reply) = lease
            .ask_for(
                "approval",
                "确认清除缓存吗？",
                "应用设置",
                None,
                Duration::ZERO,
            )
            .await
            .unwrap();
        assert!(reply.is_none());
        assert_eq!(current(&id).unwrap().unwrap()["ask"]["id"], ask_id);

        answer(&id, &ask_id, true, "可以清除").unwrap();
        assert!(current(&id).unwrap().unwrap().get("ask").is_none());
        let (_, reply) = lease
            .ask_for(
                "approval",
                "确认清除缓存吗？",
                "应用设置",
                Some(&ask_id),
                Duration::ZERO,
            )
            .await
            .unwrap();
        let reply = reply.unwrap();
        assert_eq!(reply["approved"], true);
        assert_eq!(reply["note"], "可以清除");

        let stopper = tokio::spawn({
            let id = id.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(40)).await;
                let marker = base(&id)
                    .unwrap()
                    .with_extension(format!("{generation}.stop"));
                fs::write(marker, []).unwrap();
            }
        });
        let stopped = lease
            .ask_for("handoff", "请输入验证码", "", None, Duration::from_secs(5))
            .await;
        stopper.await.unwrap();
        assert!(stopped.unwrap_err().contains("停止"));
        drop(lease);
        assert!(current(&id).unwrap().is_none());
    }
}
