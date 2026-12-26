//! Android 设备列表、无线配对连接、原生中文输入和工作台操作。
//! ADB 沿用系统的本机端口和配对记录；中文与特殊字符输入通过系统自带的 UiAutomation 完成，不安装第三方服务。
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::digest as ring_digest;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::Mutex;
use tokio::time::timeout;

#[path = "android_wireless.rs"]
mod wireless;

const VERSION: &str = "37.0.3";
const SERVER_PORT: u16 = 5037;
const MAX_FRAME: usize = 12 * 1024 * 1024;
/// 无线配对 24 小时未连接后自动移除本机记录，避免公用测试机被长期远程连接。
const WIRELESS_PAIRING_TTL_SECS: u64 = 24 * 60 * 60;
/// 已过期无凭证提示最多保留 7 天，之后自动清理。
const EXPIRED_NOTICE_TTL_SECS: u64 = 7 * 24 * 60 * 60;
const REMOTE_TEXT_HELPER: &str = "/data/local/tmp/xwx-deck-text-v1.jar";

#[cfg(target_os = "macos")]
const ARCHIVE: (&str, usize, &str) = (
    "darwin",
    16597626,
    "df21339b9371fef9b19264404338dc686f59a88a1dce634b963da344909001d6",
);
#[cfg(windows)]
const ARCHIVE: (&str, usize, &str) = (
    "win",
    8188601,
    "89d108360a3bf2924d3bea837239edaccc22fd6ff5befd3787c4348a9fe4f09d",
);
#[cfg(target_os = "macos")]
const FILES: &[(&str, &str)] = &[
    (
        "adb",
        "a1c4253c2f7336dd3e600689aef1c451ca0c74a614ea8495a79058fcd7299de3",
    ),
    (
        "NOTICE.txt",
        "4bb69d666c27e0d020613e9add9dbe3881aa826b6c4e3641821835616bf76ffb",
    ),
];
#[cfg(windows)]
const FILES: &[(&str, &str)] = &[
    (
        "adb.exe",
        "bae5ce98846b19caa74a34900850caa8b21d01976932b2ad83baeb5de5651aee",
    ),
    (
        "AdbWinApi.dll",
        "ed20abfb8b423029a2278d3947c1a1235774afd1b0e0e08405591e6f1d237a49",
    ),
    (
        "AdbWinUsbApi.dll",
        "ac658211ac7991ce581f4f2efff86358abdca8eb1bc0f38d7686cbf4215f7c1f",
    ),
    (
        "NOTICE.txt",
        "50ba5419a9e1f9e1236dec2aabb18c0a179d225e29155567c9b0baf2fc94a302",
    ),
];

#[derive(Default)]
pub(crate) struct Android {
    install: Mutex<Option<Adb>>,
    inventory: Mutex<()>,
    pairing: Mutex<Option<wireless::QrPairing>>,
    harmony_probed: Mutex<BTreeSet<String>>,
}

#[derive(Clone)]
pub(crate) struct Adb(PathBuf);

#[derive(Debug)]
struct Transport<'a> {
    serial: &'a str,
    status: &'a str,
    model: &'a str,
    wifi: bool,
}

fn transports(output: &str) -> impl Iterator<Item = Transport<'_>> {
    output.lines().filter_map(|line| {
        let mut words = line.split_ascii_whitespace();
        let serial = words.next()?;
        let status = words.next()?;
        if !matches!(status, "device" | "unauthorized" | "offline" | "no")
            || serial.starts_with('-')
            || serial.starts_with("emulator-")
        {
            return None;
        }
        let mut model = "";
        let mut usb = false;
        for item in words {
            usb |= item.starts_with("usb:");
            if let Some(value) = item.strip_prefix("model:") {
                model = value;
            }
        }
        let wifi = !usb && (serial.contains(':') || serial.ends_with("._adb-tls-connect._tcp"));
        Some(Transport {
            serial,
            status,
            model,
            wifi,
        })
    })
}

fn mdns_serial(service: &str) -> Option<&str> {
    let rest = service
        .strip_suffix("._adb-tls-connect._tcp")?
        .strip_prefix("adb-")?;
    let (serial, suffix) = rest.rsplit_once('-')?;
    (!serial.is_empty() && !suffix.is_empty()).then_some(serial)
}

fn is_zero(value: &u64) -> bool {
    *value == 0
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

#[derive(Clone, Deserialize, Serialize)]
struct PairedDevice {
    name: String,
    model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    brand: String,
    os: String,
    /// 旧版双框架鸿蒙（HarmonyOS 2 / 3 / 4，通过 ADB 调试）的系统版本号（`hw_sc.build.platform.version`）。
    #[serde(
        default,
        rename = "harmonyOs",
        skip_serializing_if = "String::is_empty"
    )]
    harmony_os: String,
    wifi: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    endpoint: String,
    #[serde(default, rename = "lastUsedAt", skip_serializing_if = "is_zero")]
    last_used_at: u64,
    #[serde(default, rename = "expiredAt", skip_serializing_if = "is_zero")]
    expired_at: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DisplayMetrics {
    pub(super) width: u32,
    pub(super) height: u32,
    /// 四角物理圆角半径（px）：[TopLeft, TopRight, BottomRight, BottomLeft]。
    pub(super) corners: [u32; 4],
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(super) brand: String,
}

impl PairedDevice {
    fn is_expired(&self) -> bool {
        self.wifi && self.expired_at > 0
    }
    fn row(&self, serial: &str, state: &str) -> Value {
        let effective_state = if self.is_expired() { "expired" } else { state };
        let mut row = json!({
            "id": format!("android:{serial}"),
            "platform": "android",
            "name": self.name,
            "model": self.model,
            "os": self.os,
            "connection": if self.wifi { "wifi" } else { "usb" },
            "endpoint": if self.is_expired() { "" } else { self.endpoint.as_str() },
            "state": effective_state,
            "setup": if effective_state == "unauthorized" { "android_usb_trust" } else { "" },
            "detail": "",
            "line": "",
            "status": "",
            "companion": false,
        });
        if !self.brand.is_empty() {
            row["brand"] = json!(self.brand);
        }
        if !self.harmony_os.is_empty() {
            row["osFamily"] = json!("harmony");
            row["harmonyOs"] = json!(self.harmony_os);
        }
        if self.wifi && self.last_used_at > 0 {
            row["wirelessExpiresAt"] =
                json!(self.last_used_at.saturating_add(WIRELESS_PAIRING_TTL_SECS));
        }
        row
    }
}

fn read_paired_raw(root: &Path) -> Result<(BTreeMap<String, PairedDevice>, u64), String> {
    let path = root.join("android-devices.json");
    match std::fs::read(&path) {
        Ok(bytes) => {
            let parsed = serde_json::from_slice(&bytes)
                .map_err(|e| format!("无法读取 Android 设备记录：{e}"))?;
            Ok((parsed, file_mtime_secs(&path)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((BTreeMap::new(), 0)),
        Err(e) => Err(e.to_string()),
    }
}

type PrunedPaired = (BTreeMap<String, PairedDevice>, Vec<(String, String)>);

fn read_paired_pruned_at(root: &Path, now_secs: u64) -> Result<PrunedPaired, String> {
    let (mut paired, mtime) = read_paired_raw(root)?;
    let mut expired = Vec::new();
    let mut mutated = false;
    paired.retain(|id, entry| {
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

fn read_paired(root: &Path) -> Result<BTreeMap<String, PairedDevice>, String> {
    Ok(read_paired_pruned_at(root, now_unix_secs())?.0)
}

pub(super) fn remembered(root: &Path) -> Result<Vec<Value>, String> {
    Ok(read_paired(root)?
        .into_iter()
        .map(|(id, d)| d.row(&id, "offline"))
        .collect())
}

fn write_paired(root: &Path, paired: &BTreeMap<String, PairedDevice>) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(root).map_err(|e| e.to_string())?;
    serde_json::to_writer(temp.as_file_mut(), paired).map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(root.join("android-devices.json"))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 校验并拆分用户输入的 `IP:端口` 或 `[IPv6]:端口`。返回规范化的地址与主机部分。
pub(super) fn parse_endpoint(raw: &str, label: &str) -> Result<(String, String), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("请填写{label}（格式如 192.168.1.20:38912）"));
    }
    if trimmed.starts_with('-') || trimmed.chars().any(char::is_whitespace) {
        return Err(format!("{label}格式无效，请填写 IP 地址和端口"));
    }
    let (host, port_str) = if let Some(rest) = trimmed.strip_prefix('[') {
        let (ipv6, tail) = rest
            .split_once("]:")
            .ok_or_else(|| format!("{label}需包含端口号，格式如 [fe80::1]:38912"))?;
        if ipv6.is_empty() || !ipv6.bytes().all(|b| b.is_ascii_hexdigit() || b == b':') {
            return Err(format!("{label}中的 IPv6 地址无效"));
        }
        (format!("[{ipv6}]"), tail)
    } else {
        let (h, p) = trimmed
            .rsplit_once(':')
            .ok_or_else(|| format!("{label}需包含端口号，格式如 192.168.1.20:38912"))?;
        if h.is_empty()
            || h.contains(':')
            || !h
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        {
            return Err(format!("{label}中的 IP 地址无效"));
        }
        (h.to_owned(), p)
    };
    let port: u16 = port_str
        .parse()
        .ok()
        .filter(|p| *p > 0)
        .ok_or_else(|| format!("{label}中的端口号须为 1 到 65535 之间的数字"))?;
    Ok((format!("{host}:{port}"), host))
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn valid_install(dir: &Path) -> bool {
    FILES.iter().all(|(file, hash)| {
        std::fs::read(dir.join(file)).is_ok_and(|bytes| digest(&bytes) == *hash)
    })
}

fn install_zip(dir: &Path, bytes: Vec<u8>) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    for (name, hash) in FILES {
        let entry = archive
            .by_name(&format!("platform-tools/{name}"))
            .map_err(|e| e.to_string())?;
        let mut data = Vec::new();
        entry
            .take(24 * 1024 * 1024)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        if digest(&data) != *hash {
            return Err(format!("Android 工具文件校验失败：{name}"));
        }
        let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        temp.write_all(&data).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        if *name == "adb" {
            use std::os::unix::fs::PermissionsExt;
            temp.as_file()
                .set_permissions(std::fs::Permissions::from_mode(0o700))
                .map_err(|e| e.to_string())?;
        }
        temp.persist(dir.join(name)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn install_dir(root: &Path) -> PathBuf {
    root.join("android-tools").join(VERSION)
}

async fn cached_adb(dir: PathBuf) -> Result<Option<Adb>, String> {
    tokio::task::spawn_blocking(move || valid_install(&dir).then(|| Adb(dir.join(FILES[0].0))))
        .await
        .map_err(|e| e.to_string())
}

impl Android {
    pub(super) async fn installed(&self, root: &Path) -> Result<Option<Adb>, String> {
        let Ok(mut install) = self.install.try_lock() else {
            return Ok(None);
        };
        if install.is_none() {
            *install = cached_adb(install_dir(root)).await?;
        }
        Ok(install.clone())
    }

    pub(crate) async fn prepare(&self, root: &Path) -> Result<Adb, String> {
        let mut install = self.install.lock().await;
        if let Some(adb) = install.clone() {
            return Ok(adb);
        }
        let dir = install_dir(root);
        let cached = cached_adb(dir.clone()).await?;
        if cached.is_none() {
            let (os, size, hash) = ARCHIVE;
            let url = format!(
                "https://dl.google.com/android/repository/platform-tools_r{VERSION}-{os}.zip"
            );
            let client = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(12))
                .timeout(Duration::from_secs(90))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| e.to_string())?;
            let mut last_error = String::new();
            let mut downloaded = None;
            for attempt in 0..3 {
                if attempt > 0 {
                    tokio::time::sleep(Duration::from_millis(500 * attempt as u64)).await;
                }
                let step = async {
                    let mut response = client
                        .get(&url)
                        .send()
                        .await
                        .and_then(reqwest::Response::error_for_status)
                        .map_err(|e| format!("下载 Android 调试工具失败：{e}"))?;
                    let mut bytes = Vec::with_capacity(size);
                    while let Some(chunk) = response
                        .chunk()
                        .await
                        .map_err(|e| format!("下载 Android 调试工具中断：{e}"))?
                    {
                        if bytes.len() + chunk.len() > size {
                            return Err("Android 调试工具大小不符".to_owned());
                        }
                        bytes.extend_from_slice(&chunk);
                    }
                    Ok(bytes)
                }
                .await;
                match step {
                    Ok(bytes) => {
                        downloaded = Some(bytes);
                        break;
                    }
                    Err(e) => last_error = e,
                }
            }
            let bytes = downloaded.ok_or(last_error)?;
            if bytes.len() != size || digest(&bytes) != hash {
                return Err("Android 调试工具校验失败".into());
            }
            let install_dir = dir.clone();
            tokio::task::spawn_blocking(move || install_zip(&install_dir, bytes))
                .await
                .map_err(|e| e.to_string())??;
        }
        let adb = cached.unwrap_or_else(|| Adb(dir.join(FILES[0].0)));
        *install = Some(adb.clone());
        Ok(adb)
    }

    pub(super) async fn devices(&self, root: &Path, adb: &Adb) -> Result<Vec<Value>, String> {
        let _lock = self.inventory.lock().await;
        let now = now_unix_secs();
        let (mut paired, expired) = read_paired_pruned_at(root, now)?;
        let mut expired_ids = BTreeSet::new();
        let mut expired_endpoints = BTreeSet::new();
        for (id, ep) in expired {
            if !ep.is_empty() {
                let _ = adb.disconnect_endpoint(&ep).await;
                expired_endpoints.insert(ep);
            }
            if id.contains(':') {
                let _ = adb.disconnect_endpoint(&id).await;
            }
            expired_ids.insert(id);
        }
        for (id, entry) in &paired {
            if entry.is_expired() {
                expired_ids.insert(id.clone());
            }
        }
        let output = adb.list().await?;
        let mut rows = BTreeMap::<String, Value>::new();
        let mut changed = false;
        // 无线先写入。两种方式同时连接时，优先使用 USB。
        let mut live: Vec<_> = transports(&output).collect();
        live.sort_by_key(|transport| !transport.wifi);
        for transport in live {
            let online = transport.status == "device";
            if transport.wifi && expired_endpoints.contains(transport.serial) {
                let _ = adb.disconnect_endpoint(transport.serial).await;
                continue;
            }
            let id = if online && transport.wifi {
                match adb.wireless_id(transport.serial).await {
                    Ok(id) => id,
                    _ => continue,
                }
            } else if transport.wifi {
                // 无线端口离线时沿用已保存的序列号记录，避免把 IP:端口误记成新设备。
                let known = paired
                    .iter()
                    .find(|(_, d)| d.endpoint == transport.serial)
                    .map(|(id, _)| id.clone())
                    .or_else(|| mdns_serial(transport.serial).map(str::to_owned));
                match known {
                    Some(id) if transport.status == "unauthorized" => id,
                    _ => continue,
                }
            } else {
                transport.serial.to_owned()
            };
            if transport.wifi && expired_ids.contains(&id) {
                let _ = adb.disconnect_endpoint(transport.serial).await;
                continue;
            }
            let mut entry = paired.get(&id).cloned().unwrap_or_else(|| {
                let model = transport.model.replace('_', " ");
                PairedDevice {
                    name: if model.is_empty() {
                        "Android 设备".into()
                    } else {
                        model.clone()
                    },
                    model,
                    brand: String::new(),
                    os: String::new(),
                    harmony_os: String::new(),
                    wifi: transport.wifi,
                    endpoint: String::new(),
                    last_used_at: now,
                    expired_at: 0,
                }
            });
            if entry.last_used_at == 0 || (!transport.wifi && online) {
                entry.last_used_at = now;
                entry.expired_at = 0;
            }
            let need_harmony_probe = online
                && entry.harmony_os.is_empty()
                && !self.harmony_probed.lock().await.contains(&id);
            if online
                && (entry.os.is_empty()
                    || entry.name == "Android 设备"
                    || entry.brand.is_empty()
                    || need_harmony_probe)
            {
                if entry.os.is_empty() || entry.name == "Android 设备" || entry.brand.is_empty() {
                    if let Ok(name) = adb
                        .property(transport.serial, "ro.product.marketname")
                        .await
                    {
                        if !name.is_empty() {
                            entry.name = name;
                        }
                    }
                    if entry.name == "Android 设备" || entry.name == entry.model {
                        if let Ok(name) = adb
                            .property(transport.serial, "ro.config.marketing_name")
                            .await
                        {
                            if !name.is_empty() {
                                entry.name = name;
                            }
                        }
                    }
                    if entry.brand.is_empty() {
                        if let Ok(brand) = adb.property(transport.serial, "ro.product.brand").await
                        {
                            if !brand.is_empty() {
                                entry.brand = brand;
                            }
                        }
                    }
                    if entry.model.is_empty() {
                        if let Ok(model) = adb.property(transport.serial, "ro.product.model").await
                        {
                            if !model.is_empty() {
                                entry.model = model.clone();
                                if entry.name == "Android 设备" {
                                    entry.name = model;
                                }
                            }
                        }
                    }
                    if let Ok(os) = adb
                        .property(transport.serial, "ro.build.version.release")
                        .await
                    {
                        entry.os = os;
                    }
                }
                if need_harmony_probe {
                    if let Ok(ver) = adb
                        .property(transport.serial, "hw_sc.build.platform.version")
                        .await
                    {
                        if !ver.is_empty() {
                            entry.harmony_os = ver;
                            if entry.name == "Android 设备" || entry.name == entry.model {
                                if let Ok(name) = adb
                                    .property(transport.serial, "ro.config.marketing_name")
                                    .await
                                {
                                    if !name.is_empty() {
                                        entry.name = name;
                                    }
                                }
                            }
                        }
                    }
                    self.harmony_probed.lock().await.insert(id.clone());
                }
            }
            // USB 授权提示不会盖住这台设备已有的无线连接。
            if !online && rows.get(&id).is_some_and(|row| row["state"] == "online") {
                continue;
            }
            entry.wifi = transport.wifi;
            if online && transport.wifi && !transport.serial.ends_with("._adb-tls-connect._tcp") {
                entry.endpoint = transport.serial.to_owned();
            }
            if online
                && paired.get(&id).is_none_or(|old| {
                    old.name != entry.name
                        || old.model != entry.model
                        || old.brand != entry.brand
                        || old.os != entry.os
                        || old.harmony_os != entry.harmony_os
                        || old.wifi != entry.wifi
                        || old.endpoint != entry.endpoint
                })
            {
                paired.insert(id.clone(), entry.clone());
                changed = true;
            }
            let state = if online { "online" } else { transport.status };
            rows.insert(id.clone(), entry.row(&id, state));
        }
        if changed {
            write_paired(root, &paired)?;
        }
        for (id, entry) in paired {
            rows.entry(id.clone())
                .or_insert_with(|| entry.row(&id, "offline"));
        }
        let mut result: Vec<_> = rows.into_values().collect();
        result.sort_by_key(|row| row["state"] != "online");
        Ok(result)
    }

    pub(super) async fn touch_device(&self, root: &Path, raw_id: &str) {
        let id = raw_id.strip_prefix("android:").unwrap_or(raw_id).trim();
        if id.is_empty() {
            return;
        }
        let _lock = self.inventory.lock().await;
        let Ok((mut paired, _)) = read_paired_raw(root) else {
            return;
        };
        if let Some(entry) = paired.get_mut(id) {
            if entry.is_expired() {
                return;
            }
            entry.last_used_at = now_unix_secs();
            let _ = write_paired(root, &paired);
        }
    }

    pub(super) async fn connect_wireless(
        &self,
        root: &Path,
        adb: &Adb,
        raw_address: &str,
    ) -> Result<(String, Vec<Value>), String> {
        let (address, _) = parse_endpoint(raw_address, "连接地址")?;
        adb.connect_endpoint(&address).await?;
        let id = adb.wait_wireless_id(&address).await?;
        {
            let _lock = self.inventory.lock().await;
            if let Ok((mut paired, _)) = read_paired_raw(root) {
                if let Some(entry) = paired.get_mut(&id) {
                    if !entry.endpoint.is_empty() && entry.endpoint != address {
                        let _ = adb.disconnect_endpoint(&entry.endpoint).await;
                    }
                    entry.last_used_at = now_unix_secs();
                    entry.expired_at = 0;
                    let _ = write_paired(root, &paired);
                }
            }
        }
        let devices = self.devices(root, adb).await?;
        Ok((format!("android:{id}"), devices))
    }

    pub(super) async fn remove_device(
        &self,
        root: &Path,
        raw_id: &str,
    ) -> Result<Vec<Value>, String> {
        let id = raw_id.strip_prefix("android:").unwrap_or(raw_id).trim();
        if id.is_empty() {
            return Err("缺少设备标识".into());
        }
        let mut paired = read_paired(root)?;
        let removed = paired.remove(id);
        if removed.is_some() {
            write_paired(root, &paired)?;
        }
        if let Some(adb) = self.installed(root).await? {
            if let Some(endpoint) = removed
                .as_ref()
                .map(|d| d.endpoint.as_str())
                .filter(|s| !s.is_empty())
            {
                let _ = adb.disconnect_endpoint(endpoint).await;
            }
            if id.contains(':') {
                let _ = adb.disconnect_endpoint(id).await;
            }
            if let Ok(list) = adb.list().await {
                let wifi_endpoints: Vec<String> = transports(&list)
                    .filter(|t| t.wifi)
                    .map(|t| t.serial.to_owned())
                    .collect();
                for ep in wifi_endpoints {
                    if ep == id || adb.wireless_id(&ep).await.ok().as_deref() == Some(id) {
                        let _ = adb.disconnect_endpoint(&ep).await;
                    }
                }
            }
            return self.devices(root, &adb).await;
        }
        remembered(root)
    }
}

/// Avoid letting the CLI replace a running Android Studio or third-party ADB server
/// if that server uses another version of the host protocol.
async fn check_server() -> Result<(), String> {
    use std::io::ErrorKind;
    let mut socket = match tokio::net::TcpStream::connect(("127.0.0.1", SERVER_PORT)).await {
        Ok(socket) => socket,
        Err(e) if e.kind() == ErrorKind::ConnectionRefused => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    socket
        .write_all(b"000chost:version")
        .await
        .map_err(|e| e.to_string())?;
    let mut reply = [0; 12];
    socket
        .read_exact(&mut reply)
        .await
        .map_err(|e| e.to_string())?;
    if &reply != b"OKAY00040029" {
        return Err("本机 ADB 服务版本不兼容。请更新 Android SDK Platform-Tools 后重试。".into());
    }
    Ok(())
}

impl Adb {
    fn base_command(&self) -> Command {
        let mut command = Command::new(&self.0);
        command
            .args(["-P", &SERVER_PORT.to_string()])
            .env_remove("ADB_SERVER_SOCKET")
            .env_remove("ANDROID_ADB_SERVER_ADDRESS")
            .env_remove("ANDROID_ADB_SERVER_PORT")
            .env_remove("ANDROID_SERIAL")
            .env("ADB_REJECT_KILL_SERVER", "1")
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        command
    }

    pub(crate) async fn run_with_timeout(
        &self,
        serial: Option<&str>,
        args: &[&str],
        limit: Duration,
    ) -> Result<Vec<u8>, String> {
        timeout(Duration::from_secs(2), check_server())
            .await
            .map_err(|_| "本机 ADB 服务未响应")??;
        let mut command = self.base_command();
        if let Some(serial) = serial {
            command.args(["-s", serial]);
        }
        let out = timeout(limit, command.args(args).output())
            .await
            .map_err(|_| "Android 调试命令超时，请检查设备连接")?
            .map_err(|e| format!("无法运行 Android 调试工具：{e}"))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let detail = if !stderr.trim().is_empty() {
                stderr.trim()
            } else {
                stdout.trim()
            };
            return Err(localize_adb_error(detail, out.status.to_string()));
        }
        Ok(out.stdout)
    }

    async fn run(&self, serial: Option<&str>, args: &[&str]) -> Result<Vec<u8>, String> {
        self.run_with_timeout(serial, args, Duration::from_secs(10))
            .await
    }

    pub(crate) async fn shell(&self, serial: &str, script: &str) -> Result<String, String> {
        let bytes = self.run(Some(serial), &["shell", script]).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// 唤醒息屏手机并自动解除无密码滑动锁屏。
    pub(crate) async fn wake_and_unlock(&self, serial: &str) -> Result<(), String> {
        let script = concat!(
            "if dumpsys power | grep -qE 'mWakefulness=(Asleep|Dozing)' || ",
            "dumpsys window policy | grep -qE 'showing=true|mShowingLockscreen=true'; then ",
            "input keyevent KEYCODE_WAKEUP; ",
            "wm dismiss-keyguard >/dev/null 2>&1 || true; ",
            "sleep 0.25; ",
            "if dumpsys window policy | grep -qE 'showing=true|mShowingLockscreen=true'; then ",
            "input swipe 540 1800 540 500 200 >/dev/null 2>&1 || true; ",
            "sleep 0.2; ",
            "fi; ",
            "fi"
        );
        let _ = self.shell(serial, script).await?;
        Ok(())
    }

    pub(crate) async fn list(&self) -> Result<String, String> {
        Ok(String::from_utf8_lossy(&self.run(None, &["devices", "-l"]).await?).into_owned())
    }

    pub(crate) async fn property(&self, serial: &str, prop: &str) -> Result<String, String> {
        Ok(
            String::from_utf8_lossy(&self.run(Some(serial), &["shell", "getprop", prop]).await?)
                .trim()
                .to_owned(),
        )
    }

    async fn wait_wireless_id(&self, address: &str) -> Result<String, String> {
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let list = self.list().await?;
            let state = transports(&list)
                .find(|t| t.serial == address)
                .map(|t| t.status);
            match state {
                Some("device") => return self.wireless_id(address).await,
                Some("unauthorized") => {
                    return Err("手机尚未允许无线调试，请在手机弹窗中确认允许后重试。".into())
                }
                _ if Instant::now() >= deadline => {
                    return Err(format!(
                        "已发起无线连接，但设备 {address} 未就绪。请核对无线调试地址后重试。"
                    ))
                }
                _ => tokio::time::sleep(Duration::from_millis(200)).await,
            }
        }
    }

    async fn wireless_id(&self, transport: &str) -> Result<String, String> {
        for key in ["ro.serialno", "ro.boot.serialno"] {
            let serial = self.property(transport, key).await?;
            if !serial.is_empty() && !serial.eq_ignore_ascii_case("unknown") {
                return Ok(serial);
            }
        }
        mdns_serial(transport)
            .map(str::to_owned)
            .ok_or_else(|| "手机未提供可识别的设备序列号。请使用 USB 连接后重试。".to_owned())
    }

    pub(super) async fn pair(&self, raw_address: &str, raw_code: &str) -> Result<String, String> {
        let (address, host) = parse_endpoint(raw_address, "配对地址")?;
        let code = raw_code.trim();
        if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err("请填写手机「无线调试」显示的 6 位数字配对码".into());
        }
        self.pair_at(&address, code).await?;
        Ok(host)
    }

    async fn pair_at(&self, address: &str, code: &str) -> Result<Option<String>, String> {
        timeout(Duration::from_secs(2), check_server())
            .await
            .map_err(|_| "本机 ADB 服务未响应")??;
        let mut command = self.base_command();
        let out = timeout(
            Duration::from_secs(20),
            command.args(["pair", address, code]).output(),
        )
        .await
        .map_err(|_| "无线配对超时。请确认电脑与手机处于同一局域网，并核对配对地址。")?
        .map_err(|e| format!("无法运行 Android 配对命令：{e}"))?;
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let lower = combined.to_ascii_lowercase();
        if !out.status.success()
            || lower.contains("failed:")
            || !lower.contains("successfully paired")
        {
            return Err(localize_wireless_error("无线配对失败", combined.trim()));
        }
        Ok(combined
            .split_once("[guid=")
            .and_then(|(_, tail)| tail.split_once(']'))
            .map(|(guid, _)| guid.to_owned()))
    }

    async fn connect_endpoint(&self, address: &str) -> Result<(), String> {
        timeout(Duration::from_secs(2), check_server())
            .await
            .map_err(|_| "本机 ADB 服务未响应")??;
        let mut command = self.base_command();
        let out = timeout(
            Duration::from_secs(15),
            command.args(["connect", address]).output(),
        )
        .await
        .map_err(|_| "无线连接超时。请确认电脑与手机在同一网络，且手机「无线调试」已开启。")?
        .map_err(|e| format!("无法运行 Android 连接命令：{e}"))?;
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let lower = combined.to_ascii_lowercase();
        let failed = !out.status.success()
            || lower.contains("failed to")
            || lower.contains("cannot connect")
            || lower.contains("unable to connect")
            || lower.contains("bad port")
            || lower.contains("no host");
        if failed {
            return Err(localize_wireless_error("无线连接失败", combined.trim()));
        }
        Ok(())
    }

    async fn disconnect_endpoint(&self, address: &str) -> Result<(), String> {
        let _ = self.run(None, &["disconnect", address]).await;
        Ok(())
    }

    pub(crate) async fn online(&self, id: &str) -> Result<String, String> {
        let id = id.strip_prefix("android:").unwrap_or(id);
        if id.is_empty() || id.starts_with('-') {
            return Err("无效的 Android 设备编号".into());
        }
        let output = self.list().await?;
        let live: Vec<_> = transports(&output)
            .filter(|d| d.status == "device")
            .collect();
        if let Some(usb) = live.iter().find(|d| !d.wifi && d.serial == id) {
            return Ok(usb.serial.into());
        }
        if let Some(direct) = live.iter().find(|d| d.wifi && d.serial == id) {
            return Ok(direct.serial.into());
        }
        for device in live.into_iter().filter(|d| d.wifi) {
            if self.wireless_id(device.serial).await.as_deref() == Ok(id) {
                return Ok(device.serial.into());
            }
        }
        Err("Android 设备未连接。请检查 USB 数据线或无线调试连接。".into())
    }

    pub(crate) async fn frame(&self, serial: &str) -> Result<Vec<u8>, String> {
        let image = self
            .run(Some(serial), &["exec-out", "screencap", "-p"])
            .await?;
        frame_size(&image)?;
        Ok(image)
    }

    pub(super) async fn display_metrics(&self, serial: &str) -> Option<DisplayMetrics> {
        let output = timeout(
            Duration::from_millis(2500),
            self.shell(serial, "dumpsys display"),
        )
        .await
        .ok()?
        .ok()?;
        let mut metrics = parse_display_metrics(&output)?;
        if metrics.brand.is_empty() {
            if let Ok(brand) = self.property(serial, "ro.product.brand").await {
                metrics.brand = brand;
            }
        }
        Some(metrics)
    }

    pub(crate) async fn input(&self, serial: &str, args: &[&str]) -> Result<(), String> {
        // ADB joins shell arguments into a remote command. Quote each value for Android's shell.
        let script = std::iter::once("input".to_owned())
            .chain(args.iter().map(|arg| shell_word(arg)))
            .collect::<Vec<_>>()
            .join(" ");
        self.run(Some(serial), &["shell", &script]).await?;
        Ok(())
    }

    fn helper_jar_path(&self) -> Result<PathBuf, String> {
        let dir = self.0.parent().ok_or("Android 工具目录无效")?;
        let path = dir.join("xwx-deck-text-v1.jar");
        let bytes = text_helper_jar();
        let current = std::fs::read(&path).ok();
        if current.as_deref() != Some(bytes) {
            let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
            temp.write_all(bytes).map_err(|e| e.to_string())?;
            temp.persist(&path).map_err(|e| e.to_string())?;
        }
        Ok(path)
    }

    async fn run_text_helper(&self, serial: &str, mode: &str, encoded: &str) -> Result<(), String> {
        let cmd = format!(
            "test -r {REMOTE_TEXT_HELPER} || exit 44; ANDROID_DATA=/data/local/tmp CLASSPATH=/system/framework/uiautomator.jar:{REMOTE_TEXT_HELPER} app_process /system/bin XwXText {} {}",
            shell_word(mode),
            shell_word(encoded)
        );
        timeout(Duration::from_secs(2), check_server())
            .await
            .map_err(|_| "本机 ADB 服务未响应")??;
        let run_once = || async {
            let mut c = self.base_command();
            c.args(["-s", serial, "shell", &cmd]);
            timeout(Duration::from_secs(10), c.output())
                .await
                .map_err(|_| "Android 文本输入超时".to_owned())?
                .map_err(|e| e.to_string())
        };
        let mut out = run_once().await?;
        if out.status.code() == Some(44) {
            let local = self.helper_jar_path()?;
            let local_str = local.to_string_lossy().into_owned();
            self.run(Some(serial), &["push", &local_str, REMOTE_TEXT_HELPER])
                .await?;
            self.shell(serial, &format!("chmod 0444 {REMOTE_TEXT_HELPER}"))
                .await?;
            out = run_once().await?;
        }
        if out.status.success()
            && String::from_utf8_lossy(&out.stdout)
                .lines()
                .any(|l| l.trim() == "ok")
        {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&out.stderr);
        if stderr.contains("no_focus") {
            return Err("no_focus".into());
        }
        if stderr.contains("set_failed") {
            return Err("set_failed".into());
        }
        Err(format!("文本输入辅助执行失败：{}", stderr.trim()))
    }

    async fn ascii_input(&self, serial: &str, text: &str) -> Result<(), String> {
        // Android `input text` treats `%s` as space and misinterprets bare `%`.
        for (line_idx, line) in text.split('\n').enumerate() {
            if line_idx > 0 {
                self.input(serial, &["keyevent", "KEYCODE_ENTER"]).await?;
            }
            for (seg_idx, segment) in line.split('%').enumerate() {
                if seg_idx > 0 {
                    // Emit literal '%' safely via ASCII segment or keycode.
                    self.input(serial, &["text", "%"]).await?;
                }
                if !segment.is_empty() {
                    self.input(serial, &["text", &segment.replace(' ', "%s")])
                        .await?;
                }
            }
        }
        Ok(())
    }

    /// 统一的 Android 文字输入：优先通过系统 UiAutomation 直接写入 UTF-8 文本（完整支持中文、符号、表情及替换/追加）；
    /// 自定义游戏画布等无障碍节点不可写时，若内容为常见英文字符则回退 `input text`。
    pub(crate) async fn type_text(
        &self,
        serial: &str,
        text: &str,
        append: bool,
        submit: bool,
    ) -> Result<(), String> {
        if text.chars().count() > 4096 {
            return Err("单次输入最多支持 4,096 个字符".into());
        }
        if !text.is_empty() || !append {
            let mode = if append { "append" } else { "replace" };
            let encoded = STANDARD.encode(text.as_bytes());
            if let Err(reason) = self.run_text_helper(serial, mode, &encoded).await {
                let ascii = !text.is_empty()
                    && text
                        .bytes()
                        .all(|c| (b' '..=b'~').contains(&c) || c == b'\n');
                if ascii && append {
                    self.ascii_input(serial, text).await?;
                } else if reason == "no_focus" || reason == "set_failed" {
                    return Err(
                        "未检测到可输入的文本框，请先点击手机画面中的输入框后再输入。".into(),
                    );
                } else if ascii {
                    self.ascii_input(serial, text).await?;
                } else {
                    return Err(reason);
                }
            }
        }
        if submit {
            self.input(serial, &["keyevent", "KEYCODE_ENTER"]).await?;
        }
        Ok(())
    }

    pub(super) async fn action(
        &self,
        serial: &str,
        data: &Value,
        action: &mut Value,
    ) -> Result<(), String> {
        let op = data["op"].as_str().unwrap_or_default();
        match op {
            "tap" | "hold" | "swipe" => {
                // screencap and input both report coordinates in the current display rotation.
                let (w, h) = frame_size(&self.frame(serial).await?)?;
                let point = |x: &str, y: &str| -> Result<(u32, u32), String> {
                    let relative = |key: &str, extent: u32| {
                        data[key]
                            .as_f64()
                            .filter(|v| (0.0..=1.0).contains(v))
                            .map(|v| (v * f64::from(extent - 1)).round() as u32)
                            .ok_or_else(|| format!("无效坐标 {key}"))
                    };
                    Ok((relative(x, w)?, relative(y, h)?))
                };
                let (x, y) = point("x", "y")?;
                action["from"] = json!({"x":x,"y":y});
                action["screen"] = json!({"width":w,"height":h,"unit":"px"});
                if op == "tap" {
                    let cmd = format!(
                        "if dumpsys power | grep -qE 'mWakefulness=(Asleep|Dozing)'; then input keyevent KEYCODE_WAKEUP; wm dismiss-keyguard >/dev/null 2>&1 || true; else input tap {x} {y}; fi"
                    );
                    let _ = self.shell(serial, &cmd).await?;
                    return Ok(());
                }
                let (end_x, end_y) = if op == "swipe" {
                    point("endX", "endY")?
                } else {
                    (x, y)
                };
                if op == "swipe" {
                    action["to"] = json!({"x":end_x,"y":end_y});
                }
                let seconds =
                    data["duration"]
                        .as_f64()
                        .unwrap_or(if op == "hold" { 0.8 } else { 0.4 });
                let ms = (seconds * 1000.0).round().clamp(50.0, 5000.0) as u64;
                action["durationMs"] = json!(ms);
                let cmd = format!(
                    "if dumpsys power | grep -qE 'mWakefulness=(Asleep|Dozing)'; then input keyevent KEYCODE_WAKEUP; wm dismiss-keyguard >/dev/null 2>&1 || true; else input swipe {x} {y} {end_x} {end_y} {ms}; fi"
                );
                let _ = self.shell(serial, &cmd).await?;
                Ok(())
            }
            "home" | "back" => {
                if op == "home" {
                    let _ = self.wake_and_unlock(serial).await;
                }
                self.input(
                    serial,
                    &[
                        "keyevent",
                        if op == "home" {
                            "KEYCODE_HOME"
                        } else {
                            "KEYCODE_BACK"
                        },
                    ],
                )
                .await
            }
            "input" => {
                let submit = data["submit"] == true;
                let text = data["text"].as_str().unwrap_or_default();
                let text = if submit {
                    text.strip_suffix('\n').unwrap_or(text)
                } else {
                    text
                };
                self.type_text(serial, text, true, submit).await
            }
            _ => Err("Android 工作台暂不支持此操作".into()),
        }
    }
}

pub(crate) fn shell_word(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', "'\\''"))
}

pub(crate) fn frame_size(png: &[u8]) -> Result<(u32, u32), String> {
    if !(24..=MAX_FRAME).contains(&png.len()) || !png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
    {
        return Err("Android 设备未返回有效的 PNG 画面".into());
    }
    let w = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let h = u32::from_be_bytes(png[20..24].try_into().unwrap());
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
        return Err("Android 设备画面尺寸无效".into());
    }
    Ok((w, h))
}

fn localize_adb_error(detail: &str, status: String) -> String {
    if detail.is_empty() {
        return format!("Android 调试命令失败（{status}）");
    }
    let lower = detail.to_ascii_lowercase();
    if lower.contains("device unauthorized") {
        format!("手机尚未允许调试，请解锁手机并确认授权（{detail}）")
    } else if lower.contains("insufficient permissions") || lower.contains("no permissions") {
        format!("系统无权访问 Android USB 设备，请检查数据线连接模式或 USB 驱动（{detail}）")
    } else if lower.contains("device offline") {
        format!("Android 设备已离线，请重新插拔数据线或重新连接无线调试（{detail}）")
    } else if lower.contains("device") && lower.contains("not found") {
        format!("Android 设备已断开连接（{detail}）")
    } else {
        detail.to_owned()
    }
}

fn localize_wireless_error(prefix: &str, detail: &str) -> String {
    let lower = detail.to_ascii_lowercase();
    let reason = if lower.contains("wrong password") || lower.contains("invalid") {
        "配对码错误或已过期，请在手机上重新点「使用配对码配对设备」"
    } else if lower.contains("connection refused") {
        "连接被拒绝，请核对手机「无线调试」页面当前显示的 IP 地址和端口"
    } else if lower.contains("timed out")
        || lower.contains("no route to host")
        || lower.contains("unreachable")
    {
        "无法连通手机，请确认电脑与手机连接同一 Wi-Fi 且未开启客户端隔离"
    } else if detail.is_empty() {
        "未返回详细原因"
    } else {
        return format!("{prefix}：{detail}");
    };
    if detail.is_empty() {
        format!("{prefix}：{reason}")
    } else {
        format!("{prefix}：{reason}（{detail}）")
    }
}

// ---------- 纯 Rust 生成 Android 文本输入 DEX JAR ----------
//
// 等价的公开 API 调用（运行在手机自带的 uiautomator.jar 环境）：
//   String mode = args[0];
//   String text = new String(Base64.decode(args[1], 0), "UTF-8");
//   UiAutomationShellWrapper w = new UiAutomationShellWrapper();
//   w.connect();
//   UiAutomation ua = w.getUiAutomation();
//   AccessibilityNodeInfo node = ua.findFocus(1);
//   if (node == null) {
//     AccessibilityNodeInfo root = ua.getRootInActiveWindow();
//     if (root != null) node = root.findFocus(1);
//   }
//   if ("append".equals(mode) && !node.isShowingHintText() && node.getText() != null)
//     text = node.getText().toString() + text;
//   Bundle b = new Bundle();
//   b.putCharSequence("ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE", text);
//   node.performAction(0x00200000, b);
//   w.disconnect();

fn text_helper_jar() -> &'static [u8] {
    static JAR: OnceLock<Vec<u8>> = OnceLock::new();
    JAR.get_or_init(build_text_helper_jar)
}

fn push_uleb128(out: &mut Vec<u8>, mut value: u32) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            out.push(byte | 0x80);
        } else {
            out.push(byte);
            break;
        }
    }
}

fn adler32(bytes: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + u32::from(byte)) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

fn build_text_helper_jar() -> Vec<u8> {
    type ProtoKey = (String, &'static str, Vec<&'static str>);
    type MethodKey = (&'static str, ProtoKey, &'static str);
    type FieldKey = (&'static str, &'static str, &'static str);

    let mut strings = BTreeSet::<String>::new();
    let mut types = BTreeSet::<&'static str>::new();
    let mut protos = Vec::<ProtoKey>::new();
    let mut fields = Vec::<FieldKey>::new();
    let mut methods = Vec::<MethodKey>::new();

    let mut add_type = |t: &'static str, strings: &mut BTreeSet<String>| {
        strings.insert(t.to_owned());
        types.insert(t);
    };
    let shorty_ch = |t: &str| {
        if t.starts_with('L') || t.starts_with('[') {
            'L'
        } else {
            t.chars().next().unwrap_or('V')
        }
    };
    let mut add_method = |cls: &'static str,
                          ret: &'static str,
                          params: &[&'static str],
                          name: &'static str|
     -> MethodKey {
        add_type(cls, &mut strings);
        add_type(ret, &mut strings);
        for &p in params {
            add_type(p, &mut strings);
        }
        strings.insert(name.to_owned());
        let mut shorty = String::new();
        shorty.push(shorty_ch(ret));
        for &p in params {
            shorty.push(shorty_ch(p));
        }
        strings.insert(shorty.clone());
        let pk = (shorty, ret, params.to_vec());
        if !protos.contains(&pk) {
            protos.push(pk.clone());
        }
        let mk = (cls, pk, name);
        if !methods.contains(&mk) {
            methods.push(mk.clone());
        }
        mk
    };

    const CLS: &str = "LXwXText;";
    const OBJ: &str = "Ljava/lang/Object;";
    const STR: &str = "Ljava/lang/String;";
    const ARR_STR: &str = "[Ljava/lang/String;";
    const BYTES: &str = "[B";
    const CS: &str = "Ljava/lang/CharSequence;";
    const WRAP: &str = "Lcom/android/uiautomator/core/UiAutomationShellWrapper;";
    const UA: &str = "Landroid/app/UiAutomation;";
    const NODE: &str = "Landroid/view/accessibility/AccessibilityNodeInfo;";
    const BUNDLE: &str = "Landroid/os/Bundle;";
    const B64: &str = "Landroid/util/Base64;";
    const SB: &str = "Ljava/lang/StringBuilder;";
    const SYS: &str = "Ljava/lang/System;";
    const PS: &str = "Ljava/io/PrintStream;";

    let m_main = add_method(CLS, "V", &[ARR_STR], "main");
    let m_b64 = add_method(B64, BYTES, &[STR, "I"], "decode");
    let m_str_init = add_method(STR, "V", &[BYTES, STR], "<init>");
    let m_str_eq = add_method(STR, "Z", &[OBJ], "equals");
    let m_cs_str = add_method(CS, STR, &[], "toString");
    let m_sb_init = add_method(SB, "V", &[], "<init>");
    let m_sb_app = add_method(SB, SB, &[STR], "append");
    let m_sb_str = add_method(SB, STR, &[], "toString");
    let m_w_init = add_method(WRAP, "V", &[], "<init>");
    let m_w_conn = add_method(WRAP, "V", &[], "connect");
    let m_w_disc = add_method(WRAP, "V", &[], "disconnect");
    let m_w_ua = add_method(WRAP, UA, &[], "getUiAutomation");
    let m_ua_focus = add_method(UA, NODE, &["I"], "findFocus");
    let m_ua_root = add_method(UA, NODE, &[], "getRootInActiveWindow");
    let m_node_focus = add_method(NODE, NODE, &["I"], "findFocus");
    let m_node_hint = add_method(NODE, "Z", &[], "isShowingHintText");
    let m_node_text = add_method(NODE, CS, &[], "getText");
    let m_node_act = add_method(NODE, "Z", &["I", BUNDLE], "performAction");
    let m_bun_init = add_method(BUNDLE, "V", &[], "<init>");
    let m_bun_put = add_method(BUNDLE, "V", &[STR, CS], "putCharSequence");
    let m_println = add_method(PS, "V", &[STR], "println");
    let m_exit = add_method(SYS, "V", &["I"], "exit");

    for name in ["out", "err"] {
        add_type(SYS, &mut strings);
        add_type(PS, &mut strings);
        strings.insert(name.to_owned());
        fields.push((SYS, PS, name));
    }
    let f_out: FieldKey = (SYS, PS, "out");
    let f_err: FieldKey = (SYS, PS, "err");

    for lit in [
        "UTF-8",
        "append",
        "ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE",
        "ok",
        "no_focus",
        "set_failed",
    ] {
        strings.insert(lit.to_owned());
    }

    let s_list: Vec<String> = strings.into_iter().collect();
    let s_idx = |s: &str| {
        s_list
            .binary_search_by(|probe| probe.as_str().cmp(s))
            .unwrap() as u32
    };
    let mut t_list: Vec<&'static str> = types.into_iter().collect();
    t_list.sort_by_key(|t| s_idx(t));
    let t_idx = |t: &str| t_list.iter().position(|x| *x == t).unwrap() as u32;

    protos.sort_by(|a, b| {
        t_idx(a.1).cmp(&t_idx(b.1)).then_with(|| {
            let pa: Vec<u32> = a.2.iter().map(|p| t_idx(p)).collect();
            let pb: Vec<u32> = b.2.iter().map(|p| t_idx(p)).collect();
            pa.cmp(&pb)
        })
    });
    let p_idx = |pk: &ProtoKey| protos.iter().position(|x| x == pk).unwrap() as u32;
    fields.sort_by_key(|f| (t_idx(f.0), s_idx(f.2), t_idx(f.1)));
    let f_idx = |fk: &FieldKey| fields.iter().position(|x| x == fk).unwrap() as u16;
    methods.sort_by_key(|m| (t_idx(m.0), s_idx(m.2), p_idx(&m.1)));
    let m_idx = |mk: &MethodKey| methods.iter().position(|x| x == mk).unwrap() as u16;

    let mut insns = Vec::<u16>::new();
    let mut labels = BTreeMap::<&'static str, usize>::new();
    let mut fixups = Vec::<(usize, &'static str)>::new();

    let const_4 = |insns: &mut Vec<u16>, reg: u16, val: u16| {
        insns.push(0x12 | ((reg & 0xf) << 8) | ((val & 0xf) << 12));
    };
    let const_str = |insns: &mut Vec<u16>, reg: u16, s: &str| {
        insns.extend([0x1a | (reg << 8), s_idx(s) as u16]);
    };
    let new_inst = |insns: &mut Vec<u16>, reg: u16, t: &str| {
        insns.extend([0x22 | (reg << 8), t_idx(t) as u16]);
    };
    let invoke = |insns: &mut Vec<u16>, op: u16, mk: &MethodKey, regs: &[u16]| {
        let mut r = [0u16; 5];
        for (i, &reg) in regs.iter().enumerate() {
            r[i] = reg;
        }
        let w0 = op | (r[4] << 8) | ((regs.len() as u16) << 12);
        let w2 = r[0] | (r[1] << 4) | (r[2] << 8) | (r[3] << 12);
        insns.extend([w0, m_idx(mk), w2]);
    };
    let branch_z = |insns: &mut Vec<u16>,
                    fixups: &mut Vec<(usize, &'static str)>,
                    op: u16,
                    reg: u16,
                    target: &'static str| {
        let pos = insns.len();
        insns.extend([op | (reg << 8), 0]);
        fixups.push((pos, target));
    };
    let goto16 =
        |insns: &mut Vec<u16>, fixups: &mut Vec<(usize, &'static str)>, target: &'static str| {
            let pos = insns.len();
            insns.extend([0x0029, 0]);
            fixups.push((pos, target));
        };

    const_4(&mut insns, 5, 0);
    insns.extend([0x46, 9 | (5 << 8)]); // aget-object v0, v9, v5
    const_4(&mut insns, 5, 1);
    insns.extend([0x46 | (3 << 8), 9 | (5 << 8)]); // aget-object v3, v9, v5
    const_4(&mut insns, 5, 0);
    invoke(&mut insns, 0x71, &m_b64, &[3, 5]);
    insns.push(0x0c | (4 << 8));
    new_inst(&mut insns, 1, STR);
    const_str(&mut insns, 5, "UTF-8");
    invoke(&mut insns, 0x70, &m_str_init, &[1, 4, 5]);

    new_inst(&mut insns, 2, WRAP);
    invoke(&mut insns, 0x70, &m_w_init, &[2]);
    invoke(&mut insns, 0x6e, &m_w_conn, &[2]);
    invoke(&mut insns, 0x6e, &m_w_ua, &[2]);
    insns.push(0x0c | (3 << 8));
    const_4(&mut insns, 5, 1);
    invoke(&mut insns, 0x6e, &m_ua_focus, &[3, 5]);
    insns.push(0x0c | (4 << 8));
    branch_z(&mut insns, &mut fixups, 0x39, 4, "have_node");

    invoke(&mut insns, 0x6e, &m_ua_root, &[3]);
    insns.push(0x0c | (6 << 8));
    branch_z(&mut insns, &mut fixups, 0x38, 6, "no_node");
    const_4(&mut insns, 5, 1);
    invoke(&mut insns, 0x6e, &m_node_focus, &[6, 5]);
    insns.push(0x0c | (4 << 8));
    branch_z(&mut insns, &mut fixups, 0x39, 4, "have_node");

    labels.insert("no_node", insns.len());
    const_str(&mut insns, 7, "no_focus");
    const_4(&mut insns, 8, 2);
    goto16(&mut insns, &mut fixups, "finish");

    labels.insert("have_node", insns.len());
    const_str(&mut insns, 5, "append");
    invoke(&mut insns, 0x6e, &m_str_eq, &[5, 0]);
    insns.push(0x0a | (5 << 8));
    branch_z(&mut insns, &mut fixups, 0x38, 5, "do_set");

    invoke(&mut insns, 0x6e, &m_node_hint, &[4]);
    insns.push(0x0a | (5 << 8));
    branch_z(&mut insns, &mut fixups, 0x39, 5, "do_set");

    invoke(&mut insns, 0x6e, &m_node_text, &[4]);
    insns.push(0x0c | (5 << 8));
    branch_z(&mut insns, &mut fixups, 0x38, 5, "do_set");
    invoke(&mut insns, 0x72, &m_cs_str, &[5]);
    insns.push(0x0c | (5 << 8));
    new_inst(&mut insns, 6, SB);
    invoke(&mut insns, 0x70, &m_sb_init, &[6]);
    invoke(&mut insns, 0x6e, &m_sb_app, &[6, 5]);
    insns.push(0x0c | (6 << 8));
    invoke(&mut insns, 0x6e, &m_sb_app, &[6, 1]);
    insns.push(0x0c | (6 << 8));
    invoke(&mut insns, 0x6e, &m_sb_str, &[6]);
    insns.push(0x0c | (1 << 8));

    labels.insert("do_set", insns.len());
    new_inst(&mut insns, 3, BUNDLE);
    invoke(&mut insns, 0x70, &m_bun_init, &[3]);
    const_str(&mut insns, 5, "ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE");
    invoke(&mut insns, 0x6e, &m_bun_put, &[3, 5, 1]);
    insns.extend([0x15 | (5 << 8), 0x0020]); // const/high16 v5, 0x00200000
    invoke(&mut insns, 0x6e, &m_node_act, &[4, 5, 3]);
    insns.push(0x0a | (5 << 8));
    branch_z(&mut insns, &mut fixups, 0x38, 5, "failed_set");
    const_str(&mut insns, 7, "ok");
    const_4(&mut insns, 8, 0);
    goto16(&mut insns, &mut fixups, "finish");

    labels.insert("failed_set", insns.len());
    const_str(&mut insns, 7, "set_failed");
    const_4(&mut insns, 8, 3);

    labels.insert("finish", insns.len());
    invoke(&mut insns, 0x6e, &m_w_disc, &[2]);
    branch_z(&mut insns, &mut fixups, 0x39, 8, "err_out");
    insns.extend([0x62 | (5 << 8), f_idx(&f_out)]);
    invoke(&mut insns, 0x6e, &m_println, &[5, 7]);
    insns.push(0x000e);

    labels.insert("err_out", insns.len());
    insns.extend([0x62 | (5 << 8), f_idx(&f_err)]);
    invoke(&mut insns, 0x6e, &m_println, &[5, 7]);
    invoke(&mut insns, 0x71, &m_exit, &[8]);
    insns.push(0x000e);

    for (pos, target) in fixups {
        let delta = labels[target] as isize - pos as isize;
        insns[pos + 1] = (delta as i16) as u16;
    }

    let mut buf = vec![0u8; 0x70];
    let align4 = |b: &mut Vec<u8>| {
        while !b.len().is_multiple_of(4) {
            b.push(0);
        }
    };
    let write_u32_at = |b: &mut [u8], off: usize, v: u32| {
        b[off..off + 4].copy_from_slice(&v.to_le_bytes());
    };
    let push_u16 = |b: &mut Vec<u8>, v: u16| b.extend_from_slice(&v.to_le_bytes());
    let push_u32 = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());

    let str_ids_off = buf.len();
    buf.resize(str_ids_off + s_list.len() * 4, 0);
    let type_ids_off = buf.len();
    buf.resize(type_ids_off + t_list.len() * 4, 0);
    let proto_ids_off = buf.len();
    buf.resize(proto_ids_off + protos.len() * 12, 0);
    let field_ids_off = buf.len();
    buf.resize(field_ids_off + fields.len() * 8, 0);
    let meth_ids_off = buf.len();
    buf.resize(meth_ids_off + methods.len() * 8, 0);
    let class_defs_off = buf.len();
    buf.resize(class_defs_off + 32, 0);
    let data_off = buf.len();

    let mut proto_param_offs = Vec::with_capacity(protos.len());
    let mut type_list_count = 0u32;
    let mut first_type_list_off = 0u32;
    for pk in &protos {
        if pk.2.is_empty() {
            proto_param_offs.push(0u32);
        } else {
            align4(&mut buf);
            let off = buf.len() as u32;
            if type_list_count == 0 {
                first_type_list_off = off;
            }
            type_list_count += 1;
            proto_param_offs.push(off);
            push_u32(&mut buf, pk.2.len() as u32);
            for &p in &pk.2 {
                push_u16(&mut buf, t_idx(p) as u16);
            }
        }
    }

    align4(&mut buf);
    let code_off = buf.len() as u32;
    push_u16(&mut buf, 10);
    push_u16(&mut buf, 1);
    push_u16(&mut buf, 3);
    push_u16(&mut buf, 0);
    push_u32(&mut buf, 0);
    push_u32(&mut buf, insns.len() as u32);
    for w in insns {
        push_u16(&mut buf, w);
    }

    let mut str_data_offs = Vec::with_capacity(s_list.len());
    for s in &s_list {
        str_data_offs.push(buf.len() as u32);
        push_uleb128(&mut buf, s.len() as u32);
        buf.extend_from_slice(s.as_bytes());
        buf.push(0);
    }

    let class_data_off = buf.len() as u32;
    push_uleb128(&mut buf, 0);
    push_uleb128(&mut buf, 0);
    push_uleb128(&mut buf, 1);
    push_uleb128(&mut buf, 0);
    push_uleb128(&mut buf, u32::from(m_idx(&m_main)));
    push_uleb128(&mut buf, 0x0009);
    push_uleb128(&mut buf, code_off);

    align4(&mut buf);
    let map_off = buf.len() as u32;
    let map_items = [
        (0x0000u16, 1u32, 0u32),
        (0x0001, s_list.len() as u32, str_ids_off as u32),
        (0x0002, t_list.len() as u32, type_ids_off as u32),
        (0x0003, protos.len() as u32, proto_ids_off as u32),
        (0x0004, fields.len() as u32, field_ids_off as u32),
        (0x0005, methods.len() as u32, meth_ids_off as u32),
        (0x0006, 1, class_defs_off as u32),
        (0x1001, type_list_count, first_type_list_off),
        (0x2001, 1, code_off),
        (0x2002, s_list.len() as u32, str_data_offs[0]),
        (0x2000, 1, class_data_off),
        (0x1000, 1, map_off),
    ];
    push_u32(&mut buf, map_items.len() as u32);
    for (typ, cnt, off) in map_items {
        push_u16(&mut buf, typ);
        push_u16(&mut buf, 0);
        push_u32(&mut buf, cnt);
        push_u32(&mut buf, off);
    }

    align4(&mut buf);
    let file_size = buf.len() as u32;
    let data_size = file_size - data_off as u32;

    for (i, &off) in str_data_offs.iter().enumerate() {
        write_u32_at(&mut buf, str_ids_off + i * 4, off);
    }
    for (i, &t) in t_list.iter().enumerate() {
        write_u32_at(&mut buf, type_ids_off + i * 4, s_idx(t));
    }
    for (i, pk) in protos.iter().enumerate() {
        let base = proto_ids_off + i * 12;
        write_u32_at(&mut buf, base, s_idx(&pk.0));
        write_u32_at(&mut buf, base + 4, t_idx(pk.1));
        write_u32_at(&mut buf, base + 8, proto_param_offs[i]);
    }
    for (i, f) in fields.iter().enumerate() {
        let base = field_ids_off + i * 8;
        buf[base..base + 2].copy_from_slice(&(t_idx(f.0) as u16).to_le_bytes());
        buf[base + 2..base + 4].copy_from_slice(&(t_idx(f.1) as u16).to_le_bytes());
        write_u32_at(&mut buf, base + 4, s_idx(f.2));
    }
    for (i, m) in methods.iter().enumerate() {
        let base = meth_ids_off + i * 8;
        buf[base..base + 2].copy_from_slice(&(t_idx(m.0) as u16).to_le_bytes());
        buf[base + 2..base + 4].copy_from_slice(&(p_idx(&m.1) as u16).to_le_bytes());
        write_u32_at(&mut buf, base + 4, s_idx(m.2));
    }

    write_u32_at(&mut buf, class_defs_off, t_idx(CLS));
    write_u32_at(&mut buf, class_defs_off + 4, 0x0001);
    write_u32_at(&mut buf, class_defs_off + 8, t_idx(OBJ));
    write_u32_at(&mut buf, class_defs_off + 16, u32::MAX);
    write_u32_at(&mut buf, class_defs_off + 24, class_data_off);

    buf[0..8].copy_from_slice(b"dex\n035\0");
    let header_words = [
        file_size,
        0x70,
        0x1234_5678,
        0,
        0,
        map_off,
        s_list.len() as u32,
        str_ids_off as u32,
        t_list.len() as u32,
        type_ids_off as u32,
        protos.len() as u32,
        proto_ids_off as u32,
        fields.len() as u32,
        field_ids_off as u32,
        methods.len() as u32,
        meth_ids_off as u32,
        1,
        class_defs_off as u32,
        data_size,
        data_off as u32,
    ];
    for (i, word) in header_words.into_iter().enumerate() {
        write_u32_at(&mut buf, 32 + i * 4, word);
    }
    let sha1 = ring_digest::digest(&ring_digest::SHA1_FOR_LEGACY_USE_ONLY, &buf[32..]);
    buf[12..32].copy_from_slice(sha1.as_ref());
    let checksum = adler32(&buf[12..]);
    write_u32_at(&mut buf, 8, checksum);

    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let time = zip::DateTime::from_date_and_time(2026, 1, 1, 0, 0, 0).expect("valid zip time");
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .last_modified_time(time);
    zip.start_file("classes.dex", options).expect("dex entry");
    zip.write_all(&buf).expect("write dex");
    zip.finish().expect("finish jar").into_inner()
}

fn parse_dim_pair(segment: &str) -> Option<(u32, u32)> {
    let mut best: Option<(u32, u32)> = None;
    let tokens: Vec<&str> = segment
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    for win in tokens.windows(3) {
        if win[1].eq_ignore_ascii_case("x") {
            if let (Ok(w), Ok(h)) = (win[0].parse::<u32>(), win[2].parse::<u32>()) {
                if (200..=10000).contains(&w) && (200..=10000).contains(&h) {
                    best = Some((w, h));
                    break;
                }
            }
        }
    }
    best
}

fn parse_rounded_corners(block: &str) -> Option<[u32; 4]> {
    let start = block.find("RoundedCorners{")?;
    let tail = &block[start..];
    let end = tail
        .find("}]")
        .map(|i| i + 2)
        .unwrap_or(tail.len().min(600));
    let section = &tail[..end];
    let mut corners = [0u32; 4];
    let mut found = false;
    for chunk in section.split("RoundedCorner{").skip(1) {
        let idx = if chunk.contains("TopLeft") {
            Some(0)
        } else if chunk.contains("TopRight") {
            Some(1)
        } else if chunk.contains("BottomRight") {
            Some(2)
        } else if chunk.contains("BottomLeft") {
            Some(3)
        } else {
            None
        };
        let Some(slot) = idx else {
            continue;
        };
        if let Some(pos) = chunk.find("radius=") {
            let digits: String = chunk[pos + 7..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(r) = digits.parse::<u32>() {
                corners[slot] = r;
                found = true;
            }
        }
    }
    found.then_some(corners)
}

fn parse_display_metrics(dump: &str) -> Option<DisplayMetrics> {
    let mut best: Option<(u8, DisplayMetrics)> = None;
    for marker in ["DisplayDeviceInfo{", "DisplayInfo{"] {
        let is_device_info = marker.starts_with("DisplayDeviceInfo");
        for block in dump.split(marker).skip(1) {
            let capped = &block[..block.len().min(3200)];
            let Some(corners) = parse_rounded_corners(capped) else {
                continue;
            };
            let dims = capped
                .find("real ")
                .and_then(|pos| parse_dim_pair(&capped[pos..capped.len().min(pos + 32)]))
                .or_else(|| parse_dim_pair(&capped[..capped.len().min(200)]));
            let Some((width, height)) = dims else {
                continue;
            };
            let is_on = capped.contains("state ON");
            let is_internal = capped.contains("type INTERNAL")
                || capped.contains("FLAG_DEFAULT_DISPLAY")
                || capped.contains("displayId 0");
            let score = (if is_on { 4 } else { 0 })
                + (if is_internal { 2 } else { 0 })
                + (if is_device_info { 1 } else { 0 });
            if best
                .as_ref()
                .is_none_or(|(best_score, _)| score > *best_score)
            {
                best = Some((
                    score,
                    DisplayMetrics {
                        width,
                        height,
                        corners,
                        brand: String::new(),
                    },
                ));
            }
        }
        if best.is_some() {
            break;
        }
    }
    best.map(|(_, metrics)| metrics)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_usb_waiting_for_trust_from_wireless_and_ignores_emulators() {
        let output = "List of devices attached
usb123 unauthorized usb:0-1
192.0.2.1:37099 device model:Example
emulator-5554 device
";
        let devices: Vec<_> = transports(output).collect();
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].status, "unauthorized");
        assert!(!devices[0].wifi);
        assert!(devices[1].wifi);
    }

    #[test]
    fn remembered_device_is_listed_offline_with_saved_wireless_endpoint() {
        let root = tempfile::tempdir().unwrap();
        assert!(remembered(root.path()).unwrap().is_empty());
        let device = PairedDevice {
            name: "Android 测试设备".into(),
            model: "Example".into(),
            brand: String::new(),
            os: "16".into(),
            harmony_os: String::new(),
            wifi: true,
            endpoint: "192.0.2.8:41234".into(),
            last_used_at: now_unix_secs(),
            expired_at: 0,
        };
        write_paired(root.path(), &BTreeMap::from([("usb123".into(), device)])).unwrap();
        let rows = remembered(root.path()).unwrap();
        assert_eq!(rows[0]["id"], "android:usb123");
        assert_eq!(rows[0]["name"], "Android 测试设备");
        assert_eq!(rows[0]["connection"], "wifi");
        assert_eq!(rows[0]["endpoint"], "192.0.2.8:41234");
        assert_eq!(rows[0]["state"], "offline");
    }

    #[test]
    fn endpoint_validation_checks_host_and_port() {
        assert_eq!(
            parse_endpoint(" 198.51.100.23:38912 ", "配对地址").unwrap(),
            ("198.51.100.23:38912".into(), "198.51.100.23".into())
        );
        assert_eq!(
            parse_endpoint("[fe80::1]:45555", "连接地址").unwrap(),
            ("[fe80::1]:45555".into(), "[fe80::1]".into())
        );
        assert!(parse_endpoint("", "配对地址").is_err());
        assert!(parse_endpoint("198.51.100.23", "配对地址").is_err());
        assert!(parse_endpoint("198.51.100.23:0", "配对地址").is_err());
        assert!(parse_endpoint("198.51.100.23:70000", "配对地址").is_err());
        assert!(parse_endpoint("-bad:1234", "配对地址").is_err());
    }

    #[test]
    fn pure_rust_text_helper_jar_contains_valid_dex_checksum_and_signature() {
        let jar = text_helper_jar();
        let mut archive = zip::ZipArchive::new(Cursor::new(jar)).unwrap();
        let mut dex = Vec::new();
        archive
            .by_name("classes.dex")
            .unwrap()
            .read_to_end(&mut dex)
            .unwrap();
        assert!(dex.starts_with(b"dex\n035\0"));
        let recorded_size = u32::from_le_bytes(dex[32..36].try_into().unwrap()) as usize;
        assert_eq!(recorded_size, dex.len());
        let expected_sha1 = ring_digest::digest(&ring_digest::SHA1_FOR_LEGACY_USE_ONLY, &dex[32..]);
        assert_eq!(&dex[12..32], expected_sha1.as_ref());
        let recorded_checksum = u32::from_le_bytes(dex[8..12].try_into().unwrap());
        assert_eq!(recorded_checksum, adler32(&dex[12..]));
    }

    #[tokio::test]
    async fn remove_device_deletes_remembered_record() {
        let dir = tempfile::tempdir().unwrap();
        let mut paired = BTreeMap::new();
        paired.insert(
            "8f8958eb".to_owned(),
            PairedDevice {
                name: "REDMI Note 15".into(),
                model: "25098RA98C".into(),
                brand: "Redmi".into(),
                os: "16".into(),
                harmony_os: String::new(),
                wifi: true,
                endpoint: "198.51.100.245:39649".into(),
                last_used_at: now_unix_secs(),
                expired_at: 0,
            },
        );
        write_paired(dir.path(), &paired).unwrap();
        assert_eq!(remembered(dir.path()).unwrap().len(), 1);
        let android = Android::default();
        let remaining = android
            .remove_device(dir.path(), "android:8f8958eb")
            .await
            .unwrap();
        assert!(remaining.is_empty());
        assert!(read_paired(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn wireless_paired_device_expires_after_24_hours_while_usb_and_fresh_remain() {
        let dir = tempfile::tempdir().unwrap();
        let now = 1_800_000_000u64;
        let mut paired = BTreeMap::new();
        paired.insert(
            "fresh-wifi".to_owned(),
            PairedDevice {
                name: "Fresh".into(),
                model: "M1".into(),
                brand: String::new(),
                os: "16".into(),
                harmony_os: String::new(),
                wifi: true,
                endpoint: "10.0.0.1:41000".into(),
                last_used_at: now - 3600,
                expired_at: 0,
            },
        );
        paired.insert(
            "stale-wifi".to_owned(),
            PairedDevice {
                name: "Stale".into(),
                model: "M2".into(),
                brand: String::new(),
                os: "16".into(),
                harmony_os: String::new(),
                wifi: true,
                endpoint: "10.0.0.2:41001".into(),
                last_used_at: now - WIRELESS_PAIRING_TTL_SECS,
                expired_at: 0,
            },
        );
        paired.insert(
            "usb-old".to_owned(),
            PairedDevice {
                name: "USB".into(),
                model: "M3".into(),
                brand: String::new(),
                os: "16".into(),
                harmony_os: String::new(),
                wifi: false,
                endpoint: String::new(),
                last_used_at: now - WIRELESS_PAIRING_TTL_SECS * 10,
                expired_at: 0,
            },
        );
        write_paired(dir.path(), &paired).unwrap();

        let (remaining, expired) = read_paired_pruned_at(dir.path(), now).unwrap();
        assert!(!remaining["fresh-wifi"].is_expired());
        assert!(!remaining["usb-old"].is_expired());
        assert!(
            remaining["stale-wifi"].is_expired(),
            "stale wireless entry must be marked expired"
        );
        assert!(
            remaining["stale-wifi"].endpoint.is_empty(),
            "expired wireless entry must wipe saved endpoint"
        );
        assert_eq!(
            remaining["stale-wifi"].row("stale-wifi", "offline")["state"],
            "expired"
        );
        assert_eq!(
            expired,
            vec![("stale-wifi".to_owned(), "10.0.0.2:41001".to_owned())]
        );

        // 7 天后过期占位也会被彻底清理。
        let (after_week, _) =
            read_paired_pruned_at(dir.path(), now + EXPIRED_NOTICE_TTL_SECS).unwrap();
        assert!(!after_week.contains_key("stale-wifi"));
    }

    #[test]
    fn parses_active_display_metrics_including_foldable_dual_screens() {
        let dump = r#"
  DisplayDeviceInfo{"Cover Screen": uniqueId="local:1", 904 x 2316, modeId 1, state OFF, roundedCorners RoundedCorners{[RoundedCorner{position=TopLeft, radius=24, center=Point(24, 24)}, RoundedCorner{position=TopRight, radius=88, center=Point(816, 88)}, RoundedCorner{position=BottomRight, radius=88, center=Point(816, 2228)}, RoundedCorner{position=BottomLeft, radius=24, center=Point(24, 2292)}]}, type INTERNAL}
  DisplayDeviceInfo{"Main Screen": uniqueId="local:2", 1812 x 2176, modeId 2, state ON, roundedCorners=RoundedCorners{[RoundedCorner{position=TopLeft, radius=42, center=Point(42, 42)}, RoundedCorner{position=TopRight, radius=42, center=Point(1770, 42)}, RoundedCorner{position=BottomRight, radius=42, center=Point(1770, 2134)}, RoundedCorner{position=BottomLeft, radius=42, center=Point(42, 2134)}]}, type INTERNAL}
"#;
        let metrics = parse_display_metrics(dump).expect("must parse active foldable screen");
        assert_eq!(metrics.width, 1812);
        assert_eq!(metrics.height, 2176);
        assert_eq!(metrics.corners, [42, 42, 42, 42]);

        let folded = dump
            .replace("state OFF", "state ON_TEMP")
            .replace("state ON,", "state OFF,")
            .replace("state ON_TEMP", "state ON");
        let cover = parse_display_metrics(&folded).expect("must parse active cover screen");
        assert_eq!(cover.width, 904);
        assert_eq!(cover.height, 2316);
        assert_eq!(cover.corners, [24, 88, 88, 24]);

        assert_eq!(
            parse_display_metrics("DisplayDeviceInfo{\"Old\": 1080 x 1920, state ON}"),
            None
        );
    }

    #[test]
    fn legacy_harmonyos_adb_device_exposes_harmony_family_and_version() {
        let device = PairedDevice {
            name: "HUAWEI Mate 40 Pro".into(),
            model: "NOH-AN00".into(),
            brand: "HUAWEI".into(),
            os: "12".into(),
            harmony_os: "4.2.0".into(),
            wifi: false,
            endpoint: String::new(),
            last_used_at: now_unix_secs(),
            expired_at: 0,
        };
        let row = device.row("HW420", "online");
        assert_eq!(row["id"], "android:HW420");
        assert_eq!(row["platform"], "android");
        assert_eq!(row["osFamily"], "harmony");
        assert_eq!(row["harmonyOs"], "4.2.0");
        assert_eq!(row["os"], "12");
    }
}
