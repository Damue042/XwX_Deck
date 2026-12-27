//! AI 通过 MCP 操作已配对的 iPhone。命令经 XwX Phone 执行，每个操作完成后直接返回新屏幕。
use crate::ios_control::{request, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// 读屏时跳过的容器类型，它们没有可操作的内容。
const CONTAINERS: [&str; 4] = ["Other", "Window", "Application", "Key"];
/// `steps` 中允许的操作。
const STEP_TOOLS: [&str; 7] = ["tap", "swipe", "drag", "type", "press", "open", "wait"];

pub fn definitions() -> Vec<Value> {
    let text = json!({"type":"string","minLength":1});
    let flag = json!({"type":"boolean"});
    let ms = json!({"type":"integer","minimum":0,"maximum":60000});
    let element =
        json!({"type":"integer","minimum":1,"description":"屏幕列表中的元素编号，e5 填 5"});
    let at = json!({"type":"object","properties":{"x":{"type":"number"},"y":{"type":"number"}},"required":["x","y"],"additionalProperties":false});
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}});
    vec![
        tool("begin", "开始一个任务并返回当前屏幕。task 是显示给用户的一句话；app 填 Bundle ID 时先打开该应用。", json!({"task":text,"app":text}), &["task"]),
        tool("screen", "读取当前屏幕。每行一个元素，形如 e5 Cell「通用」(196,412)，坐标单位为点。image 为 true 时附带截图；wait_ms 先等待页面加载。", json!({"image":flag,"wait_ms":ms}), &[]),
        tool("tap", "点击元素或坐标，hold 为 true 时长按约 0.8 秒。返回新屏幕。", json!({"element":element,"x":{"type":"number"},"y":{"type":"number"},"hold":flag,"wait_ms":ms}), &[]),
        tool("swipe", "滑动。direction 是手指移动的方向，up 会看到下方内容；可用 element 限定在某个元素内，或直接给出 from 和 to。", json!({"direction":{"enum":["up","down","left","right"]},"element":element,"from":at,"to":at,"duration_ms":ms,"wait_ms":ms}), &[]),
        tool("drag", "按住起点，移动到 to 后松开，用于拖放和滑块。起点为 element 或 from。", json!({"element":element,"from":at,"to":at,"hold_ms":ms,"duration_ms":ms,"wait_ms":ms}), &["to"]),
        tool("zoom", "双指缩放当前页面。scale 大于 1 放大，小于 1 缩小。", json!({"scale":{"type":"number","exclusiveMinimum":0},"wait_ms":ms}), &["scale"]),
        tool("type", "在 element 或当前焦点输入框中输入文字。默认替换原有文字，append 为 true 时追加；enter 为 true 时输入后回车。", json!({"text":{"type":"string"},"element":element,"append":flag,"enter":flag,"wait_ms":ms}), &["text"]),
        tool("press", "按键：home、enter、delete、volume_up 或 volume_down。", json!({"key":{"enum":["home","enter","delete","volume_up","volume_down"]},"wait_ms":ms}), &["key"]),
        tool("open", "打开应用（填 Bundle ID）或链接（https:// 或应用的 URL Scheme），返回新屏幕。", json!({"target":text,"wait_ms":ms}), &["target"]),
        tool("apps", "列出已安装的应用和 Bundle ID，filter 按名称或 ID 筛选。名称为系统英文名，例如 Settings。", json!({"filter":{"type":"string"}}), &[]),
        tool("app_state", "查询应用是否在运行；quit 为 true 时强制结束该应用。", json!({"app":text,"quit":flag}), &["app"]),
        tool("wait", "等待 texts 中任一文字出现，gone 为 true 时等待全部消失。最长 45 秒，返回屏幕。", json!({"texts":{"type":"array","items":text,"minItems":1},"gone":flag,"timeout_ms":ms}), &["texts"]),
        tool("device", "读取机型、系统版本、屏幕方向和前台应用；rotate 切换屏幕方向。", json!({"rotate":{"enum":["portrait","landscape_left","landscape_right"]}}), &[]),
        tool("steps", "按顺序执行最多 50 步，遇到失败即停止。每步为 {\"tool\": 名称, \"args\": {...}}，可用 tap、swipe、drag、type、press、open 和 wait。", json!({"steps":{"type":"array","maxItems":50,"items":{"type":"object","properties":{"tool":{"enum":STEP_TOOLS},"args":{"type":"object"}},"required":["tool"]}}}), &["steps"]),
        tool("ask", "在 XwX Deck 中请用户确认，返回 approved 或 declined，以及用户的备注。它本身不授予任何权限。最多等待 45 秒，用户未回应时返回 ask_id，用相同参数加上 ask_id 再调用一次即可继续等待。", json!({"question":{"type":"string","minLength":1,"maxLength":300},"details":{"type":"string","maxLength":2000},"ask_id":text}), &["question"]),
        tool("hand_over", "请用户在手机上亲自操作，例如登录、输入验证码或解锁。用户在 XwX Deck 中交还后，返回备注和新屏幕。等待规则与 ask 相同。", json!({"reason":{"type":"string","minLength":1,"maxLength":300},"ask_id":text}), &["reason"]),
        tool("finish", "结束任务并释放手机，summary 写本次结果。", json!({"summary":{"type":"string"}}), &[]),
    ]
}

#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}
impl Rect {
    fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2., self.y + self.h / 2.)
    }
}

/// One client's control session on XwX Phone.
pub struct Session {
    device: String,
    id: String,
    refs: HashMap<u64, Rect>,
    wired_id: Option<u64>,
    _usage: std::fs::File,
}

fn arg_f64(args: &Value, key: &str) -> Option<f64> {
    args[key].as_f64().filter(|v| v.is_finite())
}
fn wait(args: &Value, default: u64) -> Duration {
    Duration::from_millis(args["wait_ms"].as_u64().unwrap_or(default).min(10000))
}
fn text(s: String) -> Value {
    json!({"content":[{"type":"text","text":s}]})
}

impl Session {
    pub async fn open(device: &str, app: Option<&str>) -> Result<Self> {
        // An unbound session follows the foreground app, so observing after Home or a link still works.
        let usage = crate::helper_usage::active(device).await?;
        crate::ios_control::ensure(device).await?;
        if crate::ios_control::phone_home(device, json!({"open": true})).await == Some(true) {
            return Err(crate::ios_control::PHONE_STOPPED.into());
        }
        let wired_id = crate::ios_control::wired_id(device).await?;
        let id = crate::ios_control::session(device, None).await?;
        let session = Session {
            device: device.into(),
            id,
            refs: HashMap::new(),
            wired_id,
            _usage: usage,
        };
        if let Some(app) = app {
            session
                .post("/wda/apps/launch", json!({"bundleId":app}))
                .await?;
        }
        Ok(session)
    }
    pub async fn close(&self) -> Result<()> {
        request(
            &self.device,
            "DELETE",
            &format!("/session/{}", self.id),
            None,
        )
        .await
        .map(|_| ())
    }
    async fn get(&self, path: &str) -> Result<Value> {
        request(
            &self.device,
            "GET",
            &format!("/session/{}{path}", self.id),
            None,
        )
        .await
    }
    async fn post(&self, path: &str, body: Value) -> Result<Value> {
        request(
            &self.device,
            "POST",
            &format!("/session/{}{path}", self.id),
            Some(body),
        )
        .await
    }
    async fn size(&self) -> Result<(f64, f64)> {
        let size = self.get("/window/size").await?;
        Ok((
            size["width"].as_f64().unwrap_or(0.),
            size["height"].as_f64().unwrap_or(0.),
        ))
    }

    /// Read the screen, number its elements and render one line per element.
    async fn screen(&mut self) -> Result<String> {
        let tree = self.get("/source?format=json").await?;
        let app = request(&self.device, "GET", "/wda/activeAppInfo", None)
            .await
            .ok();
        let mut lines = Vec::new();
        let mut keyboard = false;
        self.refs.clear();
        let mut stack = vec![&tree];
        while let Some(node) = stack.pop() {
            if let Some(children) = node["children"].as_array() {
                stack.extend(children.iter().rev());
            }
            let kind = node["type"].as_str().unwrap_or("");
            if kind == "Keyboard" || kind == "Key" {
                keyboard = true;
            }
            if node["isVisible"] != "1" || CONTAINERS.contains(&kind) {
                continue;
            }
            let label = node["label"]
                .as_str()
                .or(node["name"].as_str())
                .unwrap_or("")
                .trim();
            let value = node["value"].as_str().unwrap_or("").trim();
            if label.is_empty()
                && value.is_empty()
                && !matches!(
                    kind,
                    "Button" | "TextField" | "SecureTextField" | "SearchField" | "Switch" | "Cell"
                )
            {
                continue;
            }
            let r = &node["rect"];
            let rect = Rect {
                x: r["x"].as_f64().unwrap_or(0.),
                y: r["y"].as_f64().unwrap_or(0.),
                w: r["width"].as_f64().unwrap_or(0.),
                h: r["height"].as_f64().unwrap_or(0.),
            };
            if rect.w < 1. || rect.h < 1. {
                continue;
            }
            let n = self.refs.len() as u64 + 1;
            self.refs.insert(n, rect);
            let (cx, cy) = rect.center();
            let mut line = format!("e{n} {kind}「{label}」");
            if !value.is_empty() && value != label {
                line += &format!("={value}");
            }
            line += &format!("({},{})", cx.round(), cy.round());
            if node["isEnabled"] == "0" {
                line += " 不可用";
            }
            lines.push(line);
        }
        let (w, h) = self.size().await.unwrap_or((0., 0.));
        let head = format!(
            "# {}，{}×{}{}",
            app.as_ref()
                .and_then(|a| a["bundleId"].as_str())
                .unwrap_or("未知应用"),
            w,
            h,
            if keyboard { "，键盘已弹出" } else { "" }
        );
        Ok(std::iter::once(head)
            .chain(lines)
            .collect::<Vec<_>>()
            .join("\n"))
    }

    /// Wait for the page to settle, then report what was done followed by the new screen.
    async fn after(&mut self, done: &str, args: &Value, default_ms: u64) -> Result<Value> {
        tokio::time::sleep(wait(args, default_ms)).await;
        Ok(text(format!("ok {done}\n{}", self.screen().await?)))
    }

    fn element(&self, args: &Value) -> Option<Result<(f64, f64)>> {
        let n = args["element"].as_u64()?;
        Some(
            self.refs
                .get(&n)
                .map(Rect::center)
                .ok_or_else(|| format!("没有元素 e{n}，请先调用 screen 读取当前屏幕").into()),
        )
    }

    fn at(args: &Value, key: Option<&str>) -> Result<(f64, f64)> {
        let obj = key.map_or(args, |k| &args[k]);
        match (arg_f64(obj, "x"), arg_f64(obj, "y")) {
            (Some(x), Some(y)) if x >= 0. && y >= 0. => Ok((x, y)),
            _ => Err(match key {
                Some(k) => format!("缺少 {k}.x 和 {k}.y"),
                None => "需要 element，或 x 和 y".into(),
            }
            .into()),
        }
    }

    async fn pointer(
        &self,
        from: (f64, f64),
        to: (f64, f64),
        hold_ms: u64,
        move_ms: u64,
    ) -> Result<Value> {
        let mut steps = vec![
            json!({"type":"pointerMove","duration":0,"x":from.0.round(),"y":from.1.round()}),
            json!({"type":"pointerDown","button":0}),
        ];
        if hold_ms > 0 {
            steps.push(json!({"type":"pause","duration":hold_ms}));
        }
        steps.push(
            json!({"type":"pointerMove","duration":move_ms,"x":to.0.round(),"y":to.1.round()}),
        );
        steps.push(json!({"type":"pointerUp","button":0}));
        self.post("/actions", json!({"actions":[{"type":"pointer","id":"finger","parameters":{"pointerType":"touch"},"actions":steps}]})).await
    }

    pub async fn call(&mut self, name: &str, args: &Value) -> Result<Value> {
        let wired_id = crate::ios_control::wired_id(&self.device).await?;
        let known_wifi = wired_id.is_none() && crate::ios_wifi::address(&self.device)?.is_some();
        if self.wired_id != wired_id || known_wifi {
            // Probe before the next action so an interrupted tap or text entry is never replayed.
            if self.get("/window/size").await.is_err() {
                crate::ios_control::ensure(&self.device).await?;
                self.id = crate::ios_control::session(&self.device, None).await?;
                self.refs.clear();
            }
            self.wired_id = wired_id;
        }
        match name {
            "screen" => {
                if let Some(ms) = args["wait_ms"].as_u64() {
                    tokio::time::sleep(Duration::from_millis(ms.min(30000))).await;
                }
                let mut content = vec![json!({"type":"text","text":self.screen().await?})];
                if args["image"] == true {
                    content.push(self.shot().await?);
                }
                Ok(json!({"content":content}))
            }
            "tap" => {
                let (x, y) = self.element(args).unwrap_or_else(|| Self::at(args, None))?;
                let hold = args["hold"] == true;
                if hold {
                    self.post(
                        "/wda/touchAndHold",
                        json!({"x":x.round(),"y":y.round(),"duration":0.8}),
                    )
                    .await?;
                } else {
                    self.post("/wda/tap", json!({"x":x.round(),"y":y.round()}))
                        .await?;
                }
                self.after(
                    &format!(
                        "{} ({},{})",
                        if hold { "长按" } else { "点击" },
                        x.round(),
                        y.round()
                    ),
                    args,
                    400,
                )
                .await
            }
            "swipe" => {
                let duration = args["duration_ms"].as_u64().unwrap_or(300).clamp(50, 5000);
                let (from, to) = if let Some(direction) = args["direction"].as_str() {
                    let area = match args["element"].as_u64() {
                        Some(n) => *self
                            .refs
                            .get(&n)
                            .ok_or_else(|| format!("没有元素 e{n}，请先调用 screen"))?,
                        None => {
                            let (w, h) = self.size().await?;
                            Rect { x: 0., y: 0., w, h }
                        }
                    };
                    let (cx, cy) = area.center();
                    let (dx, dy) = (area.w * 0.3, area.h * 0.3);
                    match direction {
                        "up" => ((cx, cy + dy), (cx, cy - dy)),
                        "down" => ((cx, cy - dy), (cx, cy + dy)),
                        "left" => ((cx + dx, cy), (cx - dx, cy)),
                        _ => ((cx - dx, cy), (cx + dx, cy)),
                    }
                } else {
                    (Self::at(args, Some("from"))?, Self::at(args, Some("to"))?)
                };
                self.pointer(from, to, 0, duration).await?;
                self.after(
                    &format!(
                        "滑动 ({},{})→({},{})",
                        from.0.round(),
                        from.1.round(),
                        to.0.round(),
                        to.1.round()
                    ),
                    args,
                    500,
                )
                .await
            }
            "drag" => {
                let from = self
                    .element(args)
                    .unwrap_or_else(|| Self::at(args, Some("from")))?;
                let to = Self::at(args, Some("to"))?;
                let hold = args["hold_ms"].as_u64().unwrap_or(600).min(5000);
                self.pointer(
                    from,
                    to,
                    hold,
                    args["duration_ms"].as_u64().unwrap_or(600).clamp(50, 10000),
                )
                .await?;
                self.after("拖动", args, 500).await
            }
            "zoom" => {
                let scale = arg_f64(args, "scale")
                    .filter(|s| *s > 0.)
                    .ok_or("scale 须大于 0")?;
                self.post(
                    "/wda/pinch",
                    json!({"scale":scale,"velocity":if scale >= 1. { 1.0 } else { -1.0 }}),
                )
                .await?;
                self.after(&format!("缩放 {scale}"), args, 500).await
            }
            "type" => {
                let input = args["text"].as_str().ok_or("缺少 text")?;
                if let Some(point) = self.element(args) {
                    let (x, y) = point?;
                    self.post("/wda/tap", json!({"x":x.round(),"y":y.round()}))
                        .await?;
                    tokio::time::sleep(Duration::from_millis(400)).await;
                }
                if args["append"] != true {
                    if let Ok(active) = self.get("/element/active").await {
                        if let Some(id) = active["ELEMENT"].as_str() {
                            let _ = self.post(&format!("/element/{id}/clear"), json!({})).await;
                        }
                    }
                }
                let mut value = input.to_owned();
                if args["enter"] == true {
                    value.push('\n');
                }
                if !value.is_empty() {
                    self.post("/wda/keys", json!({"value":[value]})).await?;
                }
                self.after(&format!("输入 {} 个字符", input.chars().count()), args, 400)
                    .await
            }
            "press" => {
                let key = args["key"].as_str().unwrap_or("");
                match key {
                    "home" => {
                        request(&self.device, "POST", "/wda/homescreen", Some(json!({}))).await?
                    }
                    "enter" => self.post("/wda/keys", json!({"value":["\n"]})).await?,
                    "delete" => self.post("/wda/keys", json!({"value":["\u{8}"]})).await?,
                    "volume_up" => {
                        self.post("/wda/pressButton", json!({"name":"volumeUp"}))
                            .await?
                    }
                    "volume_down" => {
                        self.post("/wda/pressButton", json!({"name":"volumeDown"}))
                            .await?
                    }
                    other => return Err(format!("不支持的按键 {other}").into()),
                };
                self.after(&format!("按下 {key}"), args, 400).await
            }
            "open" => {
                let target = args["target"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("缺少 target")?;
                if target.contains("://") {
                    self.post("/url", json!({"url":target})).await?;
                } else {
                    self.post("/wda/apps/launch", json!({"bundleId":target}))
                        .await?;
                }
                self.after(&format!("打开 {target}"), args, 1200).await
            }
            "apps" => {
                let filter = args["filter"].as_str().unwrap_or("").to_lowercase();
                let lines: Vec<_> = installed_apps(&self.device)
                    .await?
                    .into_iter()
                    .filter(|(name, id)| {
                        filter.is_empty()
                            || name.to_lowercase().contains(&filter)
                            || id.to_lowercase().contains(&filter)
                    })
                    .map(|(name, id)| format!("{name}  {id}"))
                    .collect();
                Ok(text(if lines.is_empty() {
                    "没有匹配的应用".into()
                } else {
                    lines.join("\n")
                }))
            }
            "app_state" => {
                let app = args["app"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("缺少 app")?;
                if args["quit"] == true {
                    self.post("/wda/apps/terminate", json!({"bundleId":app}))
                        .await?;
                    return Ok(text(format!("ok 已结束 {app}")));
                }
                let state = self
                    .post("/wda/apps/state", json!({"bundleId":app}))
                    .await?;
                let label = match state.as_u64() {
                    Some(1) => "未运行",
                    Some(2) => "已挂起",
                    Some(3) => "后台运行",
                    Some(4) => "前台运行",
                    _ => "未知",
                };
                Ok(text(format!("{app} {label}")))
            }
            "wait" => {
                let wanted: Vec<&str> = args["texts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|t| !t.is_empty())
                    .collect();
                if wanted.is_empty() {
                    return Err("texts 至少需要一项".into());
                }
                let gone = args["gone"] == true;
                let limit =
                    Duration::from_millis(args["timeout_ms"].as_u64().unwrap_or(15000).min(45000));
                let started = Instant::now();
                loop {
                    let screen = self.screen().await?;
                    let hit = wanted.iter().find(|t| screen.contains(**t));
                    if hit.is_some() != gone {
                        let what = hit
                            .map(|t| t.to_string())
                            .unwrap_or_else(|| wanted.join("、"));
                        return Ok(text(format!(
                            "ok {}「{what}」\n{screen}",
                            if gone { "已消失" } else { "已出现" }
                        )));
                    }
                    if started.elapsed() >= limit {
                        return Ok(
                            json!({"isError":true,"content":[{"type":"text","text":format!("等待超时：{}\n{screen}", wanted.join("、"))}]}),
                        );
                    }
                    tokio::time::sleep(Duration::from_millis(700)).await;
                }
            }
            "device" => {
                if let Some(rotate) = args["rotate"].as_str() {
                    let value = match rotate {
                        "landscape_left" => "LANDSCAPE",
                        "landscape_right" => "UIA_DEVICE_ORIENTATION_LANDSCAPERIGHT",
                        _ => "PORTRAIT",
                    };
                    self.post("/orientation", json!({"orientation":value}))
                        .await?;
                }
                let info = request(&self.device, "GET", "/wda/device/info", None)
                    .await
                    .unwrap_or(Value::Null);
                let status = request(&self.device, "GET", "/status", None)
                    .await
                    .unwrap_or(Value::Null);
                let orientation = self.get("/orientation").await.unwrap_or(Value::Null);
                let app = request(&self.device, "GET", "/wda/activeAppInfo", None)
                    .await
                    .unwrap_or(Value::Null);
                let (w, h) = self.size().await.unwrap_or((0., 0.));
                let field = |v: &Value| v.as_str().unwrap_or("未知").to_owned();
                Ok(text(format!(
                    "机型 {}\n系统 iOS {}\n语言 {}\n外观 {}\n方向 {}\n屏幕 {}×{}\n前台 {}",
                    field(&info["model"]),
                    field(&status["os"]["version"]),
                    field(&info["currentLocale"]),
                    field(&info["userInterfaceStyle"]),
                    field(&orientation),
                    w,
                    h,
                    field(&app["bundleId"])
                )))
            }
            "steps" => {
                let steps = args["steps"].as_array().ok_or("缺少 steps")?;
                if steps.len() > 50 {
                    return Err("最多 50 步".into());
                }
                let mut results = Vec::new();
                for (i, step) in steps.iter().enumerate() {
                    let tool = step["tool"].as_str().unwrap_or("");
                    if !STEP_TOOLS.contains(&tool) {
                        results.push(format!("{}. {tool}：不能在 steps 中使用", i + 1));
                        break;
                    }
                    let mut step_args = step["args"].clone();
                    if !step_args.is_object() {
                        step_args = json!({});
                    }
                    if step_args.get("wait_ms").is_none() {
                        step_args["wait_ms"] = json!(250);
                    }
                    match Box::pin(self.call(tool, &step_args)).await {
                        Ok(v) if v["isError"] != true => {
                            results.push(format!("{}. {tool}：完成", i + 1))
                        }
                        Ok(v) => {
                            let first = v["content"][0]["text"]
                                .as_str()
                                .unwrap_or("失败")
                                .lines()
                                .next()
                                .unwrap_or("")
                                .to_owned();
                            results.push(format!("{}. {tool}：{first}", i + 1));
                            break;
                        }
                        Err(e) => {
                            results.push(format!("{}. {tool}：{e}", i + 1));
                            break;
                        }
                    }
                }
                Ok(text(format!(
                    "{}\n{}",
                    results.join("\n"),
                    self.screen().await?
                )))
            }
            _ => Err(format!("未知工具 {name}").into()),
        }
    }

    async fn shot(&self) -> Result<Value> {
        let data = self.get("/screenshot").await?;
        let data = data.as_str().ok_or("手机没有返回截图")?;
        STANDARD.decode(data).map_err(|_| "截图数据无效")?;
        Ok(json!({"type":"image","mimeType":"image/png","data":data}))
    }
}

async fn installed_apps(device: &str) -> Result<Vec<(String, String)>> {
    let out = tokio::process::Command::new("/usr/bin/xcrun")
        .args([
            "devicectl",
            "device",
            "info",
            "apps",
            "--device",
            device,
            "--include-all-apps",
            "--json-output",
            "/dev/stdout",
            "--quiet",
            "--timeout",
            "20",
        ])
        .output()
        .await?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr)
            .trim()
            .to_owned()
            .into());
    }
    let list: Value = serde_json::from_slice(&out.stdout)?;
    let mut apps: Vec<_> = list["result"]["apps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| {
            a["hidden"] != true
                && !a["bundleIdentifier"]
                    .as_str()
                    .is_some_and(|id| crate::ios_control::is_helper_bundle_for(Some(device), id))
        })
        .filter_map(|a| {
            Some((
                a["name"].as_str()?.to_owned(),
                a["bundleIdentifier"].as_str()?.to_owned(),
            ))
        })
        .collect();
    apps.sort();
    Ok(apps)
}
