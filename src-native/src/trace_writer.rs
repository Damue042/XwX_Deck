//! Trace writer lease: the latest start always takes over.
//! Starting writes a fresh lease without checking or waiting for any previous
//! owner. A previous writer sees the replaced lease on its next write and stops.
use super::*;

pub(super) struct Lease {
    path: PathBuf,
    source: String,
    borrowed: bool,
}
impl Lease {
    pub(super) fn acquire(root: &Path) -> Result<Self> {
        let path = root.join("trace-writer.lock");
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| "Trace 租约随机数不可用")?;
        let id: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
        let source = json!({"version":1,"pid":std::process::id(),"leaseId":id,"startedAt":storage::iso(millis())}).to_string();
        fs::write(&path, &source).map_err(err)?;
        Ok(Self {
            path,
            source,
            borrowed: false,
        })
    }
    /// One-off history edits while Trace is off in this window. They neither
    /// take over nor block another window that is recording.
    pub(super) fn borrow(root: &Path) -> Result<Self> {
        let path = root.join("trace-writer.lock");
        let source = read(&path)?.unwrap_or_default();
        Ok(Self {
            path,
            source,
            borrowed: true,
        })
    }
    pub(super) fn validate(&self) -> Result<()> {
        if read(&self.path)?.unwrap_or_default() != self.source {
            return Err(
                "Trace 已由另一个 XwX Deck 窗口接管，本窗口停止写入；历史记录已保留".into(),
            );
        }
        Ok(())
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if !self.borrowed && read(&self.path).is_ok_and(|s| s.as_deref() == Some(&self.source)) {
            let _ = fs::remove_file(&self.path);
        }
    }
}
