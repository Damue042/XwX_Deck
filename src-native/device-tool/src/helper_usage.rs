//! Shared between the Deck workbench and its MCP workers. The OS releases the
//! shared lock when a consumer exits, including when a frame worker is killed.
use std::{
    fs::{self, File},
    io,
    path::PathBuf,
};

fn file(device: &str, role: &str) -> io::Result<File> {
    if device.is_empty()
        || device.len() > 120
        || !device
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "无效的苹果设备编号",
        ));
    }
    let home = std::env::var_os("HOME").ok_or_else(|| io::Error::other("找不到用户目录"))?;
    let dir = PathBuf::from(home).join(".xwxdeck/device-agents");
    fs::create_dir_all(&dir)?;
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(format!("{device}.{role}-lock")))
}

pub async fn active(device: &str) -> io::Result<File> {
    let file = file(device, "helper")?;
    tokio::task::spawn_blocking(move || {
        file.lock_shared()?;
        Ok(file)
    })
    .await?
}

pub fn idle(device: &str) -> io::Result<Option<File>> {
    let file = file(device, "helper")?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

pub async fn address_update(device: &str) -> io::Result<File> {
    let file = file(device, "address")?;
    tokio::task::spawn_blocking(move || {
        file.lock()?;
        Ok(file)
    })
    .await?
}
