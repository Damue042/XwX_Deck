use serde_json::{json, Value};
use std::io;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use xwx_device::ios_core::{self as ios, R};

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
        "iosSetup" => {
            let row = ios::setup(device).await?;
            if row["state"] == "online" {
                json!("ready")
            } else {
                let step = row["setup"].as_str().unwrap_or("");
                if step.is_empty() || step == "unknown" {
                    return Err(row["detail"].as_str().unwrap_or("手机未连接").to_owned());
                }
                json!(step)
            }
        }
        "pairDevice" | "requestUsbTrust" => {
            ios::pair(device).await?;
            Value::Null
        }
        "removeDevice" => {
            ios::unpair(device).await?;
            Value::Null
        }
        "mountDiskImage" => {
            let root = std::env::var_os("LOCALAPPDATA")
                .map(std::path::PathBuf::from)
                .ok_or("找不到本机应用数据目录")?
                .join("xwx-deck/device-tool");
            if !ios::has_disk_image(&root) {
                ios::download_disk_image(&root).await?;
            }
            ios::mount_disk_image(device, &root).await?;
            Value::Null
        }
        "mountLocalDiskImage" => {
            let path: String =
                serde_json::from_reader(io::stdin().lock()).map_err(|e| e.to_string())?;
            ios::mount_image_folder(device, std::path::Path::new(&path)).await?;
            Value::Null
        }
        "frames" | "h264" => return frames(device, op == "h264").await,
        "iosAction" => {
            let data: Value =
                serde_json::from_reader(io::stdin().lock()).map_err(|e| e.to_string())?;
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

async fn frames(device: &str, h264: bool) -> R<()> {
    let session = ios::session(device).await?;
    let mut rx = session.subscribe();
    let mut key_needed = true;
    let mut out = tokio::io::stdout();
    loop {
        let frame = if h264 {
            use tokio::sync::broadcast::error::RecvError;
            match tokio::time::timeout(Duration::from_secs(7), rx.recv()).await {
                Ok(Ok(frame)) if !key_needed || frame.key => {
                    key_needed = false;
                    frame.data.clone()
                }
                Ok(Ok(_)) => continue,
                Ok(Err(RecvError::Lagged(_))) => {
                    key_needed = true;
                    session.request_key_frame();
                    continue;
                }
                _ => return Err(session.error().unwrap_or_else(|| "手机画面已中断".into())),
            }
        } else {
            session.preview().await?
        };
        out.write_all(format!("Content-Length: {}\r\n\r\n", frame.len()).as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        out.write_all(&frame).await.map_err(|e| e.to_string())?;
        out.flush().await.map_err(|e| e.to_string())?;
    }
}
