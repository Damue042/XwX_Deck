//! Android 真机 MCP 服务（stdio JSON-RPC）。
//! 与 iOS 自有工具保持统一的工具名称、屏幕元素编号格式与 Deck 确认/交还/停止协议。
use super::android::{frame_size, shell_word, Adb, Android};
use super::device_activity::Lease;
use base64::{engine::general_purpose::STANDARD, Engine};
use quick_xml::{events::Event, Reader};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub(super) const STEP_TOOLS: [&str; 11] = [
    "tap", "hold", "swipe", "drag", "type", "input", "press", "home", "back", "open", "wait",
];

const BASE_TOOLS_JSON: &str = r#"[
{"name":"begin","description":"开始一个任务并返回当前屏幕。task 是显示给用户的一句话；app 填 Android 应用包名时先打开该应用。","inputSchema":{"type":"object","properties":{"task":{"type":"string","minLength":1},"app":{"type":"string","minLength":1},"activity":{"type":"string","minLength":1}},"required":["task"],"additionalProperties":false}},
{"name":"screen","description":"读取当前屏幕。每行一个元素，形如 e5 TextView「通用」(540,812)，坐标单位为像素。image 为 true 时附带截图；wait_ms 先等待页面加载。","inputSchema":{"type":"object","properties":{"image":{"type":"boolean"},"wait_ms":{"type":"integer","minimum":0,"maximum":60000}},"required":[],"additionalProperties":false}},
{"name":"tap","description":"点击元素或坐标，hold 为 true 时长按约 0.8 秒。返回新屏幕。","inputSchema":{"type":"object","properties":{"element":{"type":"integer","minimum":1,"description":"屏幕列表中的元素编号，e5 填 5"},"x":{"type":"number"},"y":{"type":"number"},"hold":{"type":"boolean"},"duration_ms":{"type":"integer","minimum":0,"maximum":60000},"wait_ms":{"type":"integer","minimum":0,"maximum":60000}},"required":[],"additionalProperties":false}},
{"name":"swipe","description":"滑动。direction 是手指移动的方向，up 会看到下方内容；可用 element 限定在某个元素内，或直接给出 from 和 to。","inputSchema":{"type":"object","properties":{"direction":{"enum":["up","down","left","right"]},"element":{"type":"integer","minimum":1,"description":"屏幕列表中的元素编号，e5 填 5"},"from":{"type":"object","properties":{"x":{"type":"number"},"y":{"type":"number"}},"required":["x","y"],"additionalProperties":false},"to":{"type":"object","properties":{"x":{"type":"number"},"y":{"type":"number"}},"required":["x","y"],"additionalProperties":false},"duration_ms":{"type":"integer","minimum":0,"maximum":60000},"wait_ms":{"type":"integer","minimum":0,"maximum":60000}},"required":[],"additionalProperties":false}},
{"name":"drag","description":"按住起点，移动到 to 后松开，用于拖放和滑块。起点为 element 或 from。","inputSchema":{"type":"object","properties":{"element":{"type":"integer","minimum":1,"description":"屏幕列表中的元素编号，e5 填 5"},"from":{"type":"object","properties":{"x":{"type":"number"},"y":{"type":"number"}},"required":["x","y"],"additionalProperties":false},"to":{"type":"object","properties":{"x":{"type":"number"},"y":{"type":"number"}},"required":["x","y"],"additionalProperties":false},"hold_ms":{"type":"integer","minimum":0,"maximum":60000},"duration_ms":{"type":"integer","minimum":0,"maximum":60000},"wait_ms":{"type":"integer","minimum":0,"maximum":60000}},"required":["to"],"additionalProperties":false}},
{"name":"zoom","description":"缩放当前页面。scale 大于 1 放大，小于 1 缩小。","inputSchema":{"type":"object","properties":{"scale":{"type":"number","exclusiveMinimum":0},"wait_ms":{"type":"integer","minimum":0,"maximum":60000}},"required":["scale"],"additionalProperties":false}},
{"name":"type","description":"在 element 或当前焦点输入框中输入文字（支持中文与特殊符号）。默认替换原有文字，append 为 true 时追加；enter 为 true 时输入后回车。","inputSchema":{"type":"object","properties":{"text":{"type":"string"},"element":{"type":"integer","minimum":1,"description":"屏幕列表中的元素编号，e5 填 5"},"append":{"type":"boolean"},"enter":{"type":"boolean"},"submit":{"type":"boolean"},"wait_ms":{"type":"integer","minimum":0,"maximum":60000}},"required":["text"],"additionalProperties":false}},
{"name":"press","description":"按键：home、back、enter、delete、volume_up、volume_down 或 recent。","inputSchema":{"type":"object","properties":{"key":{"enum":["home","back","enter","delete","volume_up","volume_down","recent"]},"wait_ms":{"type":"integer","minimum":0,"maximum":60000}},"required":["key"],"additionalProperties":false}},
{"name":"open","description":"打开应用（填包名或 包名/Activity）或链接（https:// 或应用 Scheme），返回新屏幕。","inputSchema":{"type":"object","properties":{"target":{"type":"string","minLength":1},"wait_ms":{"type":"integer","minimum":0,"maximum":60000}},"required":["target"],"additionalProperties":false}},
{"name":"apps","description":"列出已安装的 Android 应用包名，filter 按包名筛选。","inputSchema":{"type":"object","properties":{"filter":{"type":"string"}},"required":[],"additionalProperties":false}},
{"name":"app_state","description":"查询应用是否在运行；quit 为 true 时强制结束该应用。","inputSchema":{"type":"object","properties":{"app":{"type":"string","minLength":1},"quit":{"type":"boolean"}},"required":["app"],"additionalProperties":false}},
{"name":"wait","description":"等待 texts 中任一文字出现，gone 为 true 时等待全部消失。最长 45 秒，返回屏幕。","inputSchema":{"type":"object","properties":{"texts":{"type":"array","items":{"type":"string","minLength":1},"minItems":1},"gone":{"type":"boolean"},"timeout_ms":{"type":"integer","minimum":0,"maximum":60000}},"required":["texts"],"additionalProperties":false}},
{"name":"device","description":"读取机型、Android 版本、屏幕方向和前台应用；rotate 切换屏幕方向。","inputSchema":{"type":"object","properties":{"rotate":{"enum":["portrait","landscape_left","landscape_right"]}},"required":[],"additionalProperties":false}},
{"name":"steps","description":"按顺序执行最多 50 步，遇到失败即停止。每步为 {\"tool\": 名称, \"args\": {...}}，可用 tap、hold、swipe、drag、type、input、press、home、back、open 和 wait。","inputSchema":{"type":"object","properties":{"steps":{"type":"array","maxItems":50,"items":{"type":"object","properties":{"tool":{"enum":["tap","hold","swipe","drag","type","input","press","home","back","open","wait"]},"args":{"type":"object"}},"required":["tool"]}}},"required":["steps"],"additionalProperties":false}},
{"name":"ask","description":"在 XwX Deck 中请用户确认，返回 approved 或 declined，以及用户的备注。它本身不授予任何权限。最多等待 45 秒，用户未回应时返回 ask_id，用相同参数加上 ask_id 再调用一次即可继续等待。","inputSchema":{"type":"object","properties":{"question":{"type":"string","minLength":1,"maxLength":300},"details":{"type":"string","maxLength":2000},"ask_id":{"type":"string","minLength":1}},"required":["question"],"additionalProperties":false}},
{"name":"hand_over","description":"请用户在手机上亲自操作，例如登录、输入验证码或解锁。用户在 XwX Deck 中交还后，返回备注和新屏幕。等待规则与 ask 相同。","inputSchema":{"type":"object","properties":{"reason":{"type":"string","minLength":1,"maxLength":300},"ask_id":{"type":"string","minLength":1}},"required":["reason"],"additionalProperties":false}},
{"name":"finish","description":"结束任务并释放手机，summary 写本次结果。","inputSchema":{"type":"object","properties":{"summary":{"type":"string"}},"required":[],"additionalProperties":false}}
]"#;

pub(super) fn tool_definitions(is_harmony: bool) -> Vec<Value> {
    let mut tools: Vec<Value> = serde_json::from_str(BASE_TOOLS_JSON).expect("static mcp tools");
    if is_harmony {
        for tool in &mut tools {
            match tool["name"].as_str().unwrap_or("") {
                "begin" => {
                    tool["description"] = Value::String("开始一个任务并返回当前屏幕。task 是显示给用户的一句话；app 填鸿蒙应用 Bundle Name 时先打开该应用。".into());
                    tool["inputSchema"]["properties"]["ability"] =
                        json!({"type": "string", "minLength": 1});
                }
                "screen" => {
                    tool["description"] = Value::String("读取当前屏幕。每行一个元素，形如 e5 Text「通用」(540,812)，坐标单位为像素。image 为 true 时附带截图；wait_ms 先等待页面加载。".into());
                }
                "open" => {
                    tool["description"] = Value::String("打开应用（填 Bundle Name 或 BundleName/AbilityName）或链接（https:// 或应用 Scheme），返回新屏幕。".into());
                }
                "apps" => {
                    tool["description"] = Value::String(
                        "列出已安装的鸿蒙应用 Bundle Name，filter 按名称筛选。".into(),
                    );
                }
                "device" => {
                    tool["description"] =
                        Value::String("读取机型、HarmonyOS 版本、屏幕方向和前台应用。".into());
                }
                _ => {}
            }
        }
    }
    tools
}

pub(crate) fn definitions() -> Vec<Value> {
    tool_definitions(false)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Rect {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) w: i32,
    pub(super) h: i32,
}

impl Rect {
    pub(super) fn center(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
}

pub(super) fn parse_bounds(raw: &str) -> Option<Rect> {
    let rest = raw.trim().strip_prefix('[')?;
    let (first, second) = rest.split_once("][")?;
    let second = second.strip_suffix(']')?;
    let (x1, y1) = first.split_once(',')?;
    let (x2, y2) = second.split_once(',')?;
    let (x1, y1): (i32, i32) = (x1.trim().parse().ok()?, y1.trim().parse().ok()?);
    let (x2, y2): (i32, i32) = (x2.trim().parse().ok()?, y2.trim().parse().ok()?);
    let (w, h) = (x2 - x1, y2 - y1);
    (w >= 2 && h >= 2).then_some(Rect { x: x1, y: y1, w, h })
}

fn short_class(full: &str) -> &str {
    full.rsplit('.')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("View")
}

fn container_only(kind: &str) -> bool {
    matches!(
        kind,
        "FrameLayout"
            | "LinearLayout"
            | "RelativeLayout"
            | "ConstraintLayout"
            | "CoordinatorLayout"
            | "ViewGroup"
            | "View"
            | "ScrollView"
            | "HorizontalScrollView"
            | "NestedScrollView"
            | "RecyclerView"
            | "ListView"
            | "GridView"
            | "ViewPager"
            | "ViewPager2"
    )
}

/// 将 `uiautomator dump` 的 XML 解析成统一的编号元素行与坐标引用表。
fn format_hierarchy(
    xml: &str,
    fallback_app: &str,
    size: (u32, u32),
    keyboard: bool,
) -> (String, HashMap<u64, Rect>) {
    let mut refs = HashMap::new();
    let mut lines = Vec::new();
    let mut detected_pkg = String::new();
    let start = xml
        .find("<?xml")
        .or_else(|| xml.find("<hierarchy"))
        .unwrap_or(0);
    let end = xml.rfind('>').map(|i| i + 1).unwrap_or(xml.len());
    let slice = if start < end { &xml[start..end] } else { "" };

    let mut reader = Reader::from_str(slice);
    let mut max_right = size.0 as i32;
    let mut max_bottom = size.1 as i32;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e) | Event::Empty(ref e)) if e.name().as_ref() == b"node" => {
                let mut class = String::new();
                let mut package = String::new();
                let mut text = String::new();
                let mut desc = String::new();
                let mut hint = String::new();
                let mut bounds = String::new();
                let mut clickable = false;
                let mut long_clickable = false;
                let mut checkable = false;
                let mut checked = false;
                let mut enabled = true;

                for attr in e.attributes().flatten() {
                    let Some(val) = std::str::from_utf8(&attr.value)
                        .ok()
                        .and_then(|s| quick_xml::escape::unescape(s).ok())
                    else {
                        continue;
                    };
                    match attr.key.as_ref() {
                        b"class" => class = val.into_owned(),
                        b"package" => package = val.into_owned(),
                        b"text" => text = val.trim().to_owned(),
                        b"content-desc" => desc = val.trim().to_owned(),
                        b"hint" => hint = val.trim().to_owned(),
                        b"bounds" => bounds = val.into_owned(),
                        b"clickable" => clickable = val.as_ref() == "true",
                        b"long-clickable" => long_clickable = val.as_ref() == "true",
                        b"checkable" => checkable = val.as_ref() == "true",
                        b"checked" => checked = val.as_ref() == "true",
                        b"enabled" => enabled = val.as_ref() != "false",
                        _ => {}
                    }
                }
                if detected_pkg.is_empty()
                    && !package.is_empty()
                    && package != "com.android.systemui"
                {
                    detected_pkg = package.clone();
                }
                let Some(rect) = parse_bounds(&bounds) else {
                    continue;
                };
                max_right = max_right.max(rect.x + rect.w);
                max_bottom = max_bottom.max(rect.y + rect.h);

                let kind = short_class(&class);
                let is_input = kind.contains("EditText") || kind == "AutoCompleteTextView";
                let has_words = !text.is_empty() || !desc.is_empty() || !hint.is_empty();
                let interactive = clickable || long_clickable || checkable || is_input;
                if !has_words && (container_only(kind) || !interactive) {
                    continue;
                }

                let (label, mut value) = if is_input {
                    let base = if !hint.is_empty() {
                        hint.as_str()
                    } else if !desc.is_empty() {
                        desc.as_str()
                    } else {
                        text.as_str()
                    };
                    let val = if !text.is_empty() && text != base {
                        text.clone()
                    } else {
                        String::new()
                    };
                    (base.to_owned(), val)
                } else {
                    let primary = if !text.is_empty() {
                        text.as_str()
                    } else if !desc.is_empty() {
                        desc.as_str()
                    } else {
                        hint.as_str()
                    };
                    let extra = if !text.is_empty() && !desc.is_empty() && desc != text {
                        desc.clone()
                    } else {
                        String::new()
                    };
                    (primary.to_owned(), extra)
                };
                if checkable && value.is_empty() {
                    value = if checked {
                        "已开启".into()
                    } else {
                        "已关闭".into()
                    };
                }

                let n = refs.len() as u64 + 1;
                refs.insert(n, rect);
                let (cx, cy) = rect.center();
                let clean_label = label.replace('\n', " ");
                let mut line = format!("e{n} {kind}「{clean_label}」");
                if !value.is_empty() {
                    line.push('=');
                    line.push_str(&value.replace('\n', " "));
                }
                line.push_str(&format!("({cx},{cy})"));
                if !enabled {
                    line.push_str(" 不可用");
                }
                lines.push(line);
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }

    let app = if !fallback_app.is_empty() {
        fallback_app
    } else if !detected_pkg.is_empty() {
        detected_pkg.as_str()
    } else {
        "未知应用"
    };
    let width = if size.0 > 0 {
        size.0
    } else {
        max_right.max(0) as u32
    };
    let height = if size.1 > 0 {
        size.1
    } else {
        max_bottom.max(0) as u32
    };
    let head = format!(
        "# {app}，{width}×{height}{}",
        if keyboard { "，键盘已弹出" } else { "" }
    );
    (
        std::iter::once(head)
            .chain(lines)
            .collect::<Vec<_>>()
            .join("\n"),
        refs,
    )
}

fn parse_window_meta(meta: &str) -> (String, (u32, u32), bool) {
    let mut app = String::new();
    let mut focus_pkg = String::new();
    let mut size = (0u32, 0u32);
    let mut keyboard = false;
    for line in meta.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.split("cur=").nth(1) {
            if let Some(tok) = rest.split_ascii_whitespace().next() {
                if let Some((w, h)) = tok.split_once('x') {
                    if let (Ok(w), Ok(h)) = (w.parse(), h.parse()) {
                        size = (w, h);
                    }
                }
            }
        } else if size == (0, 0) {
            if let Some(rest) = trimmed.strip_prefix("Physical size:") {
                if let Some((w, h)) = rest.trim().split_once('x') {
                    if let (Ok(w), Ok(h)) = (w.parse(), h.parse()) {
                        size = (w, h);
                    }
                }
            }
        }
        if trimmed.contains("mCurrentFocus=") {
            for word in trimmed.split([' ', '{', '}']) {
                if let Some((pkg, _)) = word.split_once('/') {
                    if pkg.contains('.') {
                        focus_pkg = pkg.to_owned();
                    }
                }
            }
        }
        if trimmed.contains("mFocusedApp=") {
            for word in trimmed.split_ascii_whitespace() {
                if let Some((pkg, _)) = word.split_once('/') {
                    if pkg.contains('.') {
                        app = pkg.to_owned();
                    }
                }
            }
        }
        if trimmed.contains("mInputShown=true") {
            keyboard = true;
        }
    }
    let chosen = if !focus_pkg.is_empty() {
        focus_pkg
    } else {
        app
    };
    (chosen, size, keyboard)
}

fn valid_package(pkg: &str) -> bool {
    !pkg.is_empty()
        && pkg.len() <= 160
        && pkg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/'))
}

pub(super) fn arg_f64(args: &Value, key: &str) -> Option<f64> {
    args[key].as_f64().filter(|v| v.is_finite())
}

pub(super) fn wait_duration(args: &Value, default_ms: u64) -> Duration {
    Duration::from_millis(args["wait_ms"].as_u64().unwrap_or(default_ms).min(10000))
}

pub(super) fn text_content(s: String) -> Value {
    json!({"content":[{"type":"text","text":s}]})
}

struct Session {
    adb: Adb,
    device_id: String,
    refs: HashMap<u64, Rect>,
    last_size: (u32, u32),
}

impl Session {
    async fn serial(&self) -> Result<String, String> {
        self.adb.online(&self.device_id).await
    }

    async fn open_target(
        &self,
        serial: &str,
        target: &str,
        activity: Option<&str>,
    ) -> Result<(), String> {
        if target.contains("://") {
            let cmd = format!(
                "am start -a android.intent.action.VIEW -d {}",
                shell_word(target)
            );
            let out = self.adb.shell(serial, &cmd).await?;
            if out.contains("Error:") {
                return Err(format!("无法打开链接：{out}"));
            }
            return Ok(());
        }
        if !valid_package(target) {
            return Err("无效的 Android 应用包名".into());
        }
        if let Some(act) = activity.filter(|s| !s.is_empty()) {
            if !valid_package(act) {
                return Err("无效的 Activity 名称".into());
            }
            let component = if act.contains('/') {
                act.to_owned()
            } else {
                format!("{target}/{act}")
            };
            let out = self
                .adb
                .shell(serial, &format!("am start -n {}", shell_word(&component)))
                .await?;
            if out.contains("Error:") {
                return Err(format!("无法启动应用 {component}：{out}"));
            }
            return Ok(());
        }
        if target.contains('/') {
            let out = self
                .adb
                .shell(serial, &format!("am start -n {}", shell_word(target)))
                .await?;
            if out.contains("Error:") {
                return Err(format!("无法启动应用 {target}：{out}"));
            }
            return Ok(());
        }
        let resolved = self
            .adb
            .shell(
                serial,
                &format!(
                    "cmd package resolve-activity --brief -c android.intent.category.LAUNCHER {}",
                    shell_word(target)
                ),
            )
            .await
            .unwrap_or_default();
        if let Some(component) = resolved
            .lines()
            .map(str::trim)
            .rfind(|line| line.contains('/') && !line.contains(' '))
        {
            let out = self
                .adb
                .shell(serial, &format!("am start -n {}", shell_word(component)))
                .await?;
            if !out.contains("Error:") {
                return Ok(());
            }
        }
        let out = self
            .adb
            .shell(
                serial,
                &format!(
                    "monkey -p {} -c android.intent.category.LAUNCHER 1",
                    shell_word(target)
                ),
            )
            .await?;
        if out.contains("No activities found") || out.contains("monkey aborted") {
            return Err(format!("找不到可启动的应用：{target}"));
        }
        Ok(())
    }

    async fn read_screen(&mut self) -> Result<String, String> {
        let serial = self.serial().await?;
        for attempt in 0..2 {
            let dump_fut = async {
                let direct = self
                    .adb
                    .run_with_timeout(
                        Some(&serial),
                        &["exec-out", "uiautomator", "dump", "/dev/tty"],
                        Duration::from_secs(12),
                    )
                    .await
                    .ok()
                    .map(|b| String::from_utf8_lossy(&b).into_owned())
                    .filter(|s| s.contains("<hierarchy"));
                if let Some(xml) = direct {
                    return Ok::<String, String>(xml);
                }
                self.adb
                    .shell(
                        &serial,
                        "uiautomator dump --compressed /data/local/tmp/xwx-dump.xml >/dev/null && cat /data/local/tmp/xwx-dump.xml",
                    )
                    .await
                    .or_else(|_| Ok(String::new()))
            };
            let meta_fut = self.adb.shell(
                &serial,
                "wm size; dumpsys power | grep -E 'mWakefulness='; dumpsys window policy | grep -E 'showing=|mShowingLockscreen'; dumpsys window displays | grep -E 'mCurrentFocus|mFocusedApp|cur='; dumpsys input_method | grep mInputShown",
            );
            let (xml, meta) = tokio::join!(dump_fut, meta_fut);
            let meta_str = meta.unwrap_or_default();
            let locked_or_asleep = meta_str.contains("mWakefulness=Asleep")
                || meta_str.contains("mWakefulness=Dozing")
                || meta_str.contains("showing=true")
                || meta_str.contains("mShowingLockscreen=true");
            if attempt == 0 && locked_or_asleep {
                let _ = self.adb.wake_and_unlock(&serial).await;
                continue;
            }
            let (app, mut size, keyboard) = parse_window_meta(&meta_str);
            if size == (0, 0) {
                if let Ok(png) = self.adb.frame(&serial).await {
                    if let Ok(dim) = frame_size(&png) {
                        size = dim;
                    }
                }
            }
            if size != (0, 0) {
                self.last_size = size;
            }
            let (rendered, refs) = format_hierarchy(&xml.unwrap_or_default(), &app, size, keyboard);
            self.refs = refs;
            return Ok(rendered);
        }
        Err("无法读取 Android 屏幕".into())
    }

    async fn screen_size(&mut self, serial: &str) -> Result<(u32, u32), String> {
        if self.last_size != (0, 0) {
            return Ok(self.last_size);
        }
        let dim = frame_size(&self.adb.frame(serial).await?)?;
        self.last_size = dim;
        Ok(dim)
    }

    async fn after(&mut self, done: &str, args: &Value, default_ms: u64) -> Result<Value, String> {
        tokio::time::sleep(wait_duration(args, default_ms)).await;
        Ok(text_content(format!(
            "ok {done}\n{}",
            self.read_screen().await?
        )))
    }

    fn element(&self, args: &Value) -> Option<Result<(i32, i32), String>> {
        let n = args["element"].as_u64()?;
        Some(
            self.refs
                .get(&n)
                .map(Rect::center)
                .ok_or_else(|| format!("没有元素 e{n}，请先调用 screen 读取当前屏幕")),
        )
    }

    fn at(args: &Value, key: Option<&str>) -> Result<(i32, i32), String> {
        let obj = key.map_or(args, |k| &args[k]);
        match (arg_f64(obj, "x"), arg_f64(obj, "y")) {
            (Some(x), Some(y)) if x >= 0.0 && y >= 0.0 => Ok((x.round() as i32, y.round() as i32)),
            _ => Err(match key {
                Some(k) => format!("缺少 {k}.x 和 {k}.y"),
                None => "需要 element，或 x 和 y".into(),
            }),
        }
    }

    async fn call(&mut self, name: &str, args: &Value, lease: &Lease) -> Result<Value, String> {
        match name {
            "screen" => {
                if let Some(ms) = args["wait_ms"].as_u64() {
                    tokio::time::sleep(Duration::from_millis(ms.min(30000))).await;
                }
                let text = self.read_screen().await?;
                let mut content = vec![json!({"type":"text","text":text})];
                if args["image"] == true {
                    let serial = self.serial().await?;
                    let png = self.adb.frame(&serial).await?;
                    content.push(json!({
                        "type": "image",
                        "mimeType": "image/png",
                        "data": STANDARD.encode(png),
                    }));
                }
                Ok(json!({"content": content}))
            }
            "tap" | "hold" => {
                let serial = self.serial().await?;
                let (x, y) = self.element(args).unwrap_or_else(|| Self::at(args, None))?;
                let hold = name == "hold" || args["hold"] == true;
                if hold {
                    let ms = args["duration_ms"].as_u64().unwrap_or(800).clamp(100, 5000);
                    let (xs, ys, dur) = (x.to_string(), y.to_string(), ms.to_string());
                    self.adb
                        .input(&serial, &["swipe", &xs, &ys, &xs, &ys, &dur])
                        .await?;
                } else {
                    self.adb
                        .input(&serial, &["tap", &x.to_string(), &y.to_string()])
                        .await?;
                }
                self.after(
                    &format!("{} ({x},{y})", if hold { "长按" } else { "点击" }),
                    args,
                    400,
                )
                .await
            }
            "swipe" => {
                let serial = self.serial().await?;
                let duration = args["duration_ms"].as_u64().unwrap_or(300).clamp(50, 5000);
                let (from, to) = if let Some(direction) = args["direction"].as_str() {
                    let area = match args["element"].as_u64() {
                        Some(n) => *self
                            .refs
                            .get(&n)
                            .ok_or_else(|| format!("没有元素 e{n}，请先调用 screen"))?,
                        None => {
                            let (w, h) = self.screen_size(&serial).await?;
                            Rect {
                                x: 0,
                                y: 0,
                                w: w as i32,
                                h: h as i32,
                            }
                        }
                    };
                    let (cx, cy) = area.center();
                    let dx = (f64::from(area.w) * 0.3).round() as i32;
                    let dy = (f64::from(area.h) * 0.3).round() as i32;
                    match direction {
                        "up" => ((cx, cy + dy), (cx, cy - dy)),
                        "down" => ((cx, cy - dy), (cx, cy + dy)),
                        "left" => ((cx + dx, cy), (cx - dx, cy)),
                        _ => ((cx - dx, cy), (cx + dx, cy)),
                    }
                } else {
                    (Self::at(args, Some("from"))?, Self::at(args, Some("to"))?)
                };
                self.adb
                    .input(
                        &serial,
                        &[
                            "swipe",
                            &from.0.to_string(),
                            &from.1.to_string(),
                            &to.0.to_string(),
                            &to.1.to_string(),
                            &duration.to_string(),
                        ],
                    )
                    .await?;
                self.after(
                    &format!("滑动 ({},{})→({},{})", from.0, from.1, to.0, to.1),
                    args,
                    500,
                )
                .await
            }
            "drag" => {
                let serial = self.serial().await?;
                let from = self
                    .element(args)
                    .unwrap_or_else(|| Self::at(args, Some("from")))?;
                let to = Self::at(args, Some("to"))?;
                let duration = args["duration_ms"].as_u64().unwrap_or(600).clamp(50, 10000);
                self.adb
                    .input(
                        &serial,
                        &[
                            "draganddrop",
                            &from.0.to_string(),
                            &from.1.to_string(),
                            &to.0.to_string(),
                            &to.1.to_string(),
                            &duration.to_string(),
                        ],
                    )
                    .await?;
                self.after("拖动", args, 500).await
            }
            "zoom" => {
                let scale = arg_f64(args, "scale")
                    .filter(|s| *s > 0.0)
                    .ok_or("scale 须大于 0")?;
                let serial = self.serial().await?;
                let (w, h) = self.screen_size(&serial).await?;
                let (cx, cy) = ((w / 2).to_string(), (h / 2).to_string());
                // 使用双击手势触发系统标准缩放视图切换。
                self.adb.input(&serial, &["tap", &cx, &cy]).await?;
                tokio::time::sleep(Duration::from_millis(80)).await;
                self.adb.input(&serial, &["tap", &cx, &cy]).await?;
                self.after(&format!("缩放 {scale}"), args, 500).await
            }
            "type" | "input" => {
                let input = args["text"].as_str().ok_or("缺少 text")?;
                let serial = self.serial().await?;
                if let Some(point) = self.element(args) {
                    let (x, y) = point?;
                    self.adb
                        .input(&serial, &["tap", &x.to_string(), &y.to_string()])
                        .await?;
                    tokio::time::sleep(Duration::from_millis(400)).await;
                }
                let append = args["append"] == true;
                let submit = args["enter"] == true || args["submit"] == true;
                self.adb.type_text(&serial, input, append, submit).await?;
                self.after(&format!("输入 {} 个字符", input.chars().count()), args, 400)
                    .await
            }
            "press" | "home" | "back" => {
                let key = if name == "home" || name == "back" {
                    name
                } else {
                    args["key"].as_str().unwrap_or("")
                };
                let keycode = match key {
                    "home" => "KEYCODE_HOME",
                    "back" => "KEYCODE_BACK",
                    "enter" => "KEYCODE_ENTER",
                    "delete" => "KEYCODE_DEL",
                    "volume_up" => "KEYCODE_VOLUME_UP",
                    "volume_down" => "KEYCODE_VOLUME_DOWN",
                    "recent" => "KEYCODE_APP_SWITCH",
                    other => return Err(format!("不支持的按键 {other}")),
                };
                let serial = self.serial().await?;
                self.adb.input(&serial, &["keyevent", keycode]).await?;
                self.after(&format!("按下 {key}"), args, 400).await
            }
            "open" => {
                let target = args["target"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("缺少 target")?;
                let serial = self.serial().await?;
                self.open_target(&serial, target, None).await?;
                self.after(&format!("打开 {target}"), args, 1200).await
            }
            "apps" => {
                let serial = self.serial().await?;
                let filter = args["filter"].as_str().unwrap_or("").to_lowercase();
                let raw = self.adb.shell(&serial, "pm list packages").await?;
                let mut packages: Vec<String> = raw
                    .lines()
                    .filter_map(|l| l.trim().strip_prefix("package:"))
                    .filter(|pkg| filter.is_empty() || pkg.to_lowercase().contains(&filter))
                    .map(str::to_owned)
                    .collect();
                packages.sort();
                Ok(text_content(if packages.is_empty() {
                    "没有匹配的应用".into()
                } else {
                    packages.join("\n")
                }))
            }
            "app_state" => {
                let app = args["app"]
                    .as_str()
                    .filter(|s| valid_package(s) && !s.contains('/'))
                    .ok_or("缺少有效的 Android 包名 app")?;
                let serial = self.serial().await?;
                if args["quit"] == true {
                    self.adb
                        .shell(&serial, &format!("am force-stop {}", shell_word(app)))
                        .await?;
                    return Ok(text_content(format!("ok 已结束 {app}")));
                }
                let info = self
                    .adb
                    .shell(
                        &serial,
                        &format!(
                            "dumpsys window displays | grep -E 'mCurrentFocus|mFocusedApp'; pidof {} || true",
                            shell_word(app)
                        ),
                    )
                    .await?;
                let (fg, _, _) = parse_window_meta(&info);
                let has_pid = info
                    .lines()
                    .last()
                    .is_some_and(|l| l.trim().bytes().any(|b| b.is_ascii_digit()));
                let label = if fg == app {
                    "前台运行"
                } else if has_pid {
                    "后台运行"
                } else {
                    "未运行"
                };
                Ok(text_content(format!("{app} {label}")))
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
                    if lease.stopped() {
                        return Err("任务已在 Deck 中停止".into());
                    }
                    let screen = self.read_screen().await?;
                    let hit = wanted.iter().find(|t| screen.contains(**t));
                    if hit.is_some() != gone {
                        let what = hit
                            .map(|t| (*t).to_owned())
                            .unwrap_or_else(|| wanted.join("、"));
                        return Ok(text_content(format!(
                            "ok {}「{what}」\n{screen}",
                            if gone { "已消失" } else { "已出现" }
                        )));
                    }
                    if started.elapsed() >= limit {
                        return Ok(json!({
                            "isError": true,
                            "content": [{"type": "text", "text": format!("等待超时：{}\n{screen}", wanted.join("、"))}]
                        }));
                    }
                    tokio::time::sleep(Duration::from_millis(700)).await;
                }
            }
            "device" => {
                let serial = self.serial().await?;
                if let Some(rotate) = args["rotate"].as_str() {
                    let rot = match rotate {
                        "landscape_left" => "1",
                        "landscape_right" => "3",
                        _ => "0",
                    };
                    self.adb
                        .shell(
                            &serial,
                            &format!(
                                "settings put system accelerometer_rotation 0 && settings put system user_rotation {rot}"
                            ),
                        )
                        .await?;
                    self.last_size = (0, 0);
                }
                let raw = self
                    .adb
                    .shell(
                        &serial,
                        "getprop ro.product.marketname; getprop ro.product.model; getprop ro.build.version.release; getprop persist.sys.locale; getprop ro.product.locale; dumpsys window displays | grep -E 'mCurrentFocus|mFocusedApp|cur=|mCurrentRotation'",
                    )
                    .await?;
                let mut lines = raw.lines();
                let market = lines.next().unwrap_or("").trim();
                let model = lines.next().unwrap_or("").trim();
                let os = lines.next().unwrap_or("").trim();
                let loc1 = lines.next().unwrap_or("").trim();
                let loc2 = lines.next().unwrap_or("").trim();
                let rest = lines.collect::<Vec<_>>().join("\n");
                let (fg, mut size, _) = parse_window_meta(&rest);
                if size == (0, 0) {
                    size = self.screen_size(&serial).await.unwrap_or((0, 0));
                }
                let orientation = if rest.contains("ROTATION_90")
                    || rest.contains("ROTATION_270")
                    || size.0 > size.1
                {
                    "LANDSCAPE"
                } else {
                    "PORTRAIT"
                };
                let display_model = if !market.is_empty() {
                    market
                } else if !model.is_empty() {
                    model
                } else {
                    "未知"
                };
                let locale = if !loc1.is_empty() {
                    loc1
                } else if !loc2.is_empty() {
                    loc2
                } else {
                    "未知"
                };
                Ok(text_content(format!(
                    "机型 {display_model}\n系统 Android {}\n语言 {locale}\n方向 {orientation}\n屏幕 {}×{}\n前台 {}",
                    if os.is_empty() { "未知" } else { os },
                    size.0,
                    size.1,
                    if fg.is_empty() { "未知" } else { &fg }
                )))
            }
            "steps" => {
                let steps = args["steps"].as_array().ok_or("缺少 steps")?;
                if steps.len() > 50 {
                    return Err("最多 50 步".into());
                }
                let mut results = Vec::new();
                for (i, step) in steps.iter().enumerate() {
                    if lease.stopped() {
                        return Err("任务已在 Deck 中停止".into());
                    }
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
                    match Box::pin(self.call(tool, &step_args, lease)).await {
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
                Ok(text_content(format!(
                    "{}\n{}",
                    results.join("\n"),
                    self.read_screen().await?
                )))
            }
            _ => Err(format!("未知工具 {name}")),
        }
    }
}

struct Host {
    tool_root: PathBuf,
    android: Android,
    device_id: String,
    agent: String,
    session: Option<Session>,
    lease: Option<Lease>,
}

impl Host {
    fn release(&mut self) {
        self.session = None;
        self.lease = None;
    }

    async fn dispatch(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        if name == "finish" {
            self.release();
            return Ok(text_content("ok 任务已结束，手机已释放".into()));
        }
        if name == "begin" {
            if self.session.is_some() {
                return Err("当前任务还没结束，请先调用 finish。".into());
            }
            let app = args["app"].as_str().filter(|s| !s.is_empty());
            let task = args["task"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .or(app)
                .unwrap_or("MCP 任务");
            let lease = Lease::claim(&self.device_id, &self.agent, task)?;
            let adb = self.android.prepare(&self.tool_root).await?;
            let serial = adb.online(&self.device_id).await?;
            let _ = adb.wake_and_unlock(&serial).await;
            let mut session = Session {
                adb,
                device_id: self.device_id.clone(),
                refs: HashMap::new(),
                last_size: (0, 0),
            };
            if let Some(app) = app {
                session
                    .open_target(&serial, app, args["activity"].as_str())
                    .await?;
            }
            let wait_ms = if app.is_some() { 1200 } else { 0 };
            let initial = session
                .call("screen", &json!({"wait_ms": wait_ms}), &lease)
                .await?;
            self.session = Some(session);
            self.lease = Some(lease);
            return Ok(initial);
        }

        let (Some(session), Some(lease)) = (self.session.as_mut(), self.lease.as_ref()) else {
            return Err("请先调用 begin".into());
        };
        if matches!(name, "ask" | "hand_over") {
            let hand_over = name == "hand_over";
            let (kind, key) = if hand_over {
                ("handoff", "reason")
            } else {
                ("approval", "question")
            };
            let words = args[key]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| format!("缺少 {key}"))?;
            let (id, reply) = lease
                .ask(
                    kind,
                    words,
                    args["details"].as_str().unwrap_or(""),
                    args["ask_id"].as_str(),
                )
                .await?;
            let Some(reply) = reply else {
                return Ok(text_content(format!(
                    "ask_pending ask_id={id}\n用户还没有在 XwX Deck 中回应。用相同参数加上 ask_id 再调用一次即可继续等待。"
                )));
            };
            let note = reply["note"]
                .as_str()
                .filter(|n| !n.is_empty())
                .map(|n| format!("\n备注：{n}"))
                .unwrap_or_default();
            if !hand_over {
                return Ok(text_content(format!(
                    "{}{note}",
                    if reply["approved"] == true {
                        "approved"
                    } else {
                        "declined"
                    }
                )));
            }
            let screen = session.read_screen().await?;
            return Ok(text_content(format!("returned{note}\n{screen}")));
        }

        // 在任意 ADB 工具执行期间监控 Deck 的「停止 AI」信号，收到后立即中断并释放手机。
        let stopped_watch = async {
            loop {
                if lease.stopped() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        };
        tokio::select! {
            result = session.call(name, args, lease) => result,
            _ = stopped_watch => Err("任务已在 Deck 中停止".into()),
        }
    }
}

pub(crate) async fn serve(tool_root: PathBuf, device: &str) -> Result<(), String> {
    if device.is_empty() || device.starts_with('-') {
        return Err("设备参数无效".into());
    }
    let device_id = if device.starts_with("android:") {
        device.to_owned()
    } else {
        format!("android:{device}")
    };
    let mut host = Host {
        tool_root,
        android: Android::default(),
        device_id,
        agent: "MCP".into(),
        session: None,
        lease: None,
    };
    let res = protocol(&mut host).await;
    host.release();
    res
}

async fn protocol(host: &mut Host) -> Result<(), String> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<io::Result<String>>();
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            let err = line.is_err();
            if tx.send(line).is_err() || err {
                break;
            }
        }
    });
    let mut stdout = io::stdout().lock();
    let mut timer = tokio::time::interval(Duration::from_millis(250));
    loop {
        if host.lease.as_ref().is_some_and(Lease::stopped) {
            host.release();
        }
        let line = tokio::select! {
            item = rx.recv() => match item {
                Some(Ok(line)) => line,
                Some(Err(e)) => return Err(e.to_string()),
                None => break,
            },
            _ = timer.tick(), if host.lease.is_some() => continue,
        };
        if host.lease.as_ref().is_some_and(Lease::stopped) {
            host.release();
        }
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => {
                writeln!(
                    stdout,
                    "{}",
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}})
                )
                .and_then(|_| stdout.flush())
                .map_err(|e| e.to_string())?;
                continue;
            }
        };
        let Some(id) = msg.get("id") else {
            continue;
        };
        let params = &msg["params"];
        let result = match msg["method"].as_str() {
            Some("initialize") => {
                if let Some(name) = params["clientInfo"]["name"].as_str() {
                    host.agent = name.chars().take(80).collect();
                }
                let requested = params["protocolVersion"].as_str().unwrap_or("");
                let version = match requested {
                    "2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25" => requested,
                    _ => "2025-11-25",
                };
                json!({
                    "protocolVersion": version,
                    "serverInfo": {
                        "name": "xwx-phone",
                        "title": "XwX Deck 真机调试",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "capabilities": {"tools": {}},
                })
            }
            Some("ping") => json!({}),
            Some("tools/list") => json!({"tools": definitions()}),
            Some("tools/call") => {
                let name = params["name"].as_str().unwrap_or("");
                let call_res = host.dispatch(name, &params["arguments"]).await;
                if host.lease.as_ref().is_some_and(Lease::stopped) {
                    host.release();
                }
                match call_res {
                    Ok(r) => r,
                    Err(e) => json!({"isError": true, "content": [{"type": "text", "text": e}]}),
                }
            }
            _ => {
                writeln!(
                    stdout,
                    "{}",
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}})
                )
                .and_then(|_| stdout.flush())
                .map_err(|e| e.to_string())?;
                continue;
            }
        };
        writeln!(
            stdout,
            "{}",
            json!({"jsonrpc":"2.0","id":id,"result":result})
        )
        .and_then(|_| stdout.flush())
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hierarchy_formatter_numbers_interactive_and_labeled_nodes_and_skips_empty_containers() {
        let xml = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
  <node index="0" text="" class="android.widget.FrameLayout" package="com.android.settings" content-desc="" clickable="false" enabled="true" bounds="[0,0][1080,2392]" hint="">
    <node index="0" text="设置" class="android.widget.TextView" package="com.android.settings" content-desc="" clickable="false" enabled="true" bounds="[80,120][280,200]" hint="" />
    <node index="1" text="显示" class="android.widget.EditText" package="com.android.settings" content-desc="" clickable="true" enabled="true" bounds="[154,139][863,260]" hint="搜索系统设置项" />
    <node index="2" text="无线调试" class="android.widget.Switch" package="com.android.settings" content-desc="" checkable="true" checked="true" clickable="true" enabled="false" bounds="[800,400][1000,480]" hint="" />
  </node>
</hierarchy>UI hierarchy dumped to: /dev/tty"#;
        let (rendered, refs) = format_hierarchy(xml, "com.android.settings", (1080, 2392), true);
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(lines[0], "# com.android.settings，1080×2392，键盘已弹出");
        assert_eq!(lines[1], "e1 TextView「设置」(180,160)");
        assert_eq!(lines[2], "e2 EditText「搜索系统设置项」=显示(508,199)");
        assert_eq!(lines[3], "e3 Switch「无线调试」=已开启(900,440) 不可用");
        assert_eq!(refs.len(), 3);
        assert_eq!(refs[&2].center(), (508, 199));
    }

    #[test]
    fn tool_definitions_cover_the_full_unified_phone_toolset() {
        let names: Vec<String> = definitions()
            .into_iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            names,
            vec![
                "begin",
                "screen",
                "tap",
                "swipe",
                "drag",
                "zoom",
                "type",
                "press",
                "open",
                "apps",
                "app_state",
                "wait",
                "device",
                "steps",
                "ask",
                "hand_over",
                "finish"
            ]
        );
    }
}
