//! Run the device worker from the same installed executable as the workbench.
use std::path::PathBuf;
use tokio::process::Command;

pub(crate) async fn worker() -> Result<Command, String> {
    let mut cmd = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    cmd.env("XWX_DECK_DEVICE_WORKER", "1")
        .env_remove("XWX_PHONE_INSTALL_PACKAGE")
        .kill_on_drop(true);
    Ok(cmd)
}

pub(crate) async fn cached_ios_phone() -> Option<PathBuf> {
    None
}

#[cfg(target_os = "macos")]
#[allow(dead_code)]
pub(crate) async fn call(
    op: &str,
    device: &str,
    data: Option<&serde_json::Value>,
) -> Result<serde_json::Value, String> {
    use std::process::Stdio;
    use tokio::io::AsyncWriteExt;
    let mut cmd = worker().await?;
    if op == "installHelper" {
        cmd.env(
            "XWX_PHONE_INSTALL_PACKAGE",
            data.and_then(serde_json::Value::as_str)
                .ok_or("请选择已签名的手机助手 IPA")?,
        );
    }
    cmd.args(["--workbench", op, device])
        .stdin(if data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    if let Some(data) = data {
        let mut stdin = child.stdin.take().ok_or("设备工具输入通道未打开")?;
        stdin
            .write_all(&serde_json::to_vec(data).map_err(|e| e.to_string())?)
            .await
            .map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().await.map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("设备工具返回无效结果：{e}"))
}
