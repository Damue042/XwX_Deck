//! 鸿蒙（HarmonyOS 5 / 6 / 7 与 OpenHarmony）HDC 设备管理、画面抓取、触摸/中文输入与无线连接。
//! 旧版 HarmonyOS 2 / 3 / 4（双框架 ADB）继续通过 `android.rs` 驱动，并自动标注为 HarmonyOS 系统版本。

use super::android::{parse_endpoint, shell_word, DisplayMetrics};
use super::harmony_hdc::{HdcHost, HdcTarget};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;
use tokio::time::timeout;

const MAX_FRAME: usize = 12 * 1024 * 1024;
/// 无线连接 24 小时未使用自动移除本机记录，与 Android / iOS 保持一致。
const WIRELESS_PAIRING_TTL_SECS: u64 = 24 * 60 * 60;
const EXPIRED_NOTICE_TTL_SECS: u64 = 7 * 24 * 60 * 60;
const REMOTE_FRAME_JPEG: &str = "/data/local/tmp/xwx-frame.jpeg";
const REMOTE_FRAME_PNG: &str = "/data/local/tmp/xwx-frame.png";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptureMode {
    SnapshotJpeg,
    UitestPng,
    SnapshotPng,
}

#[derive(Clone, Default)]
pub(crate) struct Harmony {
    pub(crate) hdc: HdcHost,
    inventory: Arc<Mutex<()>>,
    capture_modes: Arc<Mutex<HashMap<String, CaptureMode>>>,
    frame_sizes: Arc<Mutex<HashMap<String, (u32, u32)>>>,
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn file_mtime_secs(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn wireless_expired(last_used_at: u64, now_secs: u64) -> bool {
    last_used_at == 0 || now_secs.saturating_sub(last_used_at) >= WIRELESS_PAIRING_TTL_SECS
}

#[derive(Clone)]
struct PairedHarmonyDevice {
    name: String,
    model: String,
    brand: String,
    os: String,
    api_version: String,
    wifi: bool,
    endpoint: String,
    last_used_at: u64,
    expired_at: u64,
}

impl PairedHarmonyDevice {
    fn from_value(v: &Value) -> Option<Self> {
        Some(Self {
            name: v.get("name")?.as_str()?.to_owned(),
            model: v
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            brand: v
                .get("brand")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            os: v.get("os").and_then(Value::as_str).unwrap_or("").to_owned(),
            api_version: v
                .get("api_version")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            wifi: v.get("wifi").and_then(Value::as_bool).unwrap_or(false),
            endpoint: v
                .get("endpoint")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            last_used_at: v.get("lastUsedAt").and_then(Value::as_u64).unwrap_or(0),
            expired_at: v.get("expiredAt").and_then(Value::as_u64).unwrap_or(0),
        })
    }

    fn to_value(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("name".into(), Value::String(self.name.clone()));
        obj.insert("model".into(), Value::String(self.model.clone()));
        if !self.brand.is_empty() {
            obj.insert("brand".into(), Value::String(self.brand.clone()));
        }
        obj.insert("os".into(), Value::String(self.os.clone()));
        if !self.api_version.is_empty() {
            obj.insert(
                "api_version".into(),
                Value::String(self.api_version.clone()),
            );
        }
        obj.insert("wifi".into(), Value::Bool(self.wifi));
        if !self.endpoint.is_empty() {
            obj.insert("endpoint".into(), Value::String(self.endpoint.clone()));
        }
        if self.last_used_at != 0 {
            obj.insert("lastUsedAt".into(), json!(self.last_used_at));
        }
        if self.expired_at != 0 {
            obj.insert("expiredAt".into(), json!(self.expired_at));
        }
        Value::Object(obj)
    }

    fn is_expired(&self) -> bool {
        self.wifi && self.expired_at > 0
    }

    fn row(&self, serial: &str, state: &str, auth_denied: bool) -> Value {
        let effective_state = if self.is_expired() { "expired" } else { state };
        let setup = if effective_state == "unauthorized" {
            if auth_denied {
                "harmony_usb_denied"
            } else {
                "harmony_usb_trust"
            }
        } else {
            ""
        };
        let mut row = json!({
            "id": format!("harmony:{serial}"),
            "platform": "harmony",
            "osFamily": "harmony",
            "name": self.name,
            "model": self.model,
            "os": self.os,
            "connection": if self.wifi { "wifi" } else { "usb" },
            "endpoint": if self.is_expired() { "" } else { self.endpoint.as_str() },
            "state": effective_state,
            "setup": setup,
            "detail": "",
            "line": "",
            "status": "",
            "companion": false,
        });
        if !self.brand.is_empty() {
            row["brand"] = json!(self.brand);
        }
        if !self.api_version.is_empty() {
            row["apiVersion"] = json!(self.api_version);
        }
        if self.wifi && self.last_used_at > 0 {
            row["wirelessExpiresAt"] =
                json!(self.last_used_at.saturating_add(WIRELESS_PAIRING_TTL_SECS));
        }
        row
    }
}

type PairedList = Vec<(String, PairedHarmonyDevice)>;

fn paired_get<'a>(paired: &'a PairedList, id: &str) -> Option<&'a PairedHarmonyDevice> {
    paired.iter().find(|(k, _)| k == id).map(|(_, v)| v)
}

fn paired_get_mut<'a>(paired: &'a mut PairedList, id: &str) -> Option<&'a mut PairedHarmonyDevice> {
    paired.iter_mut().find(|(k, _)| k == id).map(|(_, v)| v)
}

fn paired_upsert(paired: &mut PairedList, id: String, dev: PairedHarmonyDevice) {
    if let Some((_, existing)) = paired.iter_mut().find(|(k, _)| k == &id) {
        *existing = dev;
    } else {
        paired.push((id, dev));
    }
}

fn paired_remove(paired: &mut PairedList, id: &str) -> Option<PairedHarmonyDevice> {
    let idx = paired.iter().position(|(k, _)| k == id)?;
    Some(paired.remove(idx).1)
}

fn read_paired_raw(root: &Path) -> Result<(PairedList, u64), String> {
    let path = root.join("harmony-devices.json");
    match std::fs::read(&path) {
        Ok(bytes) => {
            let parsed: Value =
                serde_json::from_slice(&bytes).map_err(|e| format!("无法读取鸿蒙设备记录：{e}"))?;
            let mut list = Vec::new();
            if let Some(map) = parsed.as_object() {
                for (k, v) in map {
                    if let Some(dev) = PairedHarmonyDevice::from_value(v) {
                        list.push((k.clone(), dev));
                    }
                }
            }
            Ok((list, file_mtime_secs(&path)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Vec::new(), 0)),
        Err(e) => Err(e.to_string()),
    }
}

type PrunedPaired = (PairedList, Vec<(String, String)>);

fn read_paired_pruned_at(root: &Path, now_secs: u64) -> Result<PrunedPaired, String> {
    let (mut paired, mtime) = read_paired_raw(root)?;
    let mut expired = Vec::new();
    let mut mutated = false;
    paired.retain_mut(|(id, entry)| {
        if !entry.wifi {
            return true;
        }
        if entry.expired_at > 0 {
            if now_secs.saturating_sub(entry.expired_at) >= EXPIRED_NOTICE_TTL_SECS {
                mutated = true;
                return false;
            }
            if !entry.endpoint.is_empty() {
                expired.push((id.clone(), std::mem::take(&mut entry.endpoint)));
                mutated = true;
            }
            return true;
        }
        let used = if entry.last_used_at > 0 {
            entry.last_used_at
        } else {
            mtime
        };
        if wireless_expired(used, now_secs) {
            let old_ep = std::mem::take(&mut entry.endpoint);
            entry.last_used_at = used;
            entry.expired_at = now_secs;
            expired.push((id.clone(), old_ep));
            mutated = true;
            return true;
        }
        if entry.last_used_at == 0 {
            entry.last_used_at = used;
        }
        true
    });
    if mutated {
        write_paired(root, &paired)?;
    }
    Ok((paired, expired))
}

fn read_paired(root: &Path) -> Result<PairedList, String> {
    Ok(read_paired_pruned_at(root, now_unix_secs())?.0)
}

#[allow(dead_code)]
pub(super) fn remembered(root: &Path) -> Result<Vec<Value>, String> {
    Ok(read_paired(root)?
        .into_iter()
        .map(|(id, d)| d.row(&id, "offline", false))
        .collect())
}

fn write_paired(root: &Path, paired: &PairedList) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let mut obj = Map::new();
    let mut sorted = paired.clone();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    for (k, v) in sorted {
        obj.insert(k, v.to_value());
    }
    let mut temp = tempfile::NamedTempFile::new_in(root).map_err(|e| e.to_string())?;
    serde_json::to_writer(temp.as_file_mut(), &Value::Object(obj)).map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(root.join("harmony-devices.json"))
        .map_err(|e| e.to_string())?;
    Ok(())
}

// ============================================================================
// 系统属性解析与版本识别（兼容 HarmonyOS 5 / 6 / 7 与 OpenHarmony 3.2–7.0）
// ============================================================================

fn parse_param_lines(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        let Some((key, val)) = trimmed.split_once('=') else {
            continue;
        };
        let v = val.trim();
        if !v.is_empty()
            && !v.eq_ignore_ascii_case("unknown")
            && !v.starts_with("Get parameter")
            && !v.contains("not found")
        {
            map.insert(key.trim().to_owned(), v.to_owned());
        }
    }
    map
}

fn extract_semver_prefix(raw: &str) -> Option<String> {
    for token in raw.split(|c: char| !(c.is_ascii_digit() || c == '.')) {
        let parts: Vec<&str> = token.split('.').filter(|p| !p.is_empty()).collect();
        if parts.len() >= 2
            && parts
                .iter()
                .take(3)
                .all(|p| p.chars().all(|c| c.is_ascii_digit()))
        {
            let major: u32 = parts[0].parse().ok()?;
            if (2..=99).contains(&major) {
                let take = if parts.len() >= 3 { 3 } else { 2 };
                return Some(parts[..take].join("."));
            }
        }
    }
    None
}

pub(crate) fn parse_harmony_os_version(
    software_version: &str,
    fullname: &str,
    api_version: &str,
) -> String {
    if let Some(ver) = extract_semver_prefix(software_version) {
        return ver;
    }
    if !fullname.is_empty() {
        let is_openharmony = fullname.to_ascii_lowercase().contains("openharmony");
        if let Some(ver) = extract_semver_prefix(fullname) {
            return if is_openharmony {
                format!("OpenHarmony {ver}")
            } else {
                ver
            };
        }
    }
    if !api_version.is_empty() && api_version.chars().all(|c| c.is_ascii_digit()) {
        return format!("API {api_version}");
    }
    String::new()
}

fn friendly_device_name(params: &HashMap<String, String>, fallback_dev_name: &str) -> String {
    for key in [
        "persist.sys.ohos.marketname",
        "const.product.marketname",
        "const.product.name",
        "const.product.model",
    ] {
        if let Some(v) = params.get(key) {
            if !v.is_empty() && !v.eq_ignore_ascii_case("localhost") {
                return v.clone();
            }
        }
    }
    if !fallback_dev_name.is_empty() && !fallback_dev_name.eq_ignore_ascii_case("localhost") {
        return fallback_dev_name.to_owned();
    }
    "鸿蒙设备".into()
}

/// 零解码解析 PNG 或 JPEG 尺寸，供触摸坐标映射和帧校验使用。
pub(crate) fn frame_size(bytes: &[u8]) -> Result<(u32, u32), String> {
    if bytes.len() < 24 || bytes.len() > MAX_FRAME {
        return Err("鸿蒙设备未返回有效的画面帧".into());
    }
    // PNG: 8B signature + 4B len + "IHDR" + 4B width + 4B height
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
        let w = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
        let h = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
        if (1..=8192).contains(&w) && (1..=8192).contains(&h) {
            return Ok((w, h));
        }
        return Err("鸿蒙设备 PNG 画面尺寸无效".into());
    }
    // JPEG: SOI (FF D8) -> scan for SOF0..SOF3 / SOF5..SOF7 / SOF9..SOF11 / SOF13..SOF15
    if bytes.starts_with(&[0xFF, 0xD8]) {
        let mut i = 2usize;
        while i + 4 <= bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            while i < bytes.len() && bytes[i] == 0xFF {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let marker = bytes[i];
            i += 1;
            if marker == 0xD8 || marker == 0xD9 || marker == 0x01 || (0xD0..=0xD7).contains(&marker)
            {
                continue;
            }
            if i + 2 > bytes.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
            if seg_len < 2 || i + seg_len > bytes.len() {
                break;
            }
            let is_sof = matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            );
            if is_sof && seg_len >= 7 {
                let h = u32::from(u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]));
                let w = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
                if (1..=8192).contains(&w) && (1..=8192).contains(&h) {
                    return Ok((w, h));
                }
                return Err("鸿蒙设备 JPEG 画面尺寸无效".into());
            }
            i += seg_len;
        }
        return Err("鸿蒙设备 JPEG 画面缺少尺寸信息".into());
    }
    Err("鸿蒙设备返回了不支持的画面格式".into())
}

fn parse_wifi_ip(output: &str) -> Option<Ipv4Addr> {
    for line in output.lines() {
        let trimmed = line.trim();
        for token in trimmed.split_whitespace() {
            let candidate = token
                .strip_prefix("addr:")
                .unwrap_or(token)
                .split('/')
                .next()
                .unwrap_or("");
            if let Ok(ip) = candidate.parse::<Ipv4Addr>() {
                if !ip.is_loopback()
                    && !ip.is_unspecified()
                    && !ip.is_broadcast()
                    && !ip.is_link_local()
                {
                    let octets = ip.octets();
                    // 跳过子网掩码（如 255.255.255.0）和广播地址（末尾 255）
                    if octets[0] != 255 && octets[3] != 255 {
                        return Some(ip);
                    }
                }
            }
        }
    }
    None
}

fn parse_harmony_display_metrics(dump: &str) -> Option<DisplayMetrics> {
    let mut width = 0u32;
    let mut height = 0u32;
    for line in dump.lines() {
        let trimmed = line.trim();
        // 示例：activeMode: 1216x2688 / physical resolution: 1216x2688 / ScreenInfo: ... 1216x2688
        for token in trimmed.split(|c: char| !(c.is_ascii_digit() || c == 'x' || c == 'X')) {
            if let Some((w_str, h_str)) = token.split_once(['x', 'X']) {
                if let (Ok(w), Ok(h)) = (w_str.parse::<u32>(), h_str.parse::<u32>()) {
                    if (300..=8192).contains(&w) && (300..=8192).contains(&h) {
                        width = w;
                        height = h;
                        break;
                    }
                }
            }
        }
        if width > 0 && height > 0 {
            break;
        }
    }
    (width > 0 && height > 0).then_some(DisplayMetrics {
        width,
        height,
        corners: [0, 0, 0, 0],
        brand: String::new(),
    })
}

// ============================================================================
// Harmony 核心操作实现
// ============================================================================

impl Harmony {
    pub(crate) async fn ensure_bridge(&self, root: &Path) {
        self.hdc.ensure_bridge(root).await;
    }

    async fn read_device_params(
        &self,
        root: &Path,
        target: &str,
    ) -> Result<HashMap<String, String>, String> {
        let script = concat!(
            "for k in ",
            "persist.sys.ohos.marketname ",
            "const.product.marketname ",
            "const.product.name ",
            "const.product.model ",
            "const.product.brand ",
            "const.product.software.version ",
            "const.ohos.fullname ",
            "const.ohos.apiversion ",
            "ohos.boot.sn ",
            "const.product.serial; ",
            "do printf '%s=%s\\n' \"$k\" \"$(param get \"$k\" 2>/dev/null)\"; done"
        );
        let out = self
            .hdc
            .shell(root, target, script, Duration::from_secs(6))
            .await?;
        Ok(parse_param_lines(&out))
    }

    async fn wireless_serial(&self, root: &Path, target: &str) -> String {
        if let Ok(out) = self
            .hdc
            .shell(
                root,
                target,
                "param get ohos.boot.sn 2>/dev/null; param get const.product.serial 2>/dev/null",
                Duration::from_secs(4),
            )
            .await
        {
            for line in out.lines().map(str::trim) {
                if !line.is_empty()
                    && !line.eq_ignore_ascii_case("unknown")
                    && !line.starts_with("Get parameter")
                    && line
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                {
                    return line.to_owned();
                }
            }
        }
        target.to_owned()
    }

    pub(crate) async fn devices(&self, root: &Path) -> Result<Vec<Value>, String> {
        let _lock = self.inventory.lock().await;
        let now = now_unix_secs();
        let (mut paired, expired) = read_paired_pruned_at(root, now)?;
        let mut expired_ids = BTreeSet::new();
        let mut expired_endpoints = BTreeSet::new();
        for (id, ep) in expired {
            if !ep.is_empty() {
                self.hdc.disconnect(root, &ep).await;
                expired_endpoints.insert(ep);
            }
            if id.contains(':') {
                self.hdc.disconnect(root, &id).await;
            }
            expired_ids.insert(id);
        }
        for (id, entry) in &paired {
            if entry.is_expired() {
                expired_ids.insert(id.clone());
            }
        }

        let mut live: Vec<HdcTarget> = self.hdc.list_targets(root).await?;
        // 无线先写入，USB 后写入，同时存在时优先使用 USB。
        live.sort_by_key(|t| !t.wifi);

        let mut rows = BTreeMap::<String, Value>::new();
        let mut changed = false;

        for target in live {
            let online = target.status == "online";
            if target.wifi && expired_endpoints.contains(&target.connect_key) {
                self.hdc.disconnect(root, &target.connect_key).await;
                continue;
            }
            let id = if target.wifi && online {
                self.wireless_serial(root, &target.connect_key).await
            } else if target.wifi {
                paired
                    .iter()
                    .find(|(_, d)| d.endpoint == target.connect_key)
                    .map(|(k, _)| k.clone())
                    .unwrap_or_else(|| target.connect_key.clone())
            } else {
                target.connect_key.clone()
            };
            if target.wifi && expired_ids.contains(&id) {
                self.hdc.disconnect(root, &target.connect_key).await;
                continue;
            }

            let mut entry = paired_get(&paired, &id).cloned().unwrap_or_else(|| {
                let name = if !target.dev_name.is_empty()
                    && !target.dev_name.eq_ignore_ascii_case("localhost")
                {
                    target.dev_name.clone()
                } else {
                    "鸿蒙设备".into()
                };
                PairedHarmonyDevice {
                    name,
                    model: String::new(),
                    brand: String::new(),
                    os: String::new(),
                    api_version: String::new(),
                    wifi: target.wifi,
                    endpoint: String::new(),
                    last_used_at: now,
                    expired_at: 0,
                }
            });

            if entry.last_used_at == 0 || (!target.wifi && online) {
                entry.last_used_at = now;
                entry.expired_at = 0;
            }

            if online
                && (entry.os.is_empty()
                    || entry.name == "鸿蒙设备"
                    || entry.model.is_empty()
                    || entry.brand.is_empty())
            {
                if let Ok(params) = self.read_device_params(root, &target.connect_key).await {
                    let name = friendly_device_name(&params, &target.dev_name);
                    if !name.is_empty() && (entry.name == "鸿蒙设备" || name != "鸿蒙设备")
                    {
                        entry.name = name;
                    }
                    if let Some(model) = params.get("const.product.model") {
                        entry.model = model.clone();
                    }
                    if let Some(brand) = params.get("const.product.brand") {
                        entry.brand = brand.clone();
                    }
                    if let Some(api) = params.get("const.ohos.apiversion") {
                        entry.api_version = api.clone();
                    }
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
                    if !os.is_empty() {
                        entry.os = os;
                    }
                }
            }

            if !online && rows.get(&id).is_some_and(|r| r["state"] == "online") {
                continue;
            }
            entry.wifi = target.wifi;
            if online && target.wifi {
                entry.endpoint = target.connect_key.clone();
            }
            if online
                && paired_get(&paired, &id).is_none_or(|old| {
                    old.name != entry.name
                        || old.model != entry.model
                        || old.brand != entry.brand
                        || old.os != entry.os
                        || old.api_version != entry.api_version
                        || old.wifi != entry.wifi
                        || old.endpoint != entry.endpoint
                })
            {
                paired_upsert(&mut paired, id.clone(), entry.clone());
                changed = true;
            }
            let state = if online {
                "online"
            } else {
                target.status.as_str()
            };
            rows.insert(id.clone(), entry.row(&id, state, target.auth_denied));
        }

        if changed {
            write_paired(root, &paired)?;
        }
        for (id, entry) in paired {
            rows.entry(id.clone())
                .or_insert_with(|| entry.row(&id, "offline", false));
        }
        let mut result: Vec<_> = rows.into_values().collect();
        result.sort_by_key(|row| row["state"] != "online");
        Ok(result)
    }

    pub(crate) async fn retry_auth(&self, root: &Path, raw_id: &str) -> Result<Vec<Value>, String> {
        let _ = self.hdc.retry_auth(root, raw_id).await?;
        self.devices(root).await
    }

    pub(crate) async fn touch_device(&self, root: &Path, raw_id: &str) {
        let id = raw_id.strip_prefix("harmony:").unwrap_or(raw_id).trim();
        if id.is_empty() {
            return;
        }
        let _lock = self.inventory.lock().await;
        let Ok((mut paired, _)) = read_paired_raw(root) else {
            return;
        };
        if let Some(entry) = paired_get_mut(&mut paired, id) {
            if entry.is_expired() {
                return;
            }
            entry.last_used_at = now_unix_secs();
            let _ = write_paired(root, &paired);
        }
    }

    pub(crate) async fn connect_wireless(
        &self,
        root: &Path,
        raw_address: &str,
    ) -> Result<(String, Vec<Value>), String> {
        let (address, _) = parse_endpoint(raw_address, "连接地址")?;
        self.hdc.connect_tcp(root, &address).await?;
        let serial = self.wireless_serial(root, &address).await;
        {
            let _lock = self.inventory.lock().await;
            if let Ok((mut paired, _)) = read_paired_raw(root) {
                if let Some(entry) = paired_get_mut(&mut paired, &serial) {
                    if !entry.endpoint.is_empty() && entry.endpoint != address {
                        self.hdc.disconnect(root, &entry.endpoint).await;
                    }
                    entry.last_used_at = now_unix_secs();
                    entry.expired_at = 0;
                    let _ = write_paired(root, &paired);
                }
            }
        }
        let devices = self.devices(root).await?;
        Ok((format!("harmony:{serial}"), devices))
    }

    pub(crate) async fn usb_to_wifi(
        &self,
        root: &Path,
        raw_id: &str,
    ) -> Result<(String, Vec<Value>), String> {
        let target = self.online(root, raw_id).await?;
        if target.contains(':') {
            let devices = self.devices(root).await?;
            let id = raw_id.strip_prefix("harmony:").unwrap_or(raw_id);
            return Ok((format!("harmony:{id}"), devices));
        }
        let ip_out = self
            .hdc
            .shell(
                root,
                &target,
                "ifconfig wlan0 2>/dev/null || ip -4 addr show wlan0 2>/dev/null",
                Duration::from_secs(5),
            )
            .await?;
        let ip = parse_wifi_ip(&ip_out)
            .ok_or("未获取到手机 Wi-Fi 地址，请确认手机已连接与电脑相同的 Wi-Fi")?;
        let port = 5555u16;
        self.hdc.tmode_port(root, &target, port).await?;
        tokio::time::sleep(Duration::from_millis(800)).await;
        let endpoint = format!("{ip}:{port}");
        self.connect_wireless(root, &endpoint).await
    }

    pub(crate) async fn remove_device(
        &self,
        root: &Path,
        raw_id: &str,
    ) -> Result<Vec<Value>, String> {
        let id = raw_id.strip_prefix("harmony:").unwrap_or(raw_id).trim();
        if id.is_empty() {
            return Err("缺少设备标识".into());
        }
        let mut paired = read_paired(root)?;
        let removed = paired_remove(&mut paired, id);
        if removed.is_some() {
            write_paired(root, &paired)?;
        }
        if let Some(ep) = removed
            .as_ref()
            .map(|d| d.endpoint.as_str())
            .filter(|s| !s.is_empty())
        {
            self.hdc.disconnect(root, ep).await;
        }
        if id.contains(':') {
            self.hdc.disconnect(root, id).await;
        }
        if let Ok(list) = self.hdc.list_targets(root).await {
            for t in list.into_iter().filter(|t| t.wifi) {
                if t.connect_key == id
                    || (t.status == "online"
                        && self.wireless_serial(root, &t.connect_key).await == id)
                {
                    self.hdc.disconnect(root, &t.connect_key).await;
                }
            }
        }
        self.devices(root).await
    }

    pub(crate) async fn online(&self, root: &Path, raw_id: &str) -> Result<String, String> {
        let id = raw_id.strip_prefix("harmony:").unwrap_or(raw_id).trim();
        if id.is_empty() || id.starts_with('-') {
            return Err("无效的鸿蒙设备编号".into());
        }
        let list = self.hdc.list_targets(root).await?;
        if let Some(usb) = list
            .iter()
            .find(|t| !t.wifi && t.connect_key == id && t.status == "online")
        {
            return Ok(usb.connect_key.clone());
        }
        if let Some(direct) = list
            .iter()
            .find(|t| t.wifi && t.connect_key == id && t.status == "online")
        {
            return Ok(direct.connect_key.clone());
        }
        if let Some(unauth) = list
            .iter()
            .find(|t| t.connect_key == id && t.status == "unauthorized")
        {
            return Err(if unauth.auth_denied {
                "手机未确认或拒绝了 USB 调试授权，请解锁手机并点击「重试连接」".into()
            } else {
                "手机尚未允许 USB 调试，请解锁手机并在弹窗中点击「允许」".into()
            });
        }
        for dev in list.iter().filter(|t| t.wifi && t.status == "online") {
            if self.wireless_serial(root, &dev.connect_key).await == id {
                return Ok(dev.connect_key.clone());
            }
        }
        Err("鸿蒙设备未连接，请检查 USB 数据线或无线调试连接".into())
    }

    async fn capture_with_mode(
        &self,
        root: &Path,
        target: &str,
        mode: CaptureMode,
    ) -> Result<Vec<u8>, String> {
        let (cmd, remote) = match mode {
            CaptureMode::SnapshotJpeg => (
                format!("snapshot_display -f {REMOTE_FRAME_JPEG}"),
                REMOTE_FRAME_JPEG,
            ),
            CaptureMode::UitestPng => (
                format!("uitest screenCap -p {REMOTE_FRAME_PNG}"),
                REMOTE_FRAME_PNG,
            ),
            CaptureMode::SnapshotPng => (
                format!("snapshot_display -f {REMOTE_FRAME_PNG}"),
                REMOTE_FRAME_PNG,
            ),
        };
        let out = self
            .hdc
            .shell(root, target, &cmd, Duration::from_secs(8))
            .await?;
        let lower = out.to_ascii_lowercase();
        if lower.contains("not found") || lower.contains("inaccessible") || lower.contains("error:")
        {
            return Err(out.trim().to_owned());
        }
        let bytes = self
            .hdc
            .file_recv_bytes(root, target, remote, MAX_FRAME, Duration::from_secs(8))
            .await?;
        let size = frame_size(&bytes)?;
        self.frame_sizes
            .lock()
            .await
            .insert(target.to_owned(), size);
        Ok(bytes)
    }

    pub(crate) async fn frame(&self, root: &Path, target: &str) -> Result<Vec<u8>, String> {
        let cached = self.capture_modes.lock().await.get(target).copied();
        if let Some(mode) = cached {
            if let Ok(bytes) = self.capture_with_mode(root, target, mode).await {
                return Ok(bytes);
            }
        }
        let order = [
            CaptureMode::SnapshotJpeg,
            CaptureMode::UitestPng,
            CaptureMode::SnapshotPng,
        ];
        let mut last_err = String::from("无法获取鸿蒙设备画面");
        for mode in order {
            if Some(mode) == cached {
                continue;
            }
            match self.capture_with_mode(root, target, mode).await {
                Ok(bytes) => {
                    self.capture_modes
                        .lock()
                        .await
                        .insert(target.to_owned(), mode);
                    return Ok(bytes);
                }
                Err(err) => last_err = err,
            }
        }
        Err(last_err)
    }

    pub(crate) async fn screen_dimensions(
        &self,
        root: &Path,
        target: &str,
    ) -> Result<(u32, u32), String> {
        if let Some(size) = self.frame_sizes.lock().await.get(target).copied() {
            if size.0 > 0 && size.1 > 0 {
                return Ok(size);
            }
        }
        frame_size(&self.frame(root, target).await?)
    }

    pub(crate) async fn wake_and_unlock(&self, root: &Path, target: &str) -> Result<(), String> {
        let state = self
            .hdc
            .shell(
                root,
                target,
                "hidumper -s PowerManagerService -a -s 2>/dev/null | head -n 30",
                Duration::from_secs(4),
            )
            .await
            .unwrap_or_default();
        let lower = state.to_ascii_lowercase();
        let asleep = lower.contains("state: 0")
            || lower.contains("inactive")
            || lower.contains("sleep")
            || lower.contains("asleep");
        if asleep {
            let _ = self
                .hdc
                .shell(
                    root,
                    target,
                    "power-shell wakeup >/dev/null 2>&1 || uitest uiInput keyEvent Power >/dev/null 2>&1 || true",
                    Duration::from_secs(4),
                )
                .await;
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        // 检测是否处于锁屏态，若是则尝试上滑解锁（无密码滑动锁屏）
        let lock = self
            .hdc
            .shell(
                root,
                target,
                "hidumper -s WindowManagerService -a -a 2>/dev/null | grep -iE 'ScreenLock|keyguard' | head -n 5",
                Duration::from_secs(4),
            )
            .await
            .unwrap_or_default();
        if lock.to_ascii_lowercase().contains("screenlock") {
            let (w, h) = self
                .screen_dimensions(root, target)
                .await
                .unwrap_or((1080, 2340));
            let cx = w / 2;
            let y1 = (h as f64 * 0.82).round() as u32;
            let y2 = (h as f64 * 0.25).round() as u32;
            let _ = self
                .hdc
                .shell(
                    root,
                    target,
                    &format!(
                        "uitest uiInput swipe {cx} {y1} {cx} {y2} 2400 >/dev/null 2>&1 || uinput -T -m {cx} {y1} {cx} {y2} 220 >/dev/null 2>&1 || true"
                    ),
                    Duration::from_secs(4),
                )
                .await;
        }
        Ok(())
    }

    pub(super) async fn display_metrics(
        &self,
        root: &Path,
        target: &str,
    ) -> Option<DisplayMetrics> {
        let dump = timeout(
            Duration::from_millis(2500),
            self.hdc.shell(
                root,
                target,
                "hidumper -s DisplayManagerService -a -a 2>/dev/null; hidumper -s RenderService -a screen 2>/dev/null",
                Duration::from_millis(2400),
            ),
        )
        .await
        .ok()?
        .ok()?;
        let mut metrics = parse_harmony_display_metrics(&dump)?;
        if let Ok(brand) = self
            .hdc
            .shell(
                root,
                target,
                "param get const.product.brand 2>/dev/null",
                Duration::from_millis(1500),
            )
            .await
        {
            let b = brand.trim();
            if !b.is_empty() && !b.starts_with("Get parameter") {
                metrics.brand = b.to_owned();
            }
        }
        Some(metrics)
    }

    pub(crate) async fn type_text(
        &self,
        root: &Path,
        target: &str,
        text: &str,
        at_point: Option<(u32, u32)>,
        submit: bool,
    ) -> Result<(), String> {
        if text.chars().count() > 4096 {
            return Err("单次输入最多支持 4,096 个字符".into());
        }
        if !text.is_empty() {
            let quoted = shell_word(text);
            let cmd = if let Some((x, y)) = at_point {
                format!(
                    "uitest uiInput inputText {x} {y} {quoted} 2>&1 || uitest uiInput text {quoted} 2>&1"
                )
            } else {
                format!("uitest uiInput text {quoted} 2>&1")
            };
            let out = self
                .hdc
                .shell(root, target, &cmd, Duration::from_secs(10))
                .await?;
            let lower = out.to_ascii_lowercase();
            if lower.contains("failed") && lower.contains("focus") {
                return Err("未检测到可输入的文本框，请先点击手机画面中的输入框后再输入。".into());
            }
        }
        if submit {
            let _ = self
                .hdc
                .shell(
                    root,
                    target,
                    "uitest uiInput keyEvent 2054 >/dev/null 2>&1 || uinput -K -d 2054 -u 2054 >/dev/null 2>&1",
                    Duration::from_secs(5),
                )
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn action(
        &self,
        root: &Path,
        target: &str,
        data: &Value,
        action: &mut Value,
    ) -> Result<(), String> {
        let op = data["op"].as_str().unwrap_or_default();
        match op {
            "tap" | "hold" | "swipe" | "drag" | "zoom" => {
                let (w, h) = self.screen_dimensions(root, target).await?;
                let point = |x: &str, y: &str| -> Result<(u32, u32), String> {
                    let relative = |key: &str, extent: u32| {
                        data[key]
                            .as_f64()
                            .filter(|v| (0.0..=1.0).contains(v))
                            .map(|v| (v * f64::from(extent.saturating_sub(1))).round() as u32)
                            .ok_or_else(|| format!("无效坐标 {key}"))
                    };
                    Ok((relative(x, w)?, relative(y, h)?))
                };
                let (x, y) = point("x", "y")?;
                action["from"] = json!({"x": x, "y": y});
                action["screen"] = json!({"width": w, "height": h, "unit": "px"});
                if op == "tap" {
                    let cmd = format!(
                        "uitest uiInput click {x} {y} >/dev/null 2>&1 || uinput -T -c {x} {y}"
                    );
                    self.hdc
                        .shell(root, target, &cmd, Duration::from_secs(8))
                        .await?;
                    return Ok(());
                }
                if op == "hold" {
                    let seconds = data["duration"].as_f64().unwrap_or(0.8);
                    let ms = (seconds * 1000.0).round().clamp(150.0, 5000.0) as u64;
                    action["durationMs"] = json!(ms);
                    let cmd = if ms > 1200 {
                        format!(
                            "uinput -T -d {x} {y} -i {ms} -u {x} {y} >/dev/null 2>&1 || uitest uiInput longClick {x} {y}"
                        )
                    } else {
                        format!(
                            "uitest uiInput longClick {x} {y} >/dev/null 2>&1 || uinput -T -d {x} {y} -i {ms} -u {x} {y}"
                        )
                    };
                    self.hdc
                        .shell(root, target, &cmd, Duration::from_secs(10))
                        .await?;
                    return Ok(());
                }
                if op == "zoom" {
                    let scale = data["scale"].as_f64().unwrap_or(1.5).clamp(0.25, 4.0);
                    let span = (f64::from(w.min(h)) * 0.22).round() as i32;
                    let (d1, d2) = if scale >= 1.0 {
                        (span / 3, (f64::from(span) * scale.min(2.2)).round() as i32)
                    } else {
                        (span, (f64::from(span) * scale.max(0.3)).round() as i32)
                    };
                    let x1 = (x as i32 - d1).clamp(0, w as i32 - 1);
                    let x2 = (x as i32 - d2).clamp(0, w as i32 - 1);
                    let cmd = format!(
                        "uitest uiInput swipe {x1} {y} {x2} {y} 1200 >/dev/null 2>&1 || uinput -T -m {x1} {y} {x2} {y} 350"
                    );
                    self.hdc
                        .shell(root, target, &cmd, Duration::from_secs(8))
                        .await?;
                    return Ok(());
                }
                let (end_x, end_y) = point("endX", "endY")?;
                action["to"] = json!({"x": end_x, "y": end_y});
                let seconds = data["duration"].as_f64().unwrap_or(0.4);
                let ms = (seconds * 1000.0).round().clamp(50.0, 5000.0) as u64;
                action["durationMs"] = json!(ms);
                let dist = ((f64::from(end_x) - f64::from(x)).powi(2)
                    + (f64::from(end_y) - f64::from(y)).powi(2))
                .sqrt();
                let speed = (dist / (ms as f64 / 1000.0)).round().clamp(200.0, 40000.0) as u32;
                let cmd = if op == "drag" {
                    let hold_ms = data["holdMs"].as_u64().unwrap_or(600).clamp(100, 3000);
                    format!(
                        "uitest uiInput drag {x} {y} {end_x} {end_y} {speed} >/dev/null 2>&1 || uinput -T -g {x} {y} {end_x} {end_y} {hold_ms} {ms}"
                    )
                } else {
                    format!(
                        "uitest uiInput swipe {x} {y} {end_x} {end_y} {speed} >/dev/null 2>&1 || uinput -T -m {x} {y} {end_x} {end_y} {ms}"
                    )
                };
                self.hdc
                    .shell(root, target, &cmd, Duration::from_secs(10))
                    .await?;
                Ok(())
            }
            "home" | "back" => {
                if op == "home" {
                    let _ = self.wake_and_unlock(root, target).await;
                }
                let cmd = if op == "home" {
                    "uitest uiInput keyEvent Home >/dev/null 2>&1 || uinput -K -d 1 -u 1"
                } else {
                    "uitest uiInput keyEvent Back >/dev/null 2>&1 || uinput -K -d 2 -u 2"
                };
                self.hdc
                    .shell(root, target, cmd, Duration::from_secs(6))
                    .await?;
                Ok(())
            }
            "input" => {
                let submit = data["submit"] == true;
                let text = data["text"].as_str().unwrap_or_default();
                let text = if submit {
                    text.strip_suffix('\n').unwrap_or(text)
                } else {
                    text
                };
                self.type_text(root, target, text, None, submit).await
            }
            _ => Err("鸿蒙工作台暂不支持此操作".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_harmonyos_and_openharmony_versions_across_generations() {
        assert_eq!(
            parse_harmony_os_version(
                "BRA-AL00 7.0.0.110(SP1C00E110R4P1)",
                "OpenHarmony-7.0",
                "20"
            ),
            "7.0.0"
        );
        assert_eq!(
            parse_harmony_os_version("ALN-AL00 5.0.0.102(SP3C00E102R4P2)", "", "12"),
            "5.0.0"
        );
        assert_eq!(
            parse_harmony_os_version("PLR-AL00 6.0.0.115(C00E115R4P1)", "", "18"),
            "6.0.0"
        );
        assert_eq!(
            parse_harmony_os_version("", "OpenHarmony-4.1.3.500", "11"),
            "OpenHarmony 4.1.3"
        );
        assert_eq!(parse_harmony_os_version("", "", "12"), "API 12");
    }

    #[test]
    fn parses_png_and_jpeg_frame_dimensions() {
        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
        png.extend_from_slice(&1216u32.to_be_bytes());
        png.extend_from_slice(&2688u32.to_be_bytes());
        assert_eq!(frame_size(&png).unwrap(), (1216, 2688));

        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
        // SOF0 segment: length=11, precision=8, height=2688, width=1216
        jpeg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08]);
        jpeg.extend_from_slice(&2688u16.to_be_bytes());
        jpeg.extend_from_slice(&1216u16.to_be_bytes());
        jpeg.extend_from_slice(&[0x03, 0x01, 0x11, 0x00, 0xFF, 0xD9]);
        // pad to >= 24 bytes
        jpeg.extend_from_slice(&[0u8; 8]);
        assert_eq!(frame_size(&jpeg).unwrap(), (1216, 2688));
    }

    #[test]
    fn parses_wifi_ip_and_display_metrics() {
        let ifconfig = "wlan0     Link encap:Ethernet\n          inet addr:198.51.100.42  Bcast:198.51.100.255  Mask:255.255.255.0\n";
        assert_eq!(
            parse_wifi_ip(ifconfig),
            Some(Ipv4Addr::new(198, 51, 100, 42))
        );

        let ip_addr = "3: wlan0: <BROADCAST,MULTICAST,UP>\n    inet 192.168.1.88/24 brd 192.168.1.255 scope global wlan0\n";
        assert_eq!(parse_wifi_ip(ip_addr), Some(Ipv4Addr::new(192, 168, 1, 88)));

        let dm = "DisplayId: 0\nactiveMode: 1216x2688@120Hz\n";
        let metrics = parse_harmony_display_metrics(dm).unwrap();
        assert_eq!((metrics.width, metrics.height), (1216, 2688));
    }

    #[test]
    fn wireless_expiry_prunes_stale_harmony_records() {
        let dir = tempfile::tempdir().unwrap();
        let now = 1_800_000_000u64;
        let map = vec![(
            "SN1".into(),
            PairedHarmonyDevice {
                name: "HUAWEI Mate 60".into(),
                model: "BRA-AL00".into(),
                brand: "HUAWEI".into(),
                os: "7.0.0".into(),
                api_version: "20".into(),
                wifi: true,
                endpoint: "198.51.100.42:5555".into(),
                last_used_at: now - WIRELESS_PAIRING_TTL_SECS - 10,
                expired_at: 0,
            },
        )];
        write_paired(dir.path(), &map).unwrap();
        let (pruned, expired) = read_paired_pruned_at(dir.path(), now).unwrap();
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].1, "198.51.100.42:5555");
        let row = paired_get(&pruned, "SN1")
            .unwrap()
            .row("SN1", "offline", false);
        assert_eq!(row["state"], "expired");
        assert_eq!(row["endpoint"], "");
    }
}
