//! Commands used by the macOS workbench. Standard output is the response channel.
use serde_json::{json, Value};
use std::io::Read;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use xwx_device::{identifier, ios_control, mcp, Result};

fn input() -> Result<Value> {
    let mut bytes = Vec::new();
    std::io::stdin().read_to_end(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}

/// Open the MJPEG stream and wait for the first frame part.
/// XwX Phone can keep answering `/status` while its screen capture is stuck, so a
/// response header alone does not prove the picture works.
async fn first_frame(device: &str) -> Result<(Box<dyn ios_control::DeviceStream>, Vec<u8>)> {
    let mut stream = ios_control::tunnel(device, ios_control::IMAGE_PORT)
        .await
        .map_err(|e| e.to_string())?;
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await?;
    let mut seen = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    let mut chunk = [0u8; 65536];
    loop {
        let n = tokio::time::timeout_at(deadline, stream.read(&mut chunk))
            .await
            .map_err(|_| "手机没有发送画面")??;
        if n == 0 {
            return Err("手机画面连接已关闭".into());
        }
        seen.extend_from_slice(&chunk[..n]);
        if seen
            .windows(15)
            .any(|w| w.eq_ignore_ascii_case(b"content-length:"))
        {
            return Ok((stream, seen));
        }
        if seen.len() > 64 * 1024 {
            return Err("画面响应无效".into());
        }
    }
}

async fn remove_device(device: &str) -> Result<()> {
    let mut errors = Vec::new();
    match xwx_device::activity::current(device) {
        Ok(Some(task)) => {
            if let Some(generation) = task["generation"].as_str() {
                if let Err(e) = xwx_device::activity::stop(device, generation).await {
                    errors.push(format!("结束任务失败：{e}"));
                }
            }
        }
        Err(e) => errors.push(e.to_string()),
        Ok(None) => {}
    }
    // Pairing removed in Finder or on the phone leaves nothing to stop or unpair.
    // If the record cannot be read, still try both so a real failure is reported.
    if ios_control::paired(device).unwrap_or(true) {
        match tokio::time::timeout(Duration::from_secs(4), ios_control::stop_helper(device)).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => errors.push(format!("未能确认手机助手已退出：{e}")),
            Err(_) => errors.push("停止手机助手超时".into()),
        }
        let unpair = tokio::process::Command::new("/usr/bin/xcrun")
            .args([
                "devicectl",
                "manage",
                "unpair",
                "--device",
                device,
                "--quiet",
                "--timeout",
                "8",
            ])
            .kill_on_drop(true)
            .output()
            .await;
        match unpair {
            Ok(out) if !out.status.success() => errors.push(format!(
                "取消配对失败（{}）：{}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            )),
            Err(e) => errors.push(format!("取消配对失败：{e}")),
            _ => {}
        }
    }
    if let Err(e) = xwx_device::ios_wifi::forget(device).await {
        errors.push(format!("清理无线连接失败：{e}"));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("；").into())
    }
}

pub async fn run(op: &str, device: &str) -> Result<()> {
    identifier(device)?;
    let result = match op {
        "frames" => {
            let resuming = std::env::var_os("XWX_DECK_RESUME_FRAME").is_some();
            if !resuming {
                ios_control::ensure(device)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            if ios_control::phone_home(device, json!({"open": !resuming})).await == Some(true) {
                return Err(ios_control::PHONE_STOPPED.into());
            }
            let (mut stream, head) = match first_frame(device).await {
                Ok(opened) => opened,
                Err(first) => {
                    if ios_control::phone_home(device, json!({})).await == Some(true) {
                        return Err(ios_control::PHONE_STOPPED.into());
                    }
                    if resuming
                        || ios_control::wired_id(device)
                            .await
                            .map_err(|e| e.to_string())?
                            .is_none()
                    {
                        return Err(json!({"retryable": true, "reason": first.to_string()})
                            .to_string()
                            .into());
                    }
                    if xwx_device::activity::current(device)?.is_some() {
                        return Err(
                            format!("画面未就绪，正在进行的客户端任务已保留：{first}").into()
                        );
                    }
                    eprintln!("画面无响应，正在重启 XwX Phone：{first}");
                    ios_control::restart(device)
                        .await
                        .map_err(|e| e.to_string())?;
                    first_frame(device).await.map_err(|_| {
                        "手机画面没有响应。XwX Phone 已重启，手机的测试服务仍未恢复，请重启手机后再连接。"
                    })?
                }
            };
            let mut out = tokio::io::stdout();
            out.write_all(&head).await?;
            let watch = async {
                let mut interval = tokio::time::interval(Duration::from_secs(1));
                loop {
                    interval.tick().await;
                    if ios_control::phone_home(device, json!({})).await == Some(true) {
                        break;
                    }
                }
            };
            tokio::select! {
                result = tokio::io::copy(&mut stream, &mut out) => {
                    if ios_control::phone_home(device, json!({})).await == Some(true) {
                        return Err(ios_control::PHONE_STOPPED.into());
                    }
                    let reason = result.err().map_or_else(|| "手机画面连接已关闭".into(), |error| error.to_string());
                    return Err(json!({"retryable": true, "reason": reason}).to_string().into());
                }
                () = watch => return Err(ios_control::PHONE_STOPPED.into()),
            }
        }
        "setWirelessAddress" => {
            let data = input()?;
            let ip = data["address"]
                .as_str()
                .ok_or("缺少 iPhone 地址")?
                .parse()?;
            xwx_device::ios_wifi::remember(device, ip)
                .await
                .map_err(|e| e.to_string())?;
            json!(ip.to_string())
        }
        "enableWireless" => json!(ios_control::prepare_wifi(device)
            .await
            .map_err(|e| e.to_string())?),
        "legacyIosWdaStatus" => mcp::legacy_usb_wda_status(device).await?,
        "stopIfIdle" => {
            ios_control::stop_if_idle(device)
                .await
                .map_err(|e| e.to_string())?;
            Value::Null
        }
        "removeDevice" => {
            remove_device(device).await?;
            Value::Null
        }
        "forgetWireless" => {
            xwx_device::ios_wifi::forget(device)
                .await
                .map_err(|e| e.to_string())?;
            Value::Null
        }
        "iosSetup" => {
            let ip = xwx_device::ios_wifi::address(device).map_err(|e| e.to_string())?;
            let wired = ios_control::wired_id(device)
                .await
                .map_err(|e| e.to_string())?;
            let step = match mcp::ios_setup(device) {
                Err(system_error) if wired.is_none() => {
                    let Some(ip) = ip else {
                        return Err(system_error);
                    };
                    xwx_device::ios_wifi::verify(device, ip)
                        .await
                        .map_err(|error| {
                            format!("{system_error}；已保存的无线地址也未连接：{error}")
                        })?;
                    "ready".into()
                }
                result => result?,
            };
            if step == "ready" && !ios_control::running(device).await {
                json!("start_helper")
            } else {
                json!(step)
            }
        }
        "requestUsbTrust" => {
            let step = mcp::ios_setup(device).unwrap_or_default();
            if matches!(
                step.as_str(),
                "ready"
                    | "start_helper"
                    | "update_helper"
                    | "update_helper_required"
                    | "install_helper"
                    | "developer_mode"
            ) {
                json!(step)
            } else {
                let state = xwx_device::usb_pair::request(device)?;
                if state == "paired" {
                    mcp::pair_ios(device)?;
                    let step = mcp::ios_setup(device)?;
                    if matches!(step.as_str(), "trust" | "usb_trust") {
                        return Err("USB 尚未就绪。请重新插线后点「重试连接」。".into());
                    }
                    json!(step)
                } else {
                    json!(state)
                }
            }
        }
        "startHelper" => {
            ios_control::ensure(device)
                .await
                .map_err(|e| e.to_string())?;
            Value::Null
        }
        "restartHelper" => {
            ios_control::restart(device)
                .await
                .map_err(|e| e.to_string())?;
            Value::Null
        }
        "rebootDevice" => {
            ios_control::reboot(device)
                .await
                .map_err(|e| e.to_string())?;
            Value::Null
        }
        "installHelper" => {
            mcp::repair_ios(device).await?;
            Value::Null
        }
        "pairDevice" => {
            mcp::pair_ios(device)?;
            Value::Null
        }
        "clientTask" => json!(xwx_device::activity::current(device)?),
        "answerAgent" => {
            let args = input()?;
            let id = args["id"].as_str().ok_or("缺少询问编号")?;
            xwx_device::activity::answer(
                device,
                id,
                args["approved"] == true,
                args["note"].as_str().unwrap_or(""),
            )?;
            Value::Null
        }
        "stopAgent" => {
            let args = input()?;
            let generation = args["generation"].as_str().ok_or("缺少设备任务编号")?;
            xwx_device::activity::stop(device, generation).await?;
            Value::Null
        }
        "iosAction" => {
            let mut args = input()?;
            let mut action = args["action"].take();
            let kind = args["op"].as_str().ok_or("缺少操作")?;
            let error = ios_control::desktop(device, kind, &args, &mut action)
                .await
                .err()
                .map(|e| e.to_string());
            json!({"device":device,"action":action,"ok":error.is_none(),"error":error})
        }
        _ => return Err("未知设备工具操作".into()),
    };
    println!("{}", serde_json::to_string(&result)?);
    Ok(())
}
