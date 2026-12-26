//! The desktop and stdio processes share a per-user device lease. The OS releases it on exit.
use crate::Result;
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

fn base(device: &str) -> Result<PathBuf> {
    if device.is_empty() || device.len() > 120 {
        return Err("无效设备标识".into());
    }
    #[cfg(test)]
    if let Some(dir) = std::env::var_os("XWX_ACTIVITY_TEST_DIR").filter(|v| !v.is_empty()) {
        let key: String = device.bytes().map(|v| format!("{v:02x}")).collect();
        return Ok(PathBuf::from(dir).join(key));
    }
    let home = std::env::var_os(if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "HOME"
    })
    .ok_or("找不到用户目录")?;
    let dir = PathBuf::from(home).join(".xwxdeck").join("device-agents");
    let key: String = device.bytes().map(|v| format!("{v:02x}")).collect();
    Ok(dir.join(key))
}
fn open_lock(path: &Path) -> Result<File> {
    fs::create_dir_all(path.parent().ok_or("缺少设备目录")?)?;
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    Ok(options.open(path.with_extension("lock"))?)
}

pub struct Lease {
    path: PathBuf,
    stop: PathBuf,
    _lock: File,
}
impl Lease {
    pub fn claim(device: &str, agent: &str, app: &str) -> Result<Self> {
        let path = base(device)?;
        let lock = open_lock(&path)?;
        lock.try_lock().map_err(|_| "设备正在被另一个客户端使用")?;
        let generation = random_id()?;
        let stop = path.with_extension(format!("{generation}.stop"));
        let tmp = path.with_extension("new");
        let note = json!({"device":device,"agent":agent,"title":app,"state":"working","generation":generation});
        let mut options = OpenOptions::new();
        options.create(true).truncate(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&tmp)?.write_all(note.to_string().as_bytes())?;
        fs::rename(tmp, &path)?;
        Ok(Self {
            path,
            stop,
            _lock: lock,
        })
    }
    pub fn stopped(&self) -> bool {
        self.stop.exists()
    }

    #[cfg(target_os = "macos")]
    pub fn stop_marker(&self) -> PathBuf {
        self.stop.clone()
    }

    /// 在 Deck 中向用户提问并等待回应，最多 45 秒。
    /// 超时返回 `None`，询问保持显示；客户端带上同一个编号再次调用时继续等待。
    pub async fn ask(
        &self,
        kind: &str,
        text: &str,
        details: &str,
        id: Option<&str>,
    ) -> Result<(String, Option<Value>)> {
        self.ask_for(kind, text, details, id, std::time::Duration::from_secs(45))
            .await
    }
    async fn ask_for(
        &self,
        kind: &str,
        text: &str,
        details: &str,
        id: Option<&str>,
        wait: std::time::Duration,
    ) -> Result<(String, Option<Value>)> {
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
                let ask = json!({"id":id,"kind":kind,"text":text.chars().take(300).collect::<String>(),"details":details.chars().take(2000).collect::<String>()});
                write_private(&pending, &ask)?;
                id
            }
        };
        let answer = self.path.with_extension(format!("{id}.answer"));
        let deadline = std::time::Instant::now() + wait;
        loop {
            if let Some(reply) = read_json(&answer)? {
                let _ = fs::remove_file(&answer);
                return Ok((id, Some(reply)));
            }
            if self.stopped() {
                return Err("任务已在 Deck 中停止".into());
            }
            if std::time::Instant::now() >= deadline {
                return Ok((id, None));
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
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

fn random_id() -> Result<String> {
    let mut random = [0u8; 12];
    getrandom::fill(&mut random).map_err(|e| e.to_string())?;
    Ok(random.iter().map(|v| format!("{v:02x}")).collect())
}
fn read_json(path: &Path) -> Result<Option<Value>> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
/// 先写临时文件再改名，读取方只会看到完整内容。
fn write_private(path: &Path, value: &Value) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", random_id()?));
    let mut options = OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(&tmp)?
        .write_all(value.to_string().as_bytes())?;
    fs::rename(tmp, path)?;
    Ok(())
}

/// Deck 中的回应：审批为允许或拒绝，交还时 `approved` 为 true。
pub fn answer(device: &str, id: &str, approved: bool, note: &str) -> Result<()> {
    let path = base(device)?;
    let pending = path.with_extension("ask");
    if !read_json(&pending)?.is_some_and(|ask| ask["id"] == id) {
        return Err("AI 已不再等待这次回应".into());
    }
    write_private(
        &path.with_extension(format!("{id}.answer")),
        &json!({"approved":approved,"note":note.chars().take(1000).collect::<String>()}),
    )?;
    let _ = fs::remove_file(pending);
    Ok(())
}
pub fn current(device: &str) -> Result<Option<Value>> {
    let path = base(device)?;
    if !path.is_file() {
        return Ok(None);
    }
    let lock = open_lock(&path)?;
    match lock.try_lock() {
        Ok(()) => return Ok(None),
        Err(std::fs::TryLockError::WouldBlock) => {}
        Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
    }
    let mut task = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if let Some(ask) = read_json(&path.with_extension("ask"))? {
        task["ask"] = ask;
    }
    Ok(Some(task))
}
pub async fn stop(device: &str, generation: &str) -> Result<()> {
    let path = base(device)?;
    let same = || -> Result<bool> {
        Ok(current(device)?.is_some_and(|task| task["generation"] == generation))
    };
    if !same()? {
        return Ok(());
    }
    let marker = path.with_extension(format!("{generation}.stop"));
    fs::write(&marker, [])?;
    for _ in 0..100 {
        if !same()? {
            let _ = fs::remove_file(&marker);
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Err("设备驱动仍在完成当前操作，停止请求已送达。".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一次完整的询问：AI 等待超时得到编号，Deck 回应后带编号的再次调用拿到结果。
    #[tokio::test]
    async fn ask_waits_returns_pending_then_reads_the_answer() {
        let home = std::env::temp_dir().join(format!("xwx-ask-{}", random_id().unwrap()));
        // SAFETY: 本模块只有这一个测试设置专用测试目录变量，不影响其他模块。
        unsafe { std::env::set_var("XWX_ACTIVITY_TEST_DIR", &home) };
        let lease = Lease::claim("U1", "Codex", "登录").unwrap();
        let (id, reply) = lease
            .ask_for(
                "handoff",
                "请输入验证码",
                "",
                None,
                std::time::Duration::ZERO,
            )
            .await
            .unwrap();
        assert!(reply.is_none());
        let shown = current("U1").unwrap().unwrap();
        assert_eq!(shown["ask"]["id"], id.as_str());
        assert_eq!(shown["ask"]["kind"], "handoff");
        assert!(answer("U1", "wrong", true, "").is_err());
        answer("U1", &id, true, "已输入").unwrap();
        assert!(current("U1").unwrap().unwrap().get("ask").is_none());
        let (_, reply) = lease
            .ask_for(
                "handoff",
                "请输入验证码",
                "",
                Some(&id),
                std::time::Duration::ZERO,
            )
            .await
            .unwrap();
        assert_eq!(reply.unwrap()["note"], "已输入");
        assert!(
            lease
                .ask_for("handoff", "x", "", Some(&id), std::time::Duration::ZERO)
                .await
                .is_err(),
            "an answered id cannot be reused"
        );
        drop(lease);
        let _ = std::fs::remove_dir_all(&home);
    }
}
