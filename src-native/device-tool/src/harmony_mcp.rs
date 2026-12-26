//! 鸿蒙（HarmonyOS 5 / 6 / 7 与 OpenHarmony）真机 MCP 服务（stdio JSON-RPC）。
//! 与 iOS / Android 保持统一的工具名称、屏幕元素编号格式与 Deck 确认/交还/停止协议。

use super::android::shell_word;
use super::android_mcp::{
    arg_f64, parse_bounds, text_content, tool_definitions, wait_duration, Rect, STEP_TOOLS,
};
use super::device_activity::Lease;
use super::harmony::{parse_harmony_os_version, Harmony};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const REMOTE_LAYOUT_JSON: &str = "/data/local/tmp/xwx-layout.json";
const MAX_LAYOUT_BYTES: usize = 8 * 1024 * 1024;

pub(crate) fn definitions() -> Vec<Value> {
    tool_definitions(true)
}

fn container_only(kind: &str) -> bool {
    matches!(
        kind,
        "" | "root"
            | "Root"
            | "WindowScene"
            | "Stage"
            | "Page"
            | "Column"
            | "Row"
            | "Flex"
            | "Stack"
            | "RelativeContainer"
            | "Grid"
            | "GridRow"
            | "GridCol"
            | "GridItem"
            | "List"
            | "ListItem"
            | "ListItemGroup"
            | "Scroll"
            | "Swiper"
            | "Tabs"
            | "TabContent"
            | "Navigation"
            | "NavDestination"
            | "NavRouter"
            | "SideBarContainer"
            | "FolderStack"
            | "Blank"
            | "Divider"
            | "Common"
            | "View"
            | "UIExtensionComponent"
    )
}

fn attr_str<'a>(attrs: &'a Value, key: &str) -> &'a str {
    attrs.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

fn attr_bool(attrs: &Value, key: &str, default: bool) -> bool {
    match attrs.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => true,
            "false" | "0" => false,
            _ => default,
        },
        _ => default,
    }
}

fn is_system_chrome_bundle(bundle: &str) -> bool {
    matches!(
        bundle,
        "" | "com.ohos.systemui"
            | "com.huawei.hmos.systemui"
            | "com.ohos.sceneboard"
            | "com.huawei.hmos.sceneboard"
            | "com.huawei.hmos.inputmethod"
            | "com.ohos.inputmethod"
    )
}

struct WalkState {
    refs: HashMap<u64, Rect>,
    lines: Vec<String>,
    detected_bundle: String,
    keyboard_in_tree: bool,
    max_right: i32,
    max_bottom: i32,
}

fn walk_layout_node(node: &Value, state: &mut WalkState) {
    if let Some(attrs) = node.get("attributes") {
        let kind_raw = attr_str(attrs, "type");
        let kind = if kind_raw.is_empty() {
            "View"
        } else {
            kind_raw
        };
        let bundle = attr_str(attrs, "bundleName");
        if bundle.to_ascii_lowercase().contains("inputmethod") {
            state.keyboard_in_tree = true;
        }
        if state.detected_bundle.is_empty() && !is_system_chrome_bundle(bundle) {
            state.detected_bundle = bundle.to_owned();
        }
        let text = attr_str(attrs, "text");
        let desc = attr_str(attrs, "description");
        let hint = attr_str(attrs, "hint");
        let bounds = attr_str(attrs, "bounds");
        let clickable = attr_bool(attrs, "clickable", false);
        let long_clickable = attr_bool(attrs, "longClickable", false);
        let checkable = attr_bool(attrs, "checkable", false);
        let checked = attr_bool(attrs, "checked", false);
        let enabled = attr_bool(attrs, "enabled", true);

        if let Some(rect) = parse_bounds(bounds) {
            state.max_right = state.max_right.max(rect.x + rect.w);
            state.max_bottom = state.max_bottom.max(rect.y + rect.h);

            let is_input = matches!(
                kind,
                "TextInput" | "TextArea" | "Search" | "SearchField" | "RichEditor"
            );
            let has_words = !text.is_empty() || !desc.is_empty() || !hint.is_empty();
            let interactive = clickable || long_clickable || checkable || is_input;

            if has_words || (!container_only(kind) && interactive) {
                let (label, mut value) = if is_input {
                    let base = if !hint.is_empty() {
                        hint
                    } else if !desc.is_empty() {
                        desc
                    } else {
                        text
                    };
                    let val = if !text.is_empty() && text != base {
                        text.to_owned()
                    } else {
                        String::new()
                    };
                    (base.to_owned(), val)
                } else {
                    let primary = if !text.is_empty() {
                        text
                    } else if !desc.is_empty() {
                        desc
                    } else {
                        hint
                    };
                    let extra = if !text.is_empty() && !desc.is_empty() && desc != text {
                        desc.to_owned()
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

                let n = state.refs.len() as u64 + 1;
                state.refs.insert(n, rect);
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
                state.lines.push(line);
            }
        }
    }

    if let Some(children) = node.get("children").and_then(Value::as_array) {
        for child in children {
            walk_layout_node(child, state);
        }
    }
}

/// 将 `uitest dumpLayout` 的 JSON 树解析成统一的编号元素行与坐标引用表。
fn format_layout_json(
    raw_json: &str,
    fallback_app: &str,
    size: (u32, u32),
    keyboard_hint: bool,
) -> (String, HashMap<u64, Rect>) {
    let mut state = WalkState {
        refs: HashMap::new(),
        lines: Vec::new(),
        detected_bundle: String::new(),
        keyboard_in_tree: false,
        max_right: size.0 as i32,
        max_bottom: size.1 as i32,
    };

    if let Some(start) = raw_json.find('{') {
        if let Some(end) = raw_json.rfind('}') {
            if let Ok(root) = serde_json::from_str::<Value>(&raw_json[start..=end]) {
                walk_layout_node(&root, &mut state);
            }
        }
    }

    let app = if !fallback_app.is_empty() {
        fallback_app
    } else if !state.detected_bundle.is_empty() {
        state.detected_bundle.as_str()
    } else {
        "未知应用"
    };
    let width = if size.0 > 0 {
        size.0
    } else {
        state.max_right.max(0) as u32
    };
    let height = if size.1 > 0 {
        size.1
    } else {
        state.max_bottom.max(0) as u32
    };
    let keyboard = keyboard_hint || state.keyboard_in_tree;
    let head = format!(
        "# {app}，{width}×{height}{}",
        if keyboard { "，键盘已弹出" } else { "" }
    );
    (
        std::iter::once(head)
            .chain(state.lines)
            .collect::<Vec<_>>()
            .join("\n"),
        state.refs,
    )
}

/// 从 `aa dump -a` 或 `hidumper` 输出中解析前台 Bundle Name。
fn parse_foreground_bundle(dump: &str) -> String {
    let mut current_bundle = String::new();
    let mut fallback = String::new();
    for line in dump.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.split("bundle name [").nth(1) {
            if let Some(bundle) = rest.split(']').next() {
                let b = bundle.trim();
                if valid_bundle(b) && !is_system_chrome_bundle(b) {
                    current_bundle = b.to_owned();
                    if fallback.is_empty() {
                        fallback = b.to_owned();
                    }
                }
            }
        }
        if (trimmed.contains("state #FOREGROUND")
            || trimmed.contains("state: FOREGROUND")
            || trimmed.contains("FOREGROUND"))
            && !current_bundle.is_empty()
        {
            return current_bundle;
        }
        if let Some(rest) = trimmed.split("bundleName:").nth(1) {
            let b = rest.trim().trim_matches('"').trim_matches(',');
            if valid_bundle(b) && !is_system_chrome_bundle(b) {
                current_bundle = b.to_owned();
                if fallback.is_empty() {
                    fallback = b.to_owned();
                }
            }
        }
    }
    fallback
}

/// 从 `bm dump -n <bundle>` 的输出中解析主 Ability 名称。
fn parse_main_ability(raw: &str) -> Option<String> {
    if let Some(start) = raw.find('{') {
        if let Some(end) = raw.rfind('}') {
            if let Ok(val) = serde_json::from_str::<Value>(&raw[start..=end]) {
                for key in ["mainEntry", "mainAbility", "mainElementName"] {
                    if let Some(s) = val
                        .get(key)
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        return Some(s.to_owned());
                    }
                }
                if let Some(mods) = val.get("hapModuleInfos").and_then(Value::as_array) {
                    for m in mods {
                        for key in ["mainAbility", "mainElementName"] {
                            if let Some(s) =
                                m.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
                            {
                                return Some(s.to_owned());
                            }
                        }
                        if let Some(abilities) = m.get("abilityInfos").and_then(Value::as_array) {
                            for ab in abilities {
                                if let Some(name) = ab
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                                {
                                    return Some(name.to_owned());
                                }
                            }
                        }
                    }
                }
                if let Some(abilities) = val.get("abilityInfos").and_then(Value::as_array) {
                    for ab in abilities {
                        if let Some(name) = ab
                            .get("name")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            return Some(name.to_owned());
                        }
                    }
                }
            }
        }
    }
    for line in raw.lines() {
        let trimmed = line.trim();
        for key in ["\"mainAbility\"", "\"mainElementName\""] {
            if let Some(rest) = trimmed.split(key).nth(1) {
                if let Some(after) = rest.split(':').nth(1) {
                    let candidate = after.trim().trim_matches(',').trim_matches('"').trim();
                    if !candidate.is_empty() && valid_bundle(candidate) {
                        return Some(candidate.to_owned());
                    }
                }
            }
        }
    }
    None
}

fn parse_bm_bundle_list(raw: &str, filter: &str) -> Vec<String> {
    let lower_filter = filter.to_ascii_lowercase();
    let mut bundles: Vec<String> = raw
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !line.ends_with(':')
                && !line.starts_with("ID:")
                && line.contains('.')
                && !line.contains(' ')
                && valid_bundle(line)
        })
        .filter(|b| lower_filter.is_empty() || b.to_ascii_lowercase().contains(&lower_filter))
        .map(str::to_owned)
        .collect();
    bundles.sort();
    bundles.dedup();
    bundles
}

fn valid_bundle(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 160
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/'))
}

struct Session {
    tool_root: PathBuf,
    harmony: Harmony,
    device_id: String,
    refs: HashMap<u64, Rect>,
    last_size: (u32, u32),
}

impl Session {
    async fn target(&self) -> Result<String, String> {
        self.harmony.online(&self.tool_root, &self.device_id).await
    }

    async fn shell(&self, target: &str, cmd: &str, timeout: Duration) -> Result<String, String> {
        self.harmony
            .hdc
            .shell(&self.tool_root, target, cmd, timeout)
            .await
    }

    async fn open_target(
        &self,
        target: &str,
        app_or_uri: &str,
        ability: Option<&str>,
    ) -> Result<(), String> {
        if app_or_uri.contains("://") {
            let cmd = format!(
                "aa start -U {} 2>&1 || aa start -A ohos.want.action.viewData -U {} 2>&1",
                shell_word(app_or_uri),
                shell_word(app_or_uri)
            );
            let out = self.shell(target, &cmd, Duration::from_secs(10)).await?;
            if out.to_ascii_lowercase().contains("error:") && !out.contains("successfully") {
                return Err(format!("无法打开链接：{out}"));
            }
            return Ok(());
        }
        if !valid_bundle(app_or_uri) {
            return Err("无效的鸿蒙应用 Bundle Name".into());
        }
        let (bundle, explicit_ability) = if let Some((b, a)) = app_or_uri.split_once('/') {
            (b, Some(a))
        } else {
            (app_or_uri, ability.filter(|s| !s.is_empty()))
        };
        if let Some(ab) = explicit_ability {
            if !valid_bundle(ab) {
                return Err("无效的 Ability 名称".into());
            }
            let cmd = format!("aa start -b {} -a {}", shell_word(bundle), shell_word(ab));
            let out = self.shell(target, &cmd, Duration::from_secs(10)).await?;
            if out.to_ascii_lowercase().contains("error:") && !out.contains("successfully") {
                return Err(format!("无法启动应用 {bundle}/{ab}：{out}"));
            }
            return Ok(());
        }
        let dump = self
            .shell(
                target,
                &format!("bm dump -n {}", shell_word(bundle)),
                Duration::from_secs(8),
            )
            .await
            .unwrap_or_default();
        let resolved = parse_main_ability(&dump);
        if let Some(ab) = resolved {
            let cmd = format!("aa start -b {} -a {}", shell_word(bundle), shell_word(&ab));
            let out = self.shell(target, &cmd, Duration::from_secs(10)).await?;
            if !out.to_ascii_lowercase().contains("error:") || out.contains("successfully") {
                return Ok(());
            }
        }
        let fallback_cmd = format!(
            "aa start -b {b} -a EntryAbility 2>&1 || aa start -b {b} -a MainAbility 2>&1",
            b = shell_word(bundle)
        );
        let out = self
            .shell(target, &fallback_cmd, Duration::from_secs(10))
            .await?;
        if out.to_ascii_lowercase().contains("error:") && !out.contains("successfully") {
            return Err(format!("无法启动应用 {bundle}：{out}"));
        }
        Ok(())
    }

    async fn read_screen(&mut self) -> Result<String, String> {
        let target = self.target().await?;
        for attempt in 0..2 {
            let dump_out = self
                .shell(
                    &target,
                    &format!("uitest dumpLayout -p {REMOTE_LAYOUT_JSON} 2>&1"),
                    Duration::from_secs(10),
                )
                .await
                .unwrap_or_default();
            let raw_json = if !dump_out.to_ascii_lowercase().contains("error") {
                match self
                    .harmony
                    .hdc
                    .file_recv_bytes(
                        &self.tool_root,
                        &target,
                        REMOTE_LAYOUT_JSON,
                        MAX_LAYOUT_BYTES,
                        Duration::from_secs(8),
                    )
                    .await
                {
                    Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                    Err(_) => self
                        .shell(
                            &target,
                            &format!("cat {REMOTE_LAYOUT_JSON} 2>/dev/null"),
                            Duration::from_secs(8),
                        )
                        .await
                        .unwrap_or_default(),
                }
            } else {
                String::new()
            };

            let meta_out = self
                .shell(
                    &target,
                    "aa dump -a 2>/dev/null | head -n 80; hidumper -s WindowManagerService -a -a 2>/dev/null | grep -iE 'ScreenLock|inputMethod|SoftKeyboard' | head -n 10",
                    Duration::from_secs(6),
                )
                .await
                .unwrap_or_default();

            if attempt == 0 && meta_out.to_ascii_lowercase().contains("screenlock") {
                let _ = self.harmony.wake_and_unlock(&self.tool_root, &target).await;
                continue;
            }

            let fg = parse_foreground_bundle(&meta_out);
            let keyboard = meta_out.to_ascii_lowercase().contains("inputmethod")
                || meta_out.to_ascii_lowercase().contains("softkeyboard");
            let size = match self
                .harmony
                .screen_dimensions(&self.tool_root, &target)
                .await
            {
                Ok(dim) => {
                    self.last_size = dim;
                    dim
                }
                Err(_) => self.last_size,
            };
            let (rendered, refs) = format_layout_json(&raw_json, &fg, size, keyboard);
            self.refs = refs;
            return Ok(rendered);
        }
        Err("无法读取鸿蒙设备屏幕".into())
    }

    async fn screen_size(&mut self, target: &str) -> Result<(u32, u32), String> {
        if self.last_size != (0, 0) {
            return Ok(self.last_size);
        }
        let dim = self
            .harmony
            .screen_dimensions(&self.tool_root, target)
            .await?;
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
                    let target = self.target().await?;
                    let bytes = self.harmony.frame(&self.tool_root, &target).await?;
                    let mime = if bytes.starts_with(&[0xFF, 0xD8]) {
                        "image/jpeg"
                    } else {
                        "image/png"
                    };
                    content.push(json!({
                        "type": "image",
                        "mimeType": mime,
                        "data": STANDARD.encode(bytes),
                    }));
                }
                Ok(json!({"content": content}))
            }
            "tap" | "hold" => {
                let target = self.target().await?;
                let (x, y) = self.element(args).unwrap_or_else(|| Self::at(args, None))?;
                let hold = name == "hold" || args["hold"] == true;
                if hold {
                    let ms = args["duration_ms"].as_u64().unwrap_or(800).clamp(100, 5000);
                    let cmd = if ms > 1200 {
                        format!(
                            "uinput -T -d {x} {y} -i {ms} -u {x} {y} >/dev/null 2>&1 || uitest uiInput longClick {x} {y}"
                        )
                    } else {
                        format!(
                            "uitest uiInput longClick {x} {y} >/dev/null 2>&1 || uinput -T -d {x} {y} -i {ms} -u {x} {y}"
                        )
                    };
                    self.shell(&target, &cmd, Duration::from_secs(10)).await?;
                } else {
                    let cmd = format!(
                        "uitest uiInput click {x} {y} >/dev/null 2>&1 || uinput -T -c {x} {y}"
                    );
                    self.shell(&target, &cmd, Duration::from_secs(8)).await?;
                }
                self.after(
                    &format!("{} ({x},{y})", if hold { "长按" } else { "点击" }),
                    args,
                    400,
                )
                .await
            }
            "swipe" => {
                let target = self.target().await?;
                let duration = args["duration_ms"].as_u64().unwrap_or(300).clamp(50, 5000);
                let (from, to) = if let Some(direction) = args["direction"].as_str() {
                    let area = match args["element"].as_u64() {
                        Some(n) => *self
                            .refs
                            .get(&n)
                            .ok_or_else(|| format!("没有元素 e{n}，请先调用 screen"))?,
                        None => {
                            let (w, h) = self.screen_size(&target).await?;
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
                let dist = ((f64::from(to.0) - f64::from(from.0)).powi(2)
                    + (f64::from(to.1) - f64::from(from.1)).powi(2))
                .sqrt();
                let speed = (dist / (duration as f64 / 1000.0))
                    .round()
                    .clamp(200.0, 40000.0) as u32;
                let cmd = format!(
                    "uitest uiInput swipe {} {} {} {} {speed} >/dev/null 2>&1 || uinput -T -m {} {} {} {} {duration}",
                    from.0, from.1, to.0, to.1, from.0, from.1, to.0, to.1
                );
                self.shell(&target, &cmd, Duration::from_secs(10)).await?;
                self.after(
                    &format!("滑动 ({},{})→({},{})", from.0, from.1, to.0, to.1),
                    args,
                    500,
                )
                .await
            }
            "drag" => {
                let target = self.target().await?;
                let from = self
                    .element(args)
                    .unwrap_or_else(|| Self::at(args, Some("from")))?;
                let to = Self::at(args, Some("to"))?;
                let hold_ms = args["hold_ms"].as_u64().unwrap_or(600).clamp(100, 3000);
                let duration = args["duration_ms"].as_u64().unwrap_or(600).clamp(50, 10000);
                let dist = ((f64::from(to.0) - f64::from(from.0)).powi(2)
                    + (f64::from(to.1) - f64::from(from.1)).powi(2))
                .sqrt();
                let speed = (dist / (duration as f64 / 1000.0))
                    .round()
                    .clamp(200.0, 40000.0) as u32;
                let cmd = format!(
                    "uitest uiInput drag {} {} {} {} {speed} >/dev/null 2>&1 || uinput -T -g {} {} {} {} {hold_ms} {duration}",
                    from.0, from.1, to.0, to.1, from.0, from.1, to.0, to.1
                );
                self.shell(&target, &cmd, Duration::from_secs(10)).await?;
                self.after("拖动", args, 500).await
            }
            "zoom" => {
                let scale = arg_f64(args, "scale")
                    .filter(|s| *s > 0.0)
                    .ok_or("scale 须大于 0")?;
                let target = self.target().await?;
                let (w, h) = self.screen_size(&target).await?;
                let (cx, cy) = (w / 2, h / 2);
                let cmd = format!(
                    "uitest uiInput dircFling 0 1000 >/dev/null 2>&1; uitest uiInput doubleClick {cx} {cy} >/dev/null 2>&1 || uinput -T -c {cx} {cy}"
                );
                self.shell(&target, &cmd, Duration::from_secs(8)).await?;
                self.after(&format!("缩放 {scale}"), args, 500).await
            }
            "type" | "input" => {
                let input = args["text"].as_str().ok_or("缺少 text")?;
                let target = self.target().await?;
                let append = args["append"] == true;
                let submit = args["enter"] == true || args["submit"] == true;
                let point = if let Some(pt) = self.element(args) {
                    let (x, y) = pt?;
                    if !append {
                        let cmd = format!(
                            "uitest uiInput click {x} {y} >/dev/null 2>&1; sleep 0.2; uitest uiInput keyEvent 2072 2017 >/dev/null 2>&1; uitest uiInput keyEvent 2055 >/dev/null 2>&1"
                        );
                        let _ = self.shell(&target, &cmd, Duration::from_secs(6)).await;
                    }
                    Some((x.max(0) as u32, y.max(0) as u32))
                } else {
                    if !append {
                        let _ = self
                            .shell(
                                &target,
                                "uitest uiInput keyEvent 2072 2017 >/dev/null 2>&1; uitest uiInput keyEvent 2055 >/dev/null 2>&1",
                                Duration::from_secs(5),
                            )
                            .await;
                    }
                    None
                };
                self.harmony
                    .type_text(&self.tool_root, &target, input, point, submit)
                    .await?;
                self.after(&format!("输入 {} 个字符", input.chars().count()), args, 400)
                    .await
            }
            "press" | "home" | "back" => {
                let key = if name == "home" || name == "back" {
                    name
                } else {
                    args["key"].as_str().unwrap_or("")
                };
                let cmd = match key {
                    "home" => "uitest uiInput keyEvent Home >/dev/null 2>&1 || uinput -K -d 1 -u 1",
                    "back" => "uitest uiInput keyEvent Back >/dev/null 2>&1 || uinput -K -d 2 -u 2",
                    "enter" => {
                        "uitest uiInput keyEvent 2054 >/dev/null 2>&1 || uinput -K -d 2054 -u 2054"
                    }
                    "delete" => {
                        "uitest uiInput keyEvent 2055 >/dev/null 2>&1 || uinput -K -d 2055 -u 2055"
                    }
                    "volume_up" => {
                        "uitest uiInput keyEvent 16 >/dev/null 2>&1 || uinput -K -d 16 -u 16"
                    }
                    "volume_down" => {
                        "uitest uiInput keyEvent 17 >/dev/null 2>&1 || uinput -K -d 17 -u 17"
                    }
                    "recent" => {
                        "uitest uiInput keyEvent 2078 >/dev/null 2>&1 || uinput -K -d 2078 -u 2078"
                    }
                    other => return Err(format!("不支持的按键 {other}")),
                };
                let target = self.target().await?;
                self.shell(&target, cmd, Duration::from_secs(6)).await?;
                self.after(&format!("按下 {key}"), args, 400).await
            }
            "open" => {
                let app_or_uri = args["target"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("缺少 target")?;
                let target = self.target().await?;
                self.open_target(&target, app_or_uri, None).await?;
                self.after(&format!("打开 {app_or_uri}"), args, 1200).await
            }
            "apps" => {
                let target = self.target().await?;
                let filter = args["filter"].as_str().unwrap_or("");
                let raw = self
                    .shell(&target, "bm dump -a", Duration::from_secs(10))
                    .await?;
                let bundles = parse_bm_bundle_list(&raw, filter);
                Ok(text_content(if bundles.is_empty() {
                    "没有匹配的应用".into()
                } else {
                    bundles.join("\n")
                }))
            }
            "app_state" => {
                let app = args["app"]
                    .as_str()
                    .filter(|s| valid_bundle(s) && !s.contains('/'))
                    .ok_or("缺少有效的鸿蒙应用 Bundle Name")?;
                let target = self.target().await?;
                if args["quit"] == true {
                    self.shell(
                        &target,
                        &format!("aa force-stop {}", shell_word(app)),
                        Duration::from_secs(8),
                    )
                    .await?;
                    return Ok(text_content(format!("ok 已结束 {app}")));
                }
                let info = self
                    .shell(
                        &target,
                        &format!(
                            "aa dump -a 2>/dev/null | head -n 80; echo '---PID---'; pidof {} 2>/dev/null || true",
                            shell_word(app)
                        ),
                        Duration::from_secs(8),
                    )
                    .await?;
                let (aa_part, pid_part) = info.split_once("---PID---").unwrap_or((&info, ""));
                let fg = parse_foreground_bundle(aa_part);
                let has_pid = pid_part.trim().bytes().any(|b| b.is_ascii_digit());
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
                let target = self.target().await?;
                let script = concat!(
                    "for k in ",
                    "persist.sys.ohos.marketname ",
                    "const.product.marketname ",
                    "const.product.name ",
                    "const.product.model ",
                    "const.product.software.version ",
                    "const.ohos.fullname ",
                    "const.ohos.apiversion ",
                    "persist.global.locale ",
                    "persist.global.language; ",
                    "do printf '%s=%s\\n' \"$k\" \"$(param get \"$k\" 2>/dev/null)\"; done; ",
                    "echo '---AA---'; aa dump -a 2>/dev/null | head -n 60"
                );
                let raw = self.shell(&target, script, Duration::from_secs(8)).await?;
                let (param_part, aa_part) = raw.split_once("---AA---").unwrap_or((&raw, ""));
                let mut params = HashMap::new();
                for line in param_part.lines() {
                    if let Some((k, v)) = line.trim().split_once('=') {
                        let v = v.trim();
                        if !v.is_empty() && !v.starts_with("Get parameter") {
                            params.insert(k.trim().to_owned(), v.to_owned());
                        }
                    }
                }
                let display_model = params
                    .get("persist.sys.ohos.marketname")
                    .or_else(|| params.get("const.product.marketname"))
                    .or_else(|| params.get("const.product.name"))
                    .or_else(|| params.get("const.product.model"))
                    .map(String::as_str)
                    .unwrap_or("未知");
                let os = parse_harmony_os_version(
                    params
                        .get("const.product.software.version")
                        .map(String::as_str)
                        .unwrap_or(""),
                    params
                        .get("const.ohos.fullname")
                        .map(String::as_str)
                        .unwrap_or(""),
                    params
                        .get("const.ohos.apiversion")
                        .map(String::as_str)
                        .unwrap_or(""),
                );
                let locale = params
                    .get("persist.global.locale")
                    .or_else(|| params.get("persist.global.language"))
                    .map(String::as_str)
                    .unwrap_or("未知");
                let size = self.screen_size(&target).await.unwrap_or((0, 0));
                let orientation = if size.0 > size.1 {
                    "LANDSCAPE"
                } else {
                    "PORTRAIT"
                };
                let fg = parse_foreground_bundle(aa_part);
                let os_line = if os.starts_with("OpenHarmony") {
                    os
                } else if os.is_empty() {
                    "HarmonyOS 未知".into()
                } else {
                    format!("HarmonyOS {os}")
                };
                Ok(text_content(format!(
                    "机型 {display_model}\n系统 {os_line}\n语言 {locale}\n方向 {orientation}\n屏幕 {}×{}\n前台 {}",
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
    harmony: Harmony,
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
            let target = self
                .harmony
                .online(&self.tool_root, &self.device_id)
                .await?;
            let _ = self.harmony.wake_and_unlock(&self.tool_root, &target).await;
            let mut session = Session {
                tool_root: self.tool_root.clone(),
                harmony: self.harmony.clone(),
                device_id: self.device_id.clone(),
                refs: HashMap::new(),
                last_size: (0, 0),
            };
            if let Some(app) = app {
                let ability = args["ability"]
                    .as_str()
                    .or_else(|| args["activity"].as_str());
                session.open_target(&target, app, ability).await?;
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
    let device_id = if device.starts_with("harmony:") {
        device.to_owned()
    } else {
        format!("harmony:{device}")
    };
    let mut host = Host {
        tool_root,
        harmony: Harmony::default(),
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
    fn layout_formatter_numbers_arkui_nodes_and_skips_empty_containers() {
        let json_tree = r#"{
  "attributes": { "type": "root", "bounds": "[0,0][1216,2688]", "bundleName": "com.huawei.hmos.settings" },
  "children": [
    {
      "attributes": { "type": "Column", "bounds": "[0,0][1216,2688]", "clickable": "false" },
      "children": [
        { "attributes": { "type": "Text", "text": "设置", "bounds": "[60,140][260,220]", "enabled": "true" }, "children": [] },
        { "attributes": { "type": "TextInput", "hint": "搜索设置项", "text": "显示", "bounds": "[80,260][1136,380]", "clickable": "true", "enabled": "true" }, "children": [] },
        { "attributes": { "type": "Toggle", "text": "USB 调试", "checkable": "true", "checked": "true", "clickable": "true", "enabled": "false", "bounds": "[900,500][1100,580]" }, "children": [] }
      ]
    }
  ]
}"#;
        let (rendered, refs) = format_layout_json(json_tree, "", (1216, 2688), true);
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(
            lines[0],
            "# com.huawei.hmos.settings，1216×2688，键盘已弹出"
        );
        assert_eq!(lines[1], "e1 Text「设置」(160,180)");
        assert_eq!(lines[2], "e2 TextInput「搜索设置项」=显示(608,320)");
        assert_eq!(lines[3], "e3 Toggle「USB 调试」=已开启(1000,540) 不可用");
        assert_eq!(refs.len(), 3);
        assert_eq!(refs[&2].center(), (608, 320));
    }

    #[test]
    fn parses_harmony_bm_main_ability_and_bundle_list() {
        let bm_detail = r#"com.huawei.hmos.settings:
{
  "name": "com.huawei.hmos.settings",
  "hapModuleInfos": [
    { "mainElementName": "com.huawei.hmos.settings.MainAbility", "abilityInfos": [{"name": "FallbackAbility"}] }
  ]
}"#;
        assert_eq!(
            parse_main_ability(bm_detail).as_deref(),
            Some("com.huawei.hmos.settings.MainAbility")
        );

        let bm_all =
            "ID: 0:\n\tcom.huawei.hmos.settings\n\tcom.tencent.wechat\n\tcom.huawei.hmos.camera\n";
        assert_eq!(
            parse_bm_bundle_list(bm_all, "huawei"),
            vec!["com.huawei.hmos.camera", "com.huawei.hmos.settings"]
        );
    }

    #[test]
    fn parses_foreground_bundle_from_aa_dump() {
        let dump = r#"
  Mission ID #10
    bundle name [com.huawei.hmos.sceneboard]
    state #BACKGROUND
  Mission ID #12
    bundle name [com.huawei.hmos.settings]
    state #FOREGROUND
"#;
        assert_eq!(parse_foreground_bundle(dump), "com.huawei.hmos.settings");
    }

    #[test]
    fn tool_definitions_match_unified_phone_toolset() {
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
