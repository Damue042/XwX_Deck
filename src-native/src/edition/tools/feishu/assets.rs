//! Embedded Feishu & Document export worker launcher (`xwx-feishu`).
//! Spawns the current executable with `XWX_DECK_FEISHU_WORKER=1` so no external download is needed.
use std::path::PathBuf;
use tokio::process::Command;

pub(crate) async fn resolve_installed() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

pub(crate) async fn ensure_worker<F>(mut _on_progress: F) -> Result<Command, String>
where
    F: FnMut(u64, u64) + Send,
{
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    cmd.env("XWX_DECK_FEISHU_WORKER", "1").kill_on_drop(true);
    Ok(cmd)
}
