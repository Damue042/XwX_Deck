use serde_json::{json, Value};
use std::io;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use xwx_device::ios_core::{self as ios, R};
use xwx_device::ios_legacy;

async fn ios_setup_step(device: &str) -> R<Value> {
    let row = ios::setup(device).await?;
    if row["state"] == "online" {
        let os = row["os"].as_str().unwrap_or("");
        if ios_legacy::supported(os) && !ios_legacy::running(device).await {
            Ok(json!("start_helper"))
        } else {
            Ok(json!("ready"))
        }
    } else {
        let step = row["setup"].as_str().unwrap_or("");
        if step.is_empty() || step == "unknown" {
            return Err(row["detail"].as_str().unwrap_or("手机未连接").to_owned());
        }
        Ok(json!(step))
    }
}

pub async fn run(args: &[String]) -> R<()> {
    let [op, device] = args else {
        return Err("缺少设备操作参数".into());
    };
    let result = match op.as_str() {
        "devices" => json!(ios::phones().await?),
        "enableWireless" => {
            ios::enable_wireless(device).await?;
            Value::Null
        }
        "iosSetup" => ios_setup_step(device).await?,
        "pairDevice" => {
            ios::pair(device).await?;
            Value::Null
        }
        "requestUsbTrust" => {
            ios::pair(device).await?;
            ios_setup_step(device).await?
        }
        "removeDevice" => {
            ios::unpair(device).await?;
            Value::Null
        }
        "mountDiskImage" => {
            let root = std::env::var_os("LOCALAPPDATA")
                .map(std::path::PathBuf::from)
                .ok_or("找不到本机应用数据目录")?
                .join("XwX Deck/device-tool");
            ios::ensure_and_mount_disk_image(device, &root).await?;
            Value::Null
        }
        "mountLocalDiskImage" => {
            let path: String =
                serde_json::from_reader(io::stdin().lock()).map_err(|e| e.to_string())?;
            ios::mount_image_folder(device, std::path::Path::new(&path)).await?;
            Value::Null
        }
        "installHelper" => {
            ios_legacy::install_helper(device).await?;
            Value::Null
        }
        "startHelper" => {
            ios_legacy::ensure_wda(device).await?;
            Value::Null
        }
        "restartHelper" => {
            ios_legacy::restart_wda(device).await?;
            Value::Null
        }
        "h264" => return video(device).await,
        "frames" => {
            if ios_legacy::is_legacy_device(device).await {
                return ios_legacy::stream_frames(device, stop_signal()).await;
            }
            return pictures(device).await;
        }
        "iosAction" => {
            let data: Value =
                serde_json::from_reader(io::stdin().lock()).map_err(|e| e.to_string())?;
            if ios_legacy::is_legacy_device(device).await {
                let receipt = ios_legacy::desktop_action(device, &data).await?;
                println!("{receipt}");
                return Ok(());
            }
            let control = ios::Controls::open(device).await?;
            let coord = |k: &str| {
                data[k]
                    .as_f64()
                    .filter(|v| (0.0..=1.0).contains(v))
                    .ok_or("无效触屏坐标")
            };
            let duration =
                Duration::from_secs_f64(data["duration"].as_f64().unwrap_or(0.3).clamp(0.01, 10.0));
            match data["op"].as_str() {
                Some("home") => control.home().await?,
                Some("tap" | "hold") => {
                    control
                        .tap(
                            coord("x")?,
                            coord("y")?,
                            if data["op"] == "hold" {
                                duration
                            } else {
                                Duration::from_millis(50)
                            },
                        )
                        .await?
                }
                Some("swipe" | "drag") => {
                    let hold = if data["op"] == "drag" {
                        Duration::from_secs_f64(
                            data["holdMs"].as_f64().unwrap_or(600.).clamp(0., 5000.) / 1000.,
                        )
                    } else {
                        Duration::ZERO
                    };
                    control
                        .swipe(
                            (coord("x")?, coord("y")?),
                            (coord("endX")?, coord("endY")?),
                            duration,
                            hold,
                        )
                        .await?
                }
                Some("zoom") => {
                    let scale = data["scale"]
                        .as_f64()
                        .filter(|n| n.is_finite() && *n > 0.)
                        .ok_or("无效缩放比例")?;
                    let start = 0.8 / scale.max(1.);
                    control
                        .pinch(
                            coord("x")?,
                            coord("y")?,
                            start,
                            start * scale,
                            Duration::from_millis(450),
                        )
                        .await?;
                }
                Some("input") => {
                    let submit = data["submit"] == true;
                    let s = data["text"].as_str().ok_or("缺少文字")?;
                    control
                        .type_text(
                            if submit {
                                s.strip_suffix('\n').unwrap_or(s)
                            } else {
                                s
                            },
                            submit,
                        )
                        .await?;
                }
                _ => return Err("不支持的 iPhone 操作".into()),
            }
            json!({"device":device,"ok":true,"action":data["action"]})
        }
        _ => return Err(format!("不支持的 iPhone 操作：{op}")),
    };
    println!("{result}");
    Ok(())
}

async fn send(out: &mut tokio::io::Stdout, frame: &[u8]) -> R<()> {
    out.write_all(format!("Content-Length: {}\r\n\r\n", frame.len()).as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    out.write_all(frame).await.map_err(|e| e.to_string())?;
    out.flush().await.map_err(|e| e.to_string())
}

/// 当由工作台通过 stdin 管道启动（设置 `XWX_DECK_STOP_ON_STDIN_EOF=1`）时，
/// 监听 stdin 关闭以主动停止媒体流，避免手机等待 10 秒心跳超时。
fn stop_signal() -> Option<tokio::sync::oneshot::Receiver<()>> {
    if std::env::var_os("XWX_DECK_STOP_ON_STDIN_EOF").is_none_or(|v| v != "1") {
        return None;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let mut stdin = tokio::io::stdin();
        let mut buf = [0u8; 64];
        loop {
            match stdin.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => continue,
            }
        }
        let _ = tx.send(());
    });
    Some(rx)
}

async fn wait_stop(stop: &mut Option<tokio::sync::oneshot::Receiver<()>>) {
    if let Some(rx) = stop.as_mut() {
        let _ = rx.await;
        *stop = None;
    } else {
        std::future::pending::<()>().await;
    }
}

/// 连续截图。所有系统都支持，iOS 27 以前只能用这种方式。
async fn pictures(device: &str) -> R<()> {
    let mut stop = stop_signal();
    let mut control = ios::Controls::open(device).await?;
    let mut out = tokio::io::stdout();
    loop {
        let res = tokio::select! {
            _ = wait_stop(&mut stop) => return Ok(()),
            res = control.preview() => res,
        };
        let frame = match res {
            Ok(frame) => frame,
            // 数据线拔掉后改走 Wi-Fi，继续推送画面。
            Err(error) if control.unplugged().await => {
                control = ios::Controls::open(device)
                    .await
                    .map_err(|e| format!("{error}；{e}"))?;
                continue;
            }
            Err(error) => return Err(error),
        };
        if send(&mut out, &frame).await.is_err() {
            return Ok(());
        }
    }
}

/// iOS 27 起的 H.264 画面流。
async fn video(device: &str) -> R<()> {
    let mut stop = stop_signal();
    let mut session = ios::session(device).await?;
    let mut rx = session.subscribe();
    let mut key_needed = true;
    let mut out = tokio::io::stdout();
    loop {
        use tokio::sync::broadcast::error::RecvError;
        let recv = tokio::select! {
            _ = wait_stop(&mut stop) => {
                ios::close(device).await;
                return Ok(());
            }
            res = tokio::time::timeout(Duration::from_secs(7), rx.recv()) => res,
        };
        let frame: R<Vec<u8>> = match recv {
            Ok(Ok(frame)) if !key_needed || frame.key => {
                key_needed = false;
                Ok(frame.data.clone())
            }
            Ok(Ok(_)) => continue,
            Ok(Err(RecvError::Lagged(_))) => {
                key_needed = true;
                session.request_key_frame();
                continue;
            }
            _ => Err(session.error().unwrap_or_else(|| "手机画面已中断".into())),
        };
        let frame = match frame {
            Ok(frame) => frame,
            // 数据线拔掉后改走 Wi-Fi，继续推送画面。
            Err(error) if session.unplugged().await => {
                session = ios::reopen(device)
                    .await
                    .map_err(|e| format!("{error}；{e}"))?;
                rx = session.subscribe();
                key_needed = true;
                continue;
            }
            Err(error) => return Err(error),
        };
        if send(&mut out, &frame).await.is_err() {
            ios::close(device).await;
            return Ok(());
        }
    }
}
