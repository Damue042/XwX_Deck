//! Windows CoreDevice MCP uses screenshots and normalized touch coordinates.
use super::{ios_core, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

pub fn tools() -> Value {
    let text = json!({"type":"string","minLength":1});
    let position = json!({"type":"number","minimum":0,"maximum":1});
    let point = json!({"type":"object","properties":{"x":position,"y":position},"required":["x","y"],"additionalProperties":false});
    let duration = json!({"type":"integer","minimum":50,"maximum":10000});
    let tool = |name, description, properties: Value, required: &[&str]| json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}});
    json!({"tools":[
        tool("begin", "连接手机，可用 Bundle ID 指定要打开的应用。", json!({"app":text,"task":text}), &[]),
        tool("screen", "读取当前画面，返回 JPEG 截图。", json!({}), &[]),
        tool("tap", "点击画面，x 和 y 均为 0 到 1 的屏幕比例。", json!({"x":position,"y":position}), &["x","y"]),
        tool("swipe", "在两个位置之间滑动，坐标为 0 到 1 的屏幕比例。", json!({"from":point,"to":point}), &["from","to"]),
        tool("drag", "按住起点再拖动到终点，坐标为 0 到 1 的屏幕比例。", json!({"from":point,"to":point,"hold_ms":{"type":"integer","minimum":0,"maximum":5000},"duration_ms":duration}), &["from","to"]),
        tool("zoom", "在画面中心双指缩放。scale 大于 1 放大，小于 1 缩小。", json!({"scale":{"type":"number","exclusiveMinimum":0}}), &["scale"]),
        tool("apps", "列出可见应用的名称和 Bundle ID，可按名称或 ID 筛选。", json!({"filter":{"type":"string"}}), &[]),
        tool("type", "在当前焦点输入框中输入文字。", json!({"text":text}), &["text"]),
        tool("open", "用 Bundle ID 打开应用。", json!({"target":text}), &["target"]),
        tool("press", "返回主屏幕。", json!({"key":{"enum":["home"]}}), &["key"]),
        tool("finish", "结束任务并释放手机。", json!({"summary":{"type":"string"}}), &[]),
    ]})
}

#[derive(Default)]
pub struct Phone(Option<Arc<ios_core::Session>>);

impl Phone {
    pub async fn begin(&mut self, device: &str, app: Option<&str>) -> Result<()> {
        let session = ios_core::session(device).await?;
        if let Some(bundle) = app.filter(|s| !s.is_empty()) {
            if let Err(error) = session.launch(bundle).await {
                ios_core::close(device).await;
                return Err(error.into());
            }
        }
        self.0 = Some(session);
        Ok(())
    }

    pub async fn close(&mut self, device: &str) {
        if self.0.take().is_some() {
            ios_core::close(device).await;
        }
    }

    pub async fn call(&self, name: &str, args: &Value) -> Result<Value> {
        let s = self.0.as_ref().ok_or("请先调用 begin")?;
        let point = |v: &Value| -> Result<(f64, f64)> {
            let coord = |key: &str| {
                v[key]
                    .as_f64()
                    .filter(|n| (0.0..=1.0).contains(n))
                    .ok_or("坐标须在 0 到 1 之间")
            };
            Ok((coord("x")?, coord("y")?))
        };
        match name {
            "screen" => {
                let jpeg = s.preview().await?;
                return Ok(
                    json!({"content":[{"type":"image","mimeType":"image/jpeg","data":STANDARD.encode(jpeg)}]}),
                );
            }
            "tap" => {
                let (x, y) = point(args)?;
                s.tap(x, y, Duration::from_millis(60)).await?;
            }
            "swipe" | "drag" => {
                let (duration, hold) = if name == "drag" {
                    let millis = |key: &str, default, min, max| match args.get(key) {
                        None => Ok(default),
                        Some(value) => value
                            .as_u64()
                            .filter(|n| (min..=max).contains(n))
                            .ok_or_else(|| format!("{key} 须在 {min} 到 {max} 毫秒之间")),
                    };
                    (
                        millis("duration_ms", 600, 50, 10000)?,
                        millis("hold_ms", 600, 0, 5000)?,
                    )
                } else {
                    (350, 0)
                };
                s.swipe(
                    point(&args["from"])?,
                    point(&args["to"])?,
                    Duration::from_millis(duration),
                    Duration::from_millis(hold),
                )
                .await?
            }
            "zoom" => {
                let scale = args["scale"]
                    .as_f64()
                    .filter(|n| n.is_finite() && *n > 0.0)
                    .ok_or("scale 须大于 0")?;
                let start = 0.8 / scale.max(1.0);
                s.pinch(0.5, 0.5, start, start * scale, Duration::from_millis(450))
                    .await?;
            }
            "apps" => {
                let filter = args["filter"].as_str().unwrap_or("").to_lowercase();
                let mut apps = s
                    .apps(false)
                    .await?
                    .into_iter()
                    .map(|(bundle, name)| format!("{name} ({bundle})"))
                    .filter(|line| line.to_lowercase().contains(&filter))
                    .collect::<Vec<_>>();
                apps.sort();
                return Ok(json!({"content":[{"type":"text","text":apps.join("\n")}]}));
            }
            "type" => {
                s.type_text(args["text"].as_str().ok_or("缺少文字")?, false)
                    .await?
            }
            "press" if args["key"] == "home" => s.home().await?,
            "open" => {
                s.launch(
                    args["target"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or("缺少 Bundle ID")?,
                )
                .await?
            }
            _ => return Err(format!("不支持的工具或参数：{name}").into()),
        }
        Ok(json!({"content":[{"type":"text","text":"操作已执行"}]}))
    }
}
