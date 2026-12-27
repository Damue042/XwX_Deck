//! Windows 上的 iPhone / iPad：经 Apple 驱动自带的 usbmuxd 和 CoreDevice 服务控制 iOS 17.4 及以上的真机，手机上不装应用。
//! iOS 27 起提供视频画面流；更早的系统连续截图。
//! 画面协商、RTP 回执和 HID 报文参考 Pinky（Apache-2.0，https://github.com/DIYgod/pinky）。
use idevice::{
    amfi::AmfiClient,
    core_device::{
        build_frame_ack, build_liveness, build_multitouch_report, build_pli,
        build_touchscreen_report, is_rtcp, AppServiceClient, ButtonState, CoreDeviceServiceClient,
        DisplayServiceClient, HidSurface, ImageFormat, IndigoHidClient, KeyboardUsage,
        PasteboardServiceClient, ReportBlock, RtpPacket, ScreenCaptureServiceClient,
        TouchscreenContact, UniversalHidServiceClient, DIGITIZER_SURFACE_MAIN_TOUCHSCREEN,
        TOUCHSCREEN_STATE_CONTACT, TOUCHSCREEN_STATE_RELEASE,
    },
    core_device_proxy::CoreDeviceProxy,
    cryptexd::{install_ddi, installed_ddi, Cryptex1Assets},
    lockdown::LockdownClient,
    mobile_image_mounter::ImageMounter,
    pcapd::{DevicePacket, PcapdClient},
    provider::{IdeviceProvider, RsdProvider},
    remote_pairing::{
        connect_tls_psk_tunnel_native, RemotePairingClient, RemotePairingLockdownService,
        RpPairingFile, RpPairingSocket,
    },
    rsd::RsdHandshake,
    tcp::{
        adapter::Adapter,
        handle::{AdapterHandle, UdpSocketHandle},
    },
    usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdConnection, UsbmuxdDevice},
    xpc::{Dictionary, XPCObject},
    IdeviceError, IdeviceService, ReadWrite, RsdService,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::Write,
    net::{IpAddr, Ipv4Addr},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, LazyLock, Mutex as StdMutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::broadcast, sync::Mutex, time::timeout};

pub type R<T> = std::result::Result<T, String>;
type Box2 = Box<dyn ReadWrite>;
const LABEL: &str = "XwX Deck";
const DISPLAY_SERVICE: &str = "com.apple.coredevice.displayservice";
const DEVICE_INFO_SERVICE: &str = "com.apple.coredevice.deviceinfo";
/// iOS 17 起手机在局域网上提供 RemotePairing 服务，Windows 拔线后用它建立开发者通道。
const REMOTE_PAIRING_PORT: u16 = 49152;
/// 无线配对 24 小时未连接后自动移除本机证书与连接地址，避免公用测试机长期保留无线连接权限。
const WIRELESS_PAIRING_TTL_SECS: u64 = 24 * 60 * 60;
/// 过期状态提示在设备列表中最多保留 7 天（不含任何连接凭证或地址），超时自动清理。
const EXPIRED_NOTICE_TTL_SECS: u64 = 7 * 24 * 60 * 60;
const NOT_FOUND: &str = "没有找到这台设备，请插上数据线并解锁。";
pub const DRIVER_MISSING: &str =
    "连接 iPhone 需要 Apple 的驱动。请从 Microsoft Store 安装「Apple 设备」（或安装 iTunes），然后重新插上手机。";

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

async fn mux() -> R<UsbmuxdConnection> {
    UsbmuxdConnection::default()
        .await
        .map_err(|_| DRIVER_MISSING.to_owned())
}

/// usbmuxd 里用 USB 连接的手机。Apple 驱动不转发无线连接，无线手机由 [`remembered`] 提供。
async fn listed() -> R<Vec<UsbmuxdDevice>> {
    let mut all = mux().await?.get_devices().await.map_err(err)?;
    all.retain(|d| d.connection_type == Connection::Usb);
    let mut seen = Vec::<String>::new();
    all.retain(|d| {
        let fresh = !seen.contains(&d.udid);
        seen.push(d.udid.clone());
        fresh
    });
    Ok(all)
}

async fn device(udid: &str) -> R<UsbmuxdDevice> {
    listed()
        .await?
        .into_iter()
        .find(|d| d.udid == udid)
        .ok_or_else(|| NOT_FOUND.to_owned())
}

fn provider(dev: &UsbmuxdDevice) -> idevice::provider::UsbmuxdProvider {
    dev.to_provider(UsbmuxdAddr::default(), LABEL)
}

// ---------- 无线续接 ----------

/// 插线时记下的手机信息。拔线后用这些信息列出手机并经 Wi-Fi 重新建立通道。
/// 过期后立即删除 `.rp` 证书并清空 `ip`，仅保留无凭证提示用于告知用户重新配对。
#[derive(Clone)]
struct Saved {
    ip: Option<IpAddr>,
    name: String,
    model: String,
    os: String,
    last_used_at: u64,
    expired_at: u64,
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

fn remove_wireless_files_in(dir: &Path, udid: &str) {
    for ext in ["json", "rp"] {
        let _ = std::fs::remove_file(dir.join(format!("{udid}.{ext}")));
    }
}

fn wifi_dir() -> R<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA").ok_or("找不到本机应用数据目录")?;
    Ok(PathBuf::from(root).join("XwX Deck/device-tool/ios-wifi"))
}

fn wifi_file(udid: &str, ext: &str) -> R<PathBuf> {
    if udid.is_empty() || !udid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err("设备编号无效".into());
    }
    Ok(wifi_dir()?.join(format!("{udid}.{ext}")))
}

impl Saved {
    fn is_expired(&self) -> bool {
        self.expired_at > 0 || self.ip.is_none()
    }
    fn load_record_in(dir: &Path, udid: &str, now_secs: u64) -> Option<Self> {
        let path = dir.join(format!("{udid}.json"));
        let v: Value = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
        let text = |k: &str| v[k].as_str().unwrap_or("").to_owned();
        let name = text("name");
        let model = text("model");
        let os = text("os");
        let last_used_at = v["lastUsedAt"]
            .as_u64()
            .filter(|&ts| ts > 0)
            .unwrap_or_else(|| file_mtime_secs(&path));
        if let Some(expired_at) = v["expiredAt"].as_u64().filter(|&ts| ts > 0) {
            let _ = std::fs::remove_file(dir.join(format!("{udid}.rp")));
            if now_secs.saturating_sub(expired_at) >= EXPIRED_NOTICE_TTL_SECS {
                remove_wireless_files_in(dir, udid);
                return None;
            }
            return Some(Self {
                ip: None,
                name,
                model,
                os,
                last_used_at,
                expired_at,
            });
        }
        if wireless_expired(last_used_at, now_secs) {
            let _ = std::fs::remove_file(dir.join(format!("{udid}.rp")));
            let stub = Self {
                ip: None,
                name,
                model,
                os,
                last_used_at,
                expired_at: now_secs,
            };
            let _ = stub.save_in(dir, udid);
            return Some(stub);
        }
        let ip = v["ip"].as_str()?.parse().ok()?;
        Some(Self {
            ip: Some(ip),
            name,
            model,
            os,
            last_used_at,
            expired_at: 0,
        })
    }
    fn load_in(dir: &Path, udid: &str, now_secs: u64) -> Option<Self> {
        let saved = Self::load_record_in(dir, udid, now_secs)?;
        (!saved.is_expired()).then_some(saved)
    }
    fn load(udid: &str) -> Option<Self> {
        if udid.is_empty() || !udid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return None;
        }
        Self::load_in(&wifi_dir().ok()?, udid, now_unix_secs())
    }
    fn save_in(&self, dir: &Path, udid: &str) -> R<()> {
        std::fs::create_dir_all(dir).map_err(err)?;
        let last_used_at = if self.last_used_at > 0 {
            self.last_used_at
        } else {
            now_unix_secs()
        };
        let v = if self.is_expired() {
            json!({
                "name": self.name,
                "model": self.model,
                "os": self.os,
                "lastUsedAt": last_used_at,
                "expiredAt": if self.expired_at > 0 { self.expired_at } else { now_unix_secs() },
            })
        } else {
            json!({
                "ip": self.ip.map(|ip| ip.to_string()).unwrap_or_default(),
                "name": self.name,
                "model": self.model,
                "os": self.os,
                "lastUsedAt": last_used_at,
            })
        };
        std::fs::write(dir.join(format!("{udid}.json")), v.to_string()).map_err(err)
    }
    fn save(&self, udid: &str) -> R<()> {
        let path = wifi_file(udid, "json")?;
        let dir = path.parent().ok_or("找不到本机应用数据目录")?;
        self.save_in(dir, udid)
    }
    fn touch(&mut self, udid: &str) {
        if self.is_expired() {
            return;
        }
        self.last_used_at = now_unix_secs();
        let _ = self.save(udid);
    }
    fn row(&self, udid: &str, online: bool) -> Value {
        let expires_at = self.last_used_at.saturating_add(WIRELESS_PAIRING_TTL_SECS);
        if self.is_expired() {
            return json!({
                "id": udid, "platform": "ios", "name": if self.name.is_empty() { "Apple 设备" } else { &self.name },
                "model": self.model, "os": self.os, "connection": "wifi", "endpoint": "",
                "state": "expired", "setup": "", "wirelessExpiresAt": expires_at,
                "detail": "超过 24 小时未连接，无线配对已自动移除，请插上数据线重新配对。",
                "line": "", "status": "", "companion": false,
            });
        }
        json!({
            "id": udid, "platform": "ios", "name": if self.name.is_empty() { "Apple 设备" } else { &self.name },
            "model": self.model, "os": self.os, "connection": "wifi",
            "endpoint": self.ip.map(|ip| ip.to_string()).unwrap_or_default(),
            "state": if online { "online" } else { "offline" }, "setup": "",
            "wirelessExpiresAt": expires_at,
            "detail": if online { "" } else { "手机不在当前网络。请确认手机已解锁并连接 Wi-Fi，或插上数据线。" },
            "line": "", "status": "", "companion": false,
        })
    }
}

/// 已记住的无线设备（含 7 天内的无凭证已过期提示）；同时自动销毁超过 24 小时未连接的 `.rp` 证书。
fn remembered_in(dir: &Path, now_secs: u64) -> Vec<(String, Saved)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut kept = Vec::new();
    let mut rp_files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(udid) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else {
            continue;
        };
        match path.extension().and_then(|e| e.to_str()) {
            Some("json") => {
                if let Some(saved) = Saved::load_record_in(dir, &udid, now_secs) {
                    kept.push((udid, saved));
                }
            }
            Some("rp") => rp_files.push((udid, path)),
            _ => {}
        }
    }
    for (udid, rp_path) in rp_files {
        let active = kept.iter().any(|(id, s)| id == &udid && !s.is_expired());
        if !active && wireless_expired(file_mtime_secs(&rp_path), now_secs) {
            let _ = std::fs::remove_file(rp_path);
        }
    }
    kept
}

fn remembered() -> Vec<(String, Saved)> {
    let Ok(dir) = wifi_dir() else {
        return Vec::new();
    };
    remembered_in(&dir, now_unix_secs())
}

async fn reachable(ip: IpAddr) -> bool {
    matches!(
        timeout(
            Duration::from_millis(800),
            tokio::net::TcpStream::connect((ip, REMOTE_PAIRING_PORT))
        )
        .await,
        Ok(Ok(_))
    )
}

/// 抓包看到的手机 Wi-Fi 发出包的源地址。
fn sender_ip(p: &DevicePacket) -> Option<Ipv4Addr> {
    let d = &p.data;
    if !p.interface_name.starts_with("en")
        || p.io != 1
        || d.len() < 34
        || d[12..14] != [8, 0]
        || d[14] >> 4 != 4
    {
        return None;
    }
    let ip = Ipv4Addr::new(d[26], d[27], d[28], d[29]);
    (!ip.is_unspecified() && !ip.is_loopback() && !ip.is_link_local()).then_some(ip)
}

/// 手机不会通过 USB 报告 Wi-Fi 地址。抓取手机发出的 Wi-Fi 包，逐个地址尝试建立无线通道。
async fn learn_ip(
    udid: &str,
    provider: &dyn IdeviceProvider,
    file: &mut RpPairingFile,
) -> R<IpAddr> {
    let mut capture = PcapdClient::connect(provider)
        .await
        .map_err(|e| format!("无法读取手机网络信息：{e}"))?;
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut tried = Vec::new();
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let Ok(packet) = timeout(left, capture.next_packet()).await else {
            break;
        };
        let Some(ip) = sender_ip(&packet.map_err(err)?) else {
            continue;
        };
        if tried.contains(&ip) {
            continue;
        }
        tried.push(ip);
        if Tunnel::remote(udid, ip.into(), file).await.is_ok() {
            return Ok(ip.into());
        }
    }
    Err("没有找到可以连接的手机 Wi-Fi 地址。请确认手机已连接 Wi-Fi，且与电脑网络互通。".into())
}

struct Tunnel {
    handle: AdapterHandle,
    hs: RsdHandshake,
    /// 无线通道的配对连接。通道使用期间保持打开。
    control: Option<RemotePairingClient<RpPairingSocket<Box2>>>,
}

impl Tunnel {
    /// 插着线时走 USB，否则经 Wi-Fi 连接已记住的手机。
    async fn open(udid: &str) -> R<Self> {
        match listed().await?.into_iter().find(|d| d.udid == udid) {
            Some(dev) => Self::usb(&dev).await,
            None => Self::wifi(udid).await,
        }
    }

    async fn usb(dev: &UsbmuxdDevice) -> R<Self> {
        let proxy = CoreDeviceProxy::connect(&provider(dev) as &dyn IdeviceProvider)
            .await
            .map_err(|e| format!("无法打开开发者通道：{e}"))?;
        let port = proxy.tunnel_info().server_rsd_port;
        let mut handle = proxy
            .create_software_tunnel()
            .map_err(err)?
            .to_async_handle();
        let hs = RsdHandshake::new(handle.connect_to_service_port(port).await.map_err(err)?)
            .await
            .map_err(err)?;
        Ok(Self {
            handle,
            hs,
            control: None,
        })
    }

    async fn wifi(udid: &str) -> R<Self> {
        let mut saved = Saved::load(udid).ok_or(NOT_FOUND)?;
        let ip = saved.ip.ok_or(NOT_FOUND)?;
        let mut file = RpPairingFile::read_from_file(wifi_file(udid, "rp")?)
            .await
            .map_err(|_| NOT_FOUND.to_owned())?;
        let tunnel = Self::remote(udid, ip, &mut file).await?;
        saved.touch(udid);
        Ok(tunnel)
    }

    async fn remote(udid: &str, ip: IpAddr, file: &mut RpPairingFile) -> R<Self> {
        let offline =
            || "手机不在当前网络。请确认手机已解锁并连接 Wi-Fi，或插上数据线。".to_owned();
        let wait = Duration::from_secs(8);
        let tcp = timeout(
            wait,
            tokio::net::TcpStream::connect((ip, REMOTE_PAIRING_PORT)),
        )
        .await
        .map_err(|_| offline())?
        .map_err(|_| offline())?;
        let mut control =
            RemotePairingClient::new(RpPairingSocket::new(Box::new(tcp) as Box2), LABEL);
        let port = timeout(wait, async {
            control.attempt_pair_verify().await?;
            control.validate_pairing(file).await?;
            control.create_tcp_listener().await
        })
        .await
        .map_err(|_| offline())?
        .map_err(|e| format!("无线配对已失效，请插上数据线重新连接：{e}"))?;
        let tcp = timeout(wait, tokio::net::TcpStream::connect((ip, port)))
            .await
            .map_err(|_| offline())?
            .map_err(err)?;
        let tunnel = timeout(
            wait,
            connect_tls_psk_tunnel_native(tcp, control.encryption_key()),
        )
        .await
        .map_err(|_| offline())?
        .map_err(|e| format!("无法打开无线开发者通道：{e}"))?;
        let info = tunnel.info.clone();
        let ours = info.client_address.parse().map_err(err)?;
        let theirs = info.server_address.parse().map_err(err)?;
        let inner: Box2 = Box::new(tunnel.into_inner());
        let mut adapter = Adapter::new(Box::new(inner), ours, theirs);
        adapter.set_mss((info.mtu as usize).saturating_sub(60));
        let mut handle = adapter.to_async_handle();
        let hs = timeout(wait, async {
            RsdHandshake::new(handle.connect_to_service_port(info.server_rsd_port).await?).await
        })
        .await
        .map_err(|_| offline())?
        .map_err(err)?;
        if hs
            .properties
            .get("UniqueDeviceID")
            .and_then(|v| v.as_string())
            != Some(udid)
        {
            return Err("这个地址上的手机不是所选设备。请插上数据线重新连接。".into());
        }
        Ok(Self {
            handle,
            hs,
            control: Some(control),
        })
    }
    /// 按服务名找到端口再建立连接，保持 future 可以跨线程。
    /// 返回装箱的 Send future，避免编译器在 tokio::spawn 里误判服务类型的生命周期。
    fn connect<T: RsdService + Send + 'static>(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = R<T>> + Send + 'static>> {
        let port = self
            .hs
            .services
            .get(T::rsd_service_name().as_ref())
            .map(|s| s.port);
        let mut handle = self.handle.clone();
        Box::pin(async move {
            let port = port.ok_or_else(|| "手机未装载开发者磁盘映像。".to_owned())?;
            let stream = handle.connect_to_service_port(port).await.map_err(err)?;
            T::from_stream(stream).await.map_err(err)
        })
    }

    /// 读取当前点亮的内建屏幕。折叠屏等双屏设备有多个内建显示，展开内屏时外屏背光关闭。
    async fn active_display(&self) -> Option<DisplayTarget> {
        let port = self.hs.services.get(DEVICE_INFO_SERVICE)?.port;
        let mut handle = self.handle.clone();
        let value = timeout(Duration::from_secs(3), async {
            let stream = handle.connect_to_service_port(port).await.ok()?;
            let mut client = CoreDeviceServiceClient::new(stream).await.ok()?;
            client
                .invoke_with_plist(
                    "com.apple.coredevice.feature.getdisplayinfo",
                    plist::Dictionary::new(),
                )
                .await
                .ok()
        })
        .await
        .ok()??;
        pick_active_display(&value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DisplayTarget {
    id: i64,
    primary: bool,
    unique_id: Option<String>,
    multiple_integrated: bool,
}

fn pick_active_display(value: &plist::Value) -> Option<DisplayTarget> {
    let displays = value.as_dictionary()?.get("displays")?.as_array()?;
    let integrated: Vec<&plist::Dictionary> = displays
        .iter()
        .filter_map(plist::Value::as_dictionary)
        .filter(|d| {
            let external = d.get("external").and_then(plist::Value::as_boolean);
            let kind = d.get("type").and_then(plist::Value::as_dictionary);
            let is_external_kind =
                kind.is_some_and(|t| t.contains_key("external") || t.contains_key("wireless"));
            external != Some(true)
                && !is_external_kind
                && d.get("displayId")
                    .and_then(plist::Value::as_signed_integer)
                    .is_some()
        })
        .collect();
    let multiple_integrated = integrated.len() > 1;
    let rank = |d: &plist::Dictionary| {
        let active = d.get("active").and_then(plist::Value::as_boolean) == Some(true);
        let lit = d
            .get("backlightState")
            .and_then(plist::Value::as_string)
            .is_some_and(|s| !s.is_empty() && !s.eq_ignore_ascii_case("off"));
        let primary = d.get("primary").and_then(plist::Value::as_boolean) == Some(true);
        (active && lit, active || lit, primary)
    };
    // `max_by_key` 在键相同时返回后面的元素，反转后保留原始顺序中的第一个最佳项。
    let best = integrated.into_iter().rev().max_by_key(|d| rank(d))?;
    let id = best.get("displayId")?.as_signed_integer()?;
    let primary = best.get("primary").and_then(plist::Value::as_boolean) == Some(true);
    let unique_id = best
        .get("uniqueId")
        .and_then(plist::Value::as_string)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Some(DisplayTarget {
        id,
        primary,
        unique_id,
        multiple_integrated,
    })
}

fn extract_touchscreens(surfaces: &[HidSurface]) -> Vec<(u64, Option<String>)> {
    surfaces
        .iter()
        .filter(|s| {
            (s.primary_usage_page == Some(13) && s.primary_usage == Some(4))
                || s.product
                    .as_deref()
                    .is_some_and(|p| p.starts_with("CoreDevice touchscreen("))
        })
        .map(|s| {
            let unique_id = s
                .product
                .as_deref()
                .and_then(|p| p.strip_prefix("CoreDevice touchscreen("))
                .and_then(|p| p.strip_suffix(')'))
                .filter(|id| !id.is_empty() && *id != "nil")
                .map(str::to_owned);
            (s.service_id, unique_id)
        })
        .collect()
}

fn pick_touchscreen_service(
    touchscreens: &[(u64, Option<String>)],
    active_unique_id: Option<&str>,
) -> u64 {
    if let Some(uid) = active_unique_id.filter(|s| !s.is_empty()) {
        if let Some((service_id, _)) = touchscreens
            .iter()
            .find(|(_, id)| id.as_deref() == Some(uid))
        {
            return *service_id;
        }
    }
    if touchscreens
        .iter()
        .any(|(id, _)| *id == DIGITIZER_SURFACE_MAIN_TOUCHSCREEN)
    {
        return DIGITIZER_SURFACE_MAIN_TOUCHSCREEN;
    }
    touchscreens
        .first()
        .map(|(id, _)| *id)
        .unwrap_or(DIGITIZER_SURFACE_MAIN_TOUCHSCREEN)
}

fn model_name(product: &str) -> String {
    const NAMES: &[(&str, &str)] = &[
        ("iPhone12,1", "iPhone 11"),
        ("iPhone12,3", "iPhone 11 Pro"),
        ("iPhone12,5", "iPhone 11 Pro Max"),
        ("iPhone12,8", "iPhone SE (2nd generation)"),
        ("iPhone13,1", "iPhone 12 mini"),
        ("iPhone13,2", "iPhone 12"),
        ("iPhone13,3", "iPhone 12 Pro"),
        ("iPhone13,4", "iPhone 12 Pro Max"),
        ("iPhone14,4", "iPhone 13 mini"),
        ("iPhone14,5", "iPhone 13"),
        ("iPhone14,2", "iPhone 13 Pro"),
        ("iPhone14,3", "iPhone 13 Pro Max"),
        ("iPhone14,6", "iPhone SE (3rd generation)"),
        ("iPhone14,7", "iPhone 14"),
        ("iPhone14,8", "iPhone 14 Plus"),
        ("iPhone15,2", "iPhone 14 Pro"),
        ("iPhone15,3", "iPhone 14 Pro Max"),
        ("iPhone15,4", "iPhone 15"),
        ("iPhone15,5", "iPhone 15 Plus"),
        ("iPhone16,1", "iPhone 15 Pro"),
        ("iPhone16,2", "iPhone 15 Pro Max"),
        ("iPhone17,1", "iPhone 16 Pro"),
        ("iPhone17,2", "iPhone 16 Pro Max"),
        ("iPhone17,3", "iPhone 16"),
        ("iPhone17,4", "iPhone 16 Plus"),
        ("iPhone17,5", "iPhone 16e"),
        ("iPhone18,1", "iPhone 17 Pro"),
        ("iPhone18,2", "iPhone 17 Pro Max"),
        ("iPhone18,3", "iPhone 17"),
        ("iPhone18,4", "iPhone Air"),
        ("iPhone18,5", "iPhone 17e"),
        ("iPad8,1", "iPad Pro 11-inch (1st generation)"),
        ("iPad8,2", "iPad Pro 11-inch (1st generation)"),
        ("iPad8,3", "iPad Pro 11-inch (1st generation)"),
        ("iPad8,4", "iPad Pro 11-inch (1st generation)"),
        ("iPad8,5", "iPad Pro 12.9-inch (3rd generation)"),
        ("iPad8,6", "iPad Pro 12.9-inch (3rd generation)"),
        ("iPad8,7", "iPad Pro 12.9-inch (3rd generation)"),
        ("iPad8,8", "iPad Pro 12.9-inch (3rd generation)"),
        ("iPad8,9", "iPad Pro 11-inch (2nd generation)"),
        ("iPad8,10", "iPad Pro 11-inch (2nd generation)"),
        ("iPad8,11", "iPad Pro 12.9-inch (4th generation)"),
        ("iPad8,12", "iPad Pro 12.9-inch (4th generation)"),
        ("iPad11,1", "iPad mini (5th generation)"),
        ("iPad11,2", "iPad mini (5th generation)"),
        ("iPad11,3", "iPad Air (3rd generation)"),
        ("iPad11,4", "iPad Air (3rd generation)"),
        ("iPad11,6", "iPad (8th generation)"),
        ("iPad11,7", "iPad (8th generation)"),
        ("iPad12,1", "iPad (9th generation)"),
        ("iPad12,2", "iPad (9th generation)"),
        ("iPad13,1", "iPad Air (4th generation)"),
        ("iPad13,2", "iPad Air (4th generation)"),
        ("iPad13,4", "iPad Pro 11-inch (3rd generation)"),
        ("iPad13,5", "iPad Pro 11-inch (3rd generation)"),
        ("iPad13,6", "iPad Pro 11-inch (3rd generation)"),
        ("iPad13,7", "iPad Pro 11-inch (3rd generation)"),
        ("iPad13,8", "iPad Pro 12.9-inch (5th generation)"),
        ("iPad13,9", "iPad Pro 12.9-inch (5th generation)"),
        ("iPad13,10", "iPad Pro 12.9-inch (5th generation)"),
        ("iPad13,11", "iPad Pro 12.9-inch (5th generation)"),
        ("iPad13,16", "iPad Air (5th generation)"),
        ("iPad13,17", "iPad Air (5th generation)"),
        ("iPad13,18", "iPad (10th generation)"),
        ("iPad13,19", "iPad (10th generation)"),
        ("iPad14,1", "iPad mini (6th generation)"),
        ("iPad14,2", "iPad mini (6th generation)"),
        ("iPad14,3", "iPad Pro 11-inch (4th generation)"),
        ("iPad14,4", "iPad Pro 11-inch (4th generation)"),
        ("iPad14,5", "iPad Pro 12.9-inch (6th generation)"),
        ("iPad14,6", "iPad Pro 12.9-inch (6th generation)"),
        ("iPad14,8", "iPad Air 11-inch (M2)"),
        ("iPad14,9", "iPad Air 11-inch (M2)"),
        ("iPad14,10", "iPad Air 13-inch (M2)"),
        ("iPad14,11", "iPad Air 13-inch (M2)"),
        ("iPad15,3", "iPad Air 11-inch (M3)"),
        ("iPad15,4", "iPad Air 11-inch (M3)"),
        ("iPad15,5", "iPad Air 13-inch (M3)"),
        ("iPad15,6", "iPad Air 13-inch (M3)"),
        ("iPad15,7", "iPad (A16)"),
        ("iPad15,8", "iPad (A16)"),
        ("iPad16,1", "iPad mini (A17 Pro)"),
        ("iPad16,2", "iPad mini (A17 Pro)"),
        ("iPad16,3", "iPad Pro 11-inch (M4)"),
        ("iPad16,4", "iPad Pro 11-inch (M4)"),
        ("iPad16,5", "iPad Pro 13-inch (M4)"),
        ("iPad16,6", "iPad Pro 13-inch (M4)"),
    ];
    NAMES
        .iter()
        .find(|(k, _)| *k == product)
        .map(|(_, v)| (*v).to_owned())
        .unwrap_or_else(|| product.to_owned())
}

fn major(version: &str) -> u32 {
    version
        .split('.')
        .next()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

/// iOS 17.4 起手机经 USB 提供 CoreDevice 通道。
pub fn supported(version: &str) -> bool {
    let mut parts = version.split('.').map(|v| v.parse::<u32>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= (17, 4)
}

/// Windows 端支持 iOS 15.0 及以上（17.4+ 走 CoreDevice；15.0–17.3 走 usbmuxd + testmanagerd + XwX Phone）。
pub fn any_supported(version: &str) -> bool {
    supported(version) || crate::ios_legacy::supported(version)
}

/// iOS 27 起手机提供视频画面流，更早的系统只能截图。
pub fn has_video(version: &str) -> bool {
    major(version) >= 27
}

/// 已确认可以直接控制的手机，60 秒内不再重新检查开发者服务。
static READY: LazyLock<StdMutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);

async fn text(lockdown: &mut LockdownClient, key: &str) -> String {
    lockdown
        .get_value(Some(key), None)
        .await
        .ok()
        .and_then(|v| v.as_string().map(str::to_owned))
        .unwrap_or_default()
}

/// 一台手机的列表行和准备步骤。步骤与 Mac 版一致，空字符串表示可以使用。
async fn inspect(dev: &UsbmuxdDevice) -> Value {
    let usb = dev.connection_type == Connection::Usb;
    let mut row = json!({
        "id": dev.udid, "platform": "ios", "name": "Apple 设备", "model": "", "os": "",
        "connection": if usb { "usb" } else { "wifi" }, "state": "needs_setup", "setup": "",
        "detail": "", "line": "", "status": "", "companion": false,
    });
    let step = |mut row: Value, setup: &str, detail: String| {
        row["setup"] = json!(setup);
        row["detail"] = json!(detail);
        row
    };
    let provider = provider(dev);
    let mut lockdown = match LockdownClient::connect(&provider).await {
        Ok(l) => l,
        Err(e) => {
            row["state"] = json!("offline");
            row["detail"] = json!(format!("手机没有响应：{e}"));
            return row;
        }
    };
    let trust = if usb { "usb_trust" } else { "trust" };
    let Ok(pairing) = provider.get_pairing_file().await else {
        return step(row, trust, String::new());
    };
    match lockdown.start_session(&pairing).await {
        Ok(_) => {}
        Err(IdeviceError::PasswordProtected) => return step(row, "unlock", String::new()),
        Err(e) => return step(row, trust, e.to_string()),
    }
    let name = text(&mut lockdown, "DeviceName").await;
    let product = text(&mut lockdown, "ProductType").await;
    let os = text(&mut lockdown, "ProductVersion").await;
    row["name"] = json!(if name.is_empty() {
        "Apple 设备".to_owned()
    } else {
        name
    });
    row["model"] = json!(model_name(&product));
    row["os"] = json!(os);
    if crate::ios_legacy::supported(&os) {
        if crate::ios_legacy::needs_developer_mode(&os) {
            if let Ok(mut amfi) = AmfiClient::connect(&provider).await {
                if let Ok(false) = amfi.get_developer_mode_status().await {
                    if usb {
                        let _ = amfi.reveal_developer_mode_option_in_ui().await;
                    }
                    return step(row, "developer_mode", String::new());
                }
            }
        }
        if !crate::ios_legacy::is_ddi_mounted(&provider, &os).await {
            return step(row, "no_disk_image", String::new());
        }
        let helper =
            match crate::ios_legacy::find_installed_helper_for(&provider, Some(&dev.udid)).await {
                Ok(found) => found,
                Err(e) => return step(row, "unknown", e),
            };
        let mut helper_state =
            crate::ios_legacy::helper_step(helper.as_ref().map(|(_, v)| v.as_str()));
        if helper_state == "update_helper"
            && helper
                .as_ref()
                .is_some_and(|(id, _)| crate::ios_legacy::is_custom_helper_bundle(id))
        {
            helper_state = "ready";
        }
        if helper_state != "ready" {
            return step(row, helper_state, String::new());
        }
        row["state"] = json!("online");
        return row;
    }
    if !supported(&os) {
        return step(
            row,
            "update",
            format!("Windows 支持 iOS 15.0 及以上，这台设备是 iOS {os}。"),
        );
    }
    if let Ok(mut amfi) = AmfiClient::connect(&provider).await {
        if let Ok(false) = amfi.get_developer_mode_status().await {
            if usb {
                let _ = amfi.reveal_developer_mode_option_in_ui().await;
            }
            return step(row, "developer_mode", String::new());
        }
    }
    let fresh = READY
        .lock()
        .unwrap()
        .get(&dev.udid)
        .is_some_and(|t| t.elapsed() < Duration::from_secs(60));
    if !fresh {
        match Tunnel::usb(dev).await {
            Ok(t) if t.hs.services.contains_key(DISPLAY_SERVICE) => {
                READY
                    .lock()
                    .unwrap()
                    .insert(dev.udid.clone(), Instant::now());
            }
            Ok(_) => return step(row, "no_disk_image", String::new()),
            Err(e) => return step(row, "unknown", e),
        }
    }
    if usb {
        if let Some(mut saved) = Saved::load(&dev.udid) {
            saved.touch(&dev.udid);
        }
    }
    row["state"] = json!("online");
    row
}

pub async fn phones() -> R<Vec<Value>> {
    let mut rows = Vec::new();
    for dev in listed().await? {
        rows.push(inspect(&dev).await);
    }
    for (udid, saved) in remembered() {
        if !rows.iter().any(|r| r["id"] == udid.as_str()) {
            let online = match saved.ip {
                Some(ip) if !saved.is_expired() => reachable(ip).await,
                _ => false,
            };
            rows.push(saved.row(&udid, online));
        }
    }
    Ok(rows)
}

pub async fn setup(udid: &str) -> R<Value> {
    if let Some(dev) = listed().await?.into_iter().find(|d| d.udid == udid) {
        return Ok(inspect(&dev).await);
    }
    let saved = Saved::load(udid).ok_or(NOT_FOUND)?;
    let mut row = saved.row(udid, true);
    if !Tunnel::wifi(udid)
        .await?
        .hs
        .services
        .contains_key(DISPLAY_SERVICE)
    {
        row["state"] = json!("needs_setup");
        row["setup"] = json!("no_disk_image");
    }
    Ok(row)
}

/// 插线时准备无线续接：打开手机的无线连接，完成 RemotePairing 配对，记下手机的 Wi-Fi 地址。
pub async fn enable_wireless(udid: &str) -> R<()> {
    let dev = device(udid).await?;
    let provider = provider(&dev);
    let pairing = provider.get_pairing_file().await.map_err(err)?;
    let mut lockdown = LockdownClient::connect(&provider).await.map_err(err)?;
    lockdown.start_session(&pairing).await.map_err(err)?;
    let domain = Some("com.apple.mobile.wireless_lockdown");
    let key = "EnableWifiConnections";
    if lockdown
        .get_value(Some(key), domain)
        .await
        .ok()
        .and_then(|v| v.as_boolean())
        != Some(true)
    {
        lockdown
            .set_value(key, plist::Value::Boolean(true), domain)
            .await
            .map_err(err)?;
        if lockdown
            .get_value(Some(key), domain)
            .await
            .map_err(err)?
            .as_boolean()
            != Some(true)
        {
            return Err("手机未启用无线连接，请解锁后重试。".into());
        }
    }
    let os = text(&mut lockdown, "ProductVersion").await;
    if !supported(&os) {
        return Ok(());
    }
    let saved = Saved {
        ip: None,
        name: text(&mut lockdown, "DeviceName").await,
        model: model_name(&text(&mut lockdown, "ProductType").await),
        os,
        last_used_at: now_unix_secs(),
        expired_at: 0,
    };
    // 已有配对文件时先核对，失效则重新配对。经 USB 配对不需要在手机上确认。
    let rp = wifi_file(udid, "rp")?;
    let mut file = RpPairingFile::read_from_file(&rp)
        .await
        .unwrap_or_else(|_| RpPairingFile::generate(LABEL));
    let service = RemotePairingLockdownService::connect(&provider)
        .await
        .map_err(|e| format!("无法准备无线连接：{e}"))?;
    service
        .into_client(LABEL)
        .map_err(err)?
        .connect(&mut file, || async { "000000".to_owned() })
        .await
        .map_err(|e| format!("无线配对失败，请解锁手机后重试：{e}"))?;
    std::fs::create_dir_all(wifi_dir()?).map_err(err)?;
    file.write_to_file(&rp).await.map_err(err)?;
    let known = Saved::load(udid).and_then(|s| s.ip);
    let ip = match known {
        Some(ip) if Tunnel::remote(udid, ip, &mut file).await.is_ok() => ip,
        _ => learn_ip(udid, &provider, &mut file).await?,
    };
    Saved {
        ip: Some(ip),
        last_used_at: now_unix_secs(),
        expired_at: 0,
        ..saved
    }
    .save(udid)
}

/// 请手机弹出「信任这台电脑」，用户确认后把配对记录交给 Apple 驱动保存。
pub async fn pair(udid: &str) -> R<()> {
    let dev = device(udid).await?;
    let buid = mux().await?.get_buid().await.map_err(err)?;
    let mut lockdown = LockdownClient::connect(&provider(&dev))
        .await
        .map_err(err)?;
    let host_id = uuid::Uuid::new_v4().to_string().to_uppercase();
    let mut record = match timeout(
        Duration::from_secs(60),
        lockdown.pair(host_id, buid, Some(LABEL)),
    )
    .await
    {
        Err(_) => return Err("等待手机确认超时，请解锁后在手机上轻点「信任」。".into()),
        Ok(Err(IdeviceError::UserDeniedPairing)) => {
            return Err("手机上选择了「不信任」。重新插拔数据线后再试。".into())
        }
        Ok(Err(IdeviceError::PasswordProtected)) => {
            return Err("请先解锁手机，再轻点「信任」。".into())
        }
        Ok(r) => r.map_err(err)?,
    };
    record.udid = Some(udid.to_owned());
    mux()
        .await?
        .save_pair_record(udid, record.serialize().map_err(err)?)
        .await
        .map_err(err)?;
    Ok(())
}

// ---------- 开发者磁盘映像 ----------

/// 第三方镜像，与 Pinky 相同：doronz88/DeveloperDiskImage 固定提交，每个文件核对大小和 SHA-256。
pub const MIRROR_NAME: &str = "github.com/doronz88/DeveloperDiskImage";
const MIRROR_BASE: &str = "https://raw.githubusercontent.com/doronz88/DeveloperDiskImage/e2aaeac89ca8fa56c2fa1f144d182994e07a525b/PersonalizedImages/";
const MIRROR_FILES: &[(&str, &str, u64, &str)] = &[
    (
        "Xcode_iOS_DDI_Cryptex/BuildManifest.plist",
        "BuildManifest.plist",
        804946,
        "27385d7582b03b36bb3104e22b520aee0c47d72fecb4e8ecfe12ef5d966c7012",
    ),
    (
        "Xcode_iOS_DDI_Cryptex/Image.dmg",
        "Image.dmg",
        15895040,
        "873097f695a8b9734e2abc54f795a8874d40ff6fd11208ecb01ef29534c7c176",
    ),
    (
        "Xcode_iOS_DDI_Cryptex/Image.dmg.cryptex_info",
        "Image.dmg.cryptex_info",
        430,
        "edf49aef55aacc063d4d7be05b713bb545ce2993b3f62bcc15eccd75e610ee6c",
    ),
    (
        "Xcode_iOS_DDI_Cryptex/Image.dmg.root_hash",
        "Image.dmg.root_hash",
        229,
        "3543fad2805b88119695c417e12679380b3b5a2742994bbcc839c8e2de5d7302",
    ),
    (
        "Xcode_iOS_DDI_Cryptex/Image.dmg.trustcache",
        "Image.dmg.trustcache",
        1895,
        "f7f21986074eee03a215aca16ecfc78d6bf183600d8a0d2fb691f9896782e6f0",
    ),
    (
        "Xcode_iOS_DDI_Personalized/Image.dmg",
        "022-22070-072.dmg",
        15733248,
        "05fd807da5e19f030fa4941f24800c965c6c77982ab572dd5d1ef778fb69f9ca",
    ),
    (
        "Xcode_iOS_DDI_Personalized/Image.dmg.trustcache",
        "Firmware/022-22070-072.dmg.trustcache",
        1895,
        "36af60889ff5a737874a26daeb8e1a0139ebfebec6ec2e4d8f6a3c1bf1dce35c",
    ),
];

pub fn mirror_size() -> u64 {
    MIRROR_FILES.iter().map(|f| f.2).sum()
}

/// 映像所在的 Restore 目录。
pub fn disk_image(root: &Path) -> PathBuf {
    root.join("ios-ddi").join("Restore")
}

pub fn has_disk_image(root: &Path) -> bool {
    disk_image(root).join("BuildManifest.plist").is_file()
}

/// 下载第三方镜像。全部文件核对通过后才替换旧映像。
pub async fn download_disk_image(root: &Path) -> R<()> {
    use sha2::Digest;
    let base = root.join("ios-ddi");
    let staging = base.join("download");
    let _ = std::fs::remove_dir_all(&staging);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(err)?;
    for (from, to, size, sha) in MIRROR_FILES {
        let bytes = client
            .get(format!("{MIRROR_BASE}{from}"))
            .header("User-Agent", LABEL)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| format!("下载 {from} 失败：{e}"))?
            .bytes()
            .await
            .map_err(|e| format!("下载 {from} 失败：{e}"))?;
        let hash = sha2::Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        if bytes.len() as u64 != *size || hash != *sha {
            return Err(format!("{from} 与固定版本不一致，已停止使用。"));
        }
        let path = staging.join(to);
        std::fs::create_dir_all(path.parent().unwrap()).map_err(err)?;
        std::fs::File::create(&path)
            .and_then(|mut f| f.write_all(&bytes))
            .map_err(err)?;
    }
    let final_dir = disk_image(root);
    let _ = std::fs::remove_dir_all(&final_dir);
    std::fs::rename(&staging, &final_dir).map_err(err)
}

/// 按设备系统版本自动准备并装载开发者磁盘映像：
/// iOS 15–16 下载并挂载对应版本的传统 DeveloperDiskImage.dmg；iOS 17+ 下载并挂载 Personalized/Cryptex 映像。
pub async fn ensure_and_mount_disk_image(udid: &str, root: &Path) -> R<()> {
    let os = {
        let dev = device(udid).await?;
        let p = provider(&dev);
        let mut lockdown = LockdownClient::connect(&p).await.map_err(err)?;
        if let Ok(pairing) = p.get_pairing_file().await {
            let _ = lockdown.start_session(&pairing).await;
        }
        text(&mut lockdown, "ProductVersion").await
    };
    if crate::ios_legacy::supported(&os) && !crate::ios_legacy::uses_personalized_ddi(&os) {
        let dir = if crate::ios_legacy::has_legacy_ddi(root, &os) {
            crate::ios_legacy::legacy_ddi_dir(root, &os)?
        } else {
            crate::ios_legacy::download_legacy_ddi(root, &os).await?
        };
        return crate::ios_legacy::mount_legacy_ddi(udid, &dir, &os).await;
    }
    if !has_disk_image(root) {
        download_disk_image(root).await?;
    }
    mount_disk_image(udid, root).await
}

/// 装载映像。签名请求经 Apple 服务器完成；cryptexd 的调用链很深，放在 64 MB 栈的线程上运行。
pub async fn mount_disk_image(udid: &str, root: &Path) -> R<()> {
    let os = {
        let dev = device(udid).await?;
        let p = provider(&dev);
        let mut lockdown = LockdownClient::connect(&p).await.map_err(err)?;
        if let Ok(pairing) = p.get_pairing_file().await {
            let _ = lockdown.start_session(&pairing).await;
        }
        text(&mut lockdown, "ProductVersion").await
    };
    if crate::ios_legacy::supported(&os) && !crate::ios_legacy::uses_personalized_ddi(&os) {
        let dir = crate::ios_legacy::legacy_ddi_dir(root, &os)?;
        return crate::ios_legacy::mount_legacy_ddi(udid, &dir, &os).await;
    }
    mount_image_folder(udid, &disk_image(root)).await
}

pub async fn mount_image_folder(udid: &str, folder: &Path) -> R<()> {
    let os = {
        let dev = device(udid).await?;
        let p = provider(&dev);
        let mut lockdown = LockdownClient::connect(&p).await.map_err(err)?;
        if let Ok(pairing) = p.get_pairing_file().await {
            let _ = lockdown.start_session(&pairing).await;
        }
        text(&mut lockdown, "ProductVersion").await
    };
    if crate::ios_legacy::supported(&os) && !crate::ios_legacy::uses_personalized_ddi(&os) {
        return crate::ios_legacy::mount_legacy_ddi(udid, folder, &os).await;
    }
    let dir = [folder.to_path_buf(), folder.join("Restore")]
        .into_iter()
        .find(|path| path.join("BuildManifest.plist").is_file())
        .ok_or("在所选文件夹和 Restore 子目录中均未找到 BuildManifest.plist。")?;
    let dir = dir.canonicalize().map_err(err)?;
    let read = move |path: &Path| -> R<Vec<u8>> {
        let file = dir
            .join(path)
            .canonicalize()
            .map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
        if !file.starts_with(&dir) {
            return Err(format!("映像文件不在所选文件夹中：{}", path.display()));
        }
        std::fs::read(file).map_err(err)
    };
    let manifest_bytes = read(Path::new("BuildManifest.plist"))?;
    let manifest: plist::Dictionary = plist::from_bytes(&manifest_bytes).map_err(err)?;
    // 清单里某个构建身份记录的文件路径。
    let path_of = |identity: &plist::Dictionary, key: &str| -> Option<String> {
        identity
            .get("Manifest")
            .and_then(plist::Value::as_dictionary)
            .and_then(|m| m.get(key))
            .and_then(plist::Value::as_dictionary)
            .and_then(|m| m.get("Info"))
            .and_then(plist::Value::as_dictionary)
            .and_then(|m| m.get("Path"))
            .and_then(plist::Value::as_string)
            .map(str::to_owned)
    };
    let payload = |identity: &plist::Dictionary, key: &str| -> R<Vec<u8>> {
        read(Path::new(
            &path_of(identity, key).ok_or_else(|| format!("映像清单缺少 {key} 的文件路径"))?,
        ))
    };
    // iOS 27 起装载 Cryptex 映像，更早的系统装载个性化映像。两种文件在同一份清单里。
    let image = if has_video(&os) {
        let identity = idevice::tss::select_cryptex_build_identity(&manifest).map_err(err)?;
        Image::Cryptex(Cryptex1Assets::from_parts(
            payload(identity, "Cryptex1,GenericDmg")?,
            payload(identity, "Cryptex1,GenericTrustCache")?,
            payload(identity, "Cryptex1,CryptexInfoPlist")?,
            payload(identity, "Cryptex1,GenericVolume")?,
            identity.clone(),
        ))
    } else {
        let identity = manifest
            .get("BuildIdentities")
            .and_then(plist::Value::as_array)
            .and_then(|all| {
                all.iter()
                    .filter_map(plist::Value::as_dictionary)
                    .find(|i| path_of(i, "PersonalizedDMG").is_some())
            })
            .ok_or("映像清单缺少个性化开发者磁盘映像。")?;
        Image::Personalized(
            payload(identity, "PersonalizedDMG")?,
            payload(identity, "LoadableTrustCache")?,
            manifest_bytes,
        )
    };
    let udid = udid.to_owned();
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let run = async {
                let dev = device(&udid).await?;
                match image {
                    Image::Cryptex(assets) => {
                        let t = Tunnel::usb(&dev).await?;
                        let (mut handle, mut hs) = (t.handle.clone(), t.hs.clone());
                        if installed_ddi(&mut handle, &mut hs)
                            .await
                            .map_err(err)?
                            .is_none()
                        {
                            install_ddi(&mut handle, &mut hs, &assets)
                                .await
                                .map_err(|e| format!("挂载开发者磁盘映像失败：{e}"))?;
                        }
                    }
                    Image::Personalized(dmg, trust_cache, manifest) => {
                        let p = provider(&dev);
                        let mut lockdown = LockdownClient::connect(&p).await.map_err(err)?;
                        lockdown
                            .start_session(&p.get_pairing_file().await.map_err(err)?)
                            .await
                            .map_err(err)?;
                        let ecid = lockdown
                            .get_value(Some("UniqueChipID"), None)
                            .await
                            .map_err(err)?
                            .as_unsigned_integer()
                            .ok_or("手机没有返回芯片编号")?;
                        let mut mounter = ImageMounter::connect(&p).await.map_err(err)?;
                        if mounter.lookup_image("Personalized").await.is_err() {
                            mounter
                                .mount_personalized(&p, dmg, trust_cache, &manifest, None, ecid)
                                .await
                                .map_err(|e| format!("挂载开发者磁盘映像失败：{e}"))?;
                        }
                    }
                }
                READY.lock().unwrap().remove(&udid);
                Ok(())
            };
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(err)
                .and_then(|rt| rt.block_on(run));
            let _ = tx.send(result);
        })
        .map_err(err)?;
    rx.await.map_err(err)?
}

enum Image {
    Cryptex(Cryptex1Assets),
    /// 映像、信任缓存和清单原文。
    Personalized(Vec<u8>, Vec<u8>, Vec<u8>),
}

// ---------- 画面 ----------

/// 一帧 H.264（Annex B）。关键帧前附带 SPS 和 PPS，解码器可以从任一关键帧开始。
pub struct Frame {
    pub key: bool,
    pub data: Vec<u8>,
}

struct Pb(Vec<u8>);
impl Pb {
    fn uv(&mut self, mut v: u64) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                self.0.push(b);
                break;
            }
            self.0.push(b | 0x80);
        }
    }
    fn varint(&mut self, f: u64, v: u64) {
        self.uv(f << 3);
        self.uv(v)
    }
    fn bytes(&mut self, f: u64, v: &[u8]) {
        self.uv(f << 3 | 2);
        self.uv(v.len() as u64);
        self.0.extend_from_slice(v)
    }
    fn padded(&mut self, f: u64, v: u64, width: usize) {
        self.uv(f << 3);
        let mut e = Pb(vec![]);
        e.uv(v);
        while e.0.len() < width {
            let l = e.0.len();
            e.0[l - 1] |= 0x80;
            e.0.push(0);
        }
        self.0.extend(e.0)
    }
}

/// 只提供 H.264 的协商请求（WebView2 不能解 HEVC）。字段布局沿用 Xcode 抓包，偏差会被手机拒绝。
fn offer() -> R<Vec<u8>> {
    let mut bank = Pb(vec![]);
    bank.varint(1, 123);
    for i in 0..4u64 {
        let mut e = Pb(vec![]);
        e.varint(1, 1);
        e.varint(2, 1 + i % 2);
        e.varint(3, 50115);
        e.varint(4, 0);
        bank.bytes(2, &e.0);
    }
    bank.bytes(3, b"FLS;SW:1;");
    bank.varint(4, 1);
    let mut session = [0u8; 4];
    getrandom::fill(&mut session).map_err(err)?;
    let mut vs = Pb(vec![]);
    vs.padded(1, u32::from_le_bytes(session) as u64, 5);
    vs.varint(2, 1); // 允许 RTCP 反馈，关键帧请求才会生效
    vs.bytes(3, &bank.0);
    vs.varint(7, 0);
    vs.varint(8, 63);
    vs.varint(10, 1);
    vs.varint(12, 1);
    let mut b = Pb(vec![]);
    b.varint(1, 1);
    b.varint(2, 1);
    b.bytes(5, &vs.0);
    b.bytes(6, b"Viceroy 1.7.0");
    b.varint(8, 0);
    for (k, bps, buf) in [
        (4074u64, 0u64, Some(16384u64)),
        (0, 75_000_000, Some(524288)),
        (0, 40_000_000, Some(12288)),
        (16, 4100, None),
        (0, 20_000_000, Some(98304)),
        (4, 6500, None),
        (0, 6_000_000, Some(131072)),
        (0, 100_000_000, Some(1048576)),
        (0, 60_000_000, Some(262144)),
        (1, 299, None),
    ] {
        let mut e = Pb(vec![]);
        e.varint(1, k);
        e.varint(2, bps);
        if let Some(x) = buf {
            e.varint(3, x)
        }
        b.bytes(9, &e.0);
    }
    b.varint(13, 17137042128614416384);
    b.varint(14, 2);
    b.varint(16, 0);
    b.varint(18, 1);
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(&b.0).map_err(err)?;
    let mut ep = Pb(vec![]);
    ep.varint(1, 0);
    ep.varint(2, 1);
    ep.bytes(3, b"Mac15,9");
    ep.bytes(4, b"2205.3.1");
    ep.bytes(5, b"25F80");
    let mut d = plist::Dictionary::new();
    d.insert(
        "avcMediaStreamOptionRemoteEndpointInfo".into(),
        plist::Value::Data(ep.0),
    );
    d.insert(
        "avcMediaStreamNegotiatorMode".into(),
        plist::Value::Integer(5.into()),
    );
    d.insert(
        "avcMediaStreamNegotiatorMediaBlob".into(),
        plist::Value::Data(z.finish().map_err(err)?),
    );
    d.insert(
        "avcMediaStreamOptionCallID".into(),
        plist::Value::String(uuid::Uuid::new_v4().to_string().to_uppercase()),
    );
    let mut out = vec![];
    plist::to_writer_binary(&mut out, &plist::Value::Dictionary(d)).map_err(err)?;
    Ok(out)
}

fn coded(kind: &str, v: XPCObject) -> XPCObject {
    let mut d = Dictionary::new();
    d.insert(kind.into(), v);
    XPCObject::Dictionary(d)
}

/// 显示服务在每个切片末尾附加的 14 字节尾巴，不属于码流。
const TRAILER: [u8; 14] = [
    0x04, 0xf0, 0x0a, 0xc0, 0x00, 0x00, 0x03, 0x00, 0x00, 0x04, 0xec, 0x0a, 0xb0, 0x03,
];

fn strip(mut nal: Vec<u8>) -> Vec<u8> {
    if nal.len() > TRAILER.len() && nal.ends_with(&TRAILER) {
        nal.truncate(nal.len() - TRAILER.len());
    }
    nal
}

// iOS 27 sends an avc1 sample description before an IDR. Its avcC box
// contains length-prefixed SPS/PPS. The description itself is not a NAL.
fn avc_parameters(payload: &[u8]) -> Option<Vec<Vec<u8>>> {
    let size = u32::from_be_bytes(payload.get(4..8)?.try_into().ok()?) as usize;
    let sample = payload.get(4..4usize.checked_add(size)?)?;
    let mut boxes = sample.get(86..)?;
    while boxes.len() >= 8 {
        let length = u32::from_be_bytes(boxes[..4].try_into().ok()?) as usize;
        let data = boxes.get(8..length)?;
        if &boxes[4..8] == b"avcC" {
            if data.first() != Some(&1) {
                return None;
            }
            let mut rest = data.get(6..)?;
            let mut sets = Vec::new();
            let mut count = data[5] & 31;
            for kind in [7, 8] {
                if kind == 8 {
                    let (pps_count, tail) = rest.split_first()?;
                    count = *pps_count;
                    rest = tail;
                }
                if count == 0 {
                    return None;
                }
                for _ in 0..count {
                    let len = u16::from_be_bytes(rest.get(..2)?.try_into().ok()?) as usize;
                    let nal = rest.get(2..2 + len)?;
                    if nal.first()? & 31 != kind {
                        return None;
                    }
                    sets.push(nal.to_vec());
                    rest = &rest[2 + len..];
                }
            }
            return Some(sets);
        }
        boxes = &boxes[length..];
    }
    None
}

/// RFC 6184 解包：单 NAL、STAP-A 和 FU-A。
#[derive(Default)]
struct Depacketizer {
    fu: Vec<u8>,
    in_fu: bool,
}

impl Depacketizer {
    fn push(&mut self, p: &[u8], out: &mut Vec<Vec<u8>>) {
        let Some(&head) = p.first() else { return };
        if head & 0x80 != 0 {
            if p.get(8..12) == Some(b"avc1") {
                if let Some(sets) = avc_parameters(p) {
                    out.extend(sets);
                }
            }
            return;
        }
        match head & 0x1f {
            24 => {
                let mut i = 1;
                while i + 2 <= p.len() {
                    let n = u16::from_be_bytes([p[i], p[i + 1]]) as usize;
                    i += 2;
                    if n == 0 || i + n > p.len() {
                        break;
                    }
                    out.push(p[i..i + n].to_vec());
                    i += n;
                }
            }
            28 if p.len() >= 2 => {
                let h = p[1];
                if h & 0x80 != 0 {
                    self.fu = vec![(head & 0xe0) | (h & 0x1f)];
                    self.in_fu = true;
                } else if !self.in_fu {
                    return;
                }
                self.fu.extend_from_slice(&p[2..]);
                if h & 0x40 != 0 {
                    out.push(strip(std::mem::take(&mut self.fu)));
                    self.in_fu = false;
                }
            }
            _ => out.push(strip(p.to_vec())),
        }
    }
    fn reset(&mut self) {
        self.fu.clear();
        self.in_fu = false;
    }
}

fn annex_b(nals: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for n in nals {
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(n);
    }
    out
}

struct Shared {
    stopped: AtomicBool,
    want_key: AtomicBool,
    last_packet: AtomicU64,
    last_pli: StdMutex<Option<Instant>>,
    stats: StdMutex<(u32, u32, u32, u32)>, // 扩展序号、累计丢包、最近 SR、收到 SR 的时刻（毫秒）
    error: StdMutex<Option<String>>,
    started: Instant,
    host_ssrc: u32,
    device_ssrc: u32,
    port: u16,
}

impl Shared {
    fn ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }
    fn fail(&self, e: String) {
        self.error.lock().unwrap().get_or_insert(e);
        self.stopped.store(true, Ordering::SeqCst);
    }
    async fn pli(&self, udp: &UdpSocketHandle, every: Duration) {
        {
            let mut last = self.last_pli.lock().unwrap();
            if last.is_some_and(|t| t.elapsed() < every) {
                return;
            }
            *last = Some(Instant::now());
        }
        let _ = udp
            .send_to(self.port, build_pli(self.host_ssrc, self.device_ssrc))
            .await;
    }
}

/// 一台手机的画面和输入会话。触控、按键只在画面流开启时生效，所以两者共用一个会话。
pub struct Session {
    pub udid: String,
    controls: Controls,
    display: Mutex<DisplayServiceClient<Box2>>,
    frames: broadcast::Sender<Arc<Frame>>,
    shared: Arc<Shared>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

static SESSIONS: LazyLock<Mutex<HashMap<String, Arc<Session>>>> = LazyLock::new(Default::default);

/// 取得手机的会话，没有或已中断时重新开启画面流。
pub async fn session(udid: &str) -> R<Arc<Session>> {
    let mut all = SESSIONS.lock().await;
    if let Some(s) = all.get(udid) {
        if s.alive() {
            return Ok(s.clone());
        }
        s.stop().await;
    }
    let udid2 = udid.to_owned();
    let s = Arc::new(
        tokio::spawn(async move { Session::open(&udid2).await })
            .await
            .map_err(err)??,
    );
    all.insert(udid.to_owned(), s.clone());
    Ok(s)
}

/// 没有人再看画面时关闭会话，让手机结束「被远程观看」状态。
pub async fn release(udid: &str) {
    let mut all = SESSIONS.lock().await;
    if all
        .get(udid)
        .is_some_and(|s| s.frames.receiver_count() == 0)
    {
        if let Some(s) = all.remove(udid) {
            s.stop().await;
        }
    }
}

pub async fn close(udid: &str) {
    if let Some(s) = SESSIONS.lock().await.remove(udid) {
        s.stop().await;
    }
}

/// 关闭旧会话并重新连接。拔线后会改走 Wi-Fi。
pub async fn reopen(udid: &str) -> R<Arc<Session>> {
    close(udid).await;
    session(udid).await
}

fn video_params(tunnel: &Tunnel, udp_port: u16, display_id: Option<i64>) -> R<Dictionary> {
    let mut options = Dictionary::new();
    options.insert(
        "AVCMediaStreamNegotiatorAccessNetworkType".into(),
        coded("int", XPCObject::Int64(1)),
    );
    options.insert(
        "AVCMediaStreamNegotiatorTransportProtocolType".into(),
        coded("int", XPCObject::Int64(2)),
    );
    if let Some(id) = display_id {
        options.insert(
            "CoreDeviceVideoDisplayMode".into(),
            coded("string", XPCObject::String("DisplayByID".into())),
        );
        options.insert(
            "VideoStreamForDisplayID".into(),
            coded("int", XPCObject::Int64(id)),
        );
    }
    options.insert(
        "avcMediaStreamOptionClientSessionID".into(),
        coded("uuid", XPCObject::Uuid(uuid::Uuid::new_v4())),
    );
    let mut p = Dictionary::new();
    p.insert("clientSupportedFeatures".into(), XPCObject::UInt64(140));
    p.insert("direction".into(), XPCObject::String("output".into()));
    p.insert("negotiatorOffer".into(), XPCObject::Data(offer()?));
    p.insert("options".into(), XPCObject::Dictionary(options));
    p.insert(
        "receiverIP".into(),
        XPCObject::String(tunnel.handle.host_ip().to_string()),
    );
    p.insert("receiverPort".into(), XPCObject::UInt64(udp_port as u64));
    p.insert(
        "senderIP".into(),
        XPCObject::String(tunnel.handle.peer_ip().to_string()),
    );
    p.insert("timeout".into(), XPCObject::UInt64(10));
    p.insert("type".into(), XPCObject::String("video".into()));
    Ok(p)
}

impl Session {
    async fn open(udid: &str) -> R<Self> {
        let tunnel = Tunnel::open(udid).await?;
        let udp = Arc::new(tunnel.handle.bind_udp(0).await.map_err(err)?);
        let mut display: DisplayServiceClient<Box2> = tunnel.connect().await?;
        // 默认不固定 DisplayID，由系统按当前活跃主屏（videoPrimaryDisplay）推流，
        // 避免折叠屏展开内屏时固定采集已熄灭的外屏（displayId=1）导致无画面。
        let primary_params = video_params(&tunnel, udp.local_port(), None)?;
        let answer = match timeout(
            Duration::from_secs(15),
            display.start_media_stream(primary_params),
        )
        .await
        {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => {
                display = tunnel.connect().await?;
                let id = tunnel.active_display().await.map(|d| d.id).unwrap_or(1);
                let fallback_params = video_params(&tunnel, udp.local_port(), Some(id))?;
                timeout(
                    Duration::from_secs(15),
                    display.start_media_stream(fallback_params),
                )
                .await
                .map_err(|_| "手机没有回应画面请求。".to_owned())?
                .map_err(|e| format!("手机拒绝了画面请求：{e}"))?
            }
            Err(_) => return Err("手机没有回应画面请求。".to_owned()),
        };
        let cfg = answer
            .as_dictionary()
            .and_then(|d| {
                d.get("connection")?
                    .as_dictionary()?
                    .get("streamConfig")?
                    .as_dictionary()
            })
            .cloned()
            .unwrap_or_default();
        let num = |k: &str| cfg.get(k).and_then(|v| v.as_signed_integer()).unwrap_or(0);
        let shared = Arc::new(Shared {
            stopped: AtomicBool::new(false),
            want_key: AtomicBool::new(true),
            last_packet: AtomicU64::new(0),
            last_pli: StdMutex::new(None),
            stats: StdMutex::new((0, 0, 0, 0)),
            error: StdMutex::new(None),
            started: Instant::now(),
            host_ssrc: num("RemoteSSRC") as u32,
            device_ssrc: num("LocalSSRC") as u32,
            port: num("SourcePort") as u16,
        });
        let (frames, _) = broadcast::channel(120);
        let tasks = vec![
            tokio::spawn(receive(udp.clone(), shared.clone(), frames.clone())),
            tokio::spawn(feedback(udp, shared.clone())),
        ];
        Ok(Self {
            udid: udid.to_owned(),
            controls: Controls {
                udid: udid.to_owned(),
                tunnel,
                hid: Mutex::new(None),
            },
            display: Mutex::new(display),
            frames,
            shared,
            tasks,
        })
    }

    pub fn alive(&self) -> bool {
        !self.shared.stopped.load(Ordering::SeqCst)
    }

    pub fn error(&self) -> Option<String> {
        self.shared.error.lock().unwrap().clone()
    }

    /// 订阅画面，从下一个关键帧开始。
    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Frame>> {
        self.request_key_frame();
        self.frames.subscribe()
    }

    pub fn request_key_frame(&self) {
        self.shared.want_key.store(true, Ordering::SeqCst);
    }

    async fn stop(&self) {
        self.shared.stopped.store(true, Ordering::SeqCst);
        for t in &self.tasks {
            t.abort();
        }
        let _ = timeout(Duration::from_secs(3), async {
            self.display.lock().await.stop_media_stream().await
        })
        .await;
    }
}

impl std::ops::Deref for Session {
    type Target = Controls;
    fn deref(&self) -> &Controls {
        &self.controls
    }
}

struct HidState {
    client: UniversalHidServiceClient<Box2>,
    touchscreens: Vec<(u64, Option<String>)>,
}

/// 手机的控制通道：触控、按键、截图和应用。iOS 27 不需要画面流也接受这些操作。
pub struct Controls {
    udid: String,
    tunnel: Tunnel,
    hid: Mutex<Option<HidState>>,
}
impl Controls {
    pub async fn open(device_id: &str) -> R<Self> {
        let tunnel = Tunnel::open(device_id).await?;
        Ok(Self {
            udid: device_id.to_owned(),
            tunnel,
            hid: Mutex::new(None),
        })
    }

    /// 通道走 USB，但数据线已经拔掉。
    pub async fn unplugged(&self) -> bool {
        self.tunnel.control.is_none()
            && listed()
                .await
                .is_ok_and(|all| !all.iter().any(|d| d.udid == self.udid))
    }

    async fn with_hid<T>(
        &self,
        f: impl AsyncFnOnce(&mut UniversalHidServiceClient<Box2>, u64) -> Result<T, IdeviceError>,
    ) -> R<T> {
        let mut guard = self.hid.lock().await;
        if guard.is_none() {
            let mut client: UniversalHidServiceClient<Box2> = self.tunnel.connect().await?;
            let touchscreens = client
                .list_connected_services()
                .await
                .map(|surfaces| extract_touchscreens(&surfaces))
                .unwrap_or_default();
            *guard = Some(HidState {
                client,
                touchscreens,
            });
        }
        let state = guard.as_mut().unwrap();
        let active_uid = if state.touchscreens.len() > 1 {
            self.tunnel.active_display().await.and_then(|d| d.unique_id)
        } else {
            None
        };
        let surface = pick_touchscreen_service(&state.touchscreens, active_uid.as_deref());
        let result = f(&mut state.client, surface).await;
        if result.is_err() {
            *guard = None;
        }
        result.map_err(err)
    }

    pub async fn touch(&self, points: &[(f64, f64)], down: bool) -> R<()> {
        let contacts: Vec<_> = points
            .iter()
            .enumerate()
            .map(|(i, &(x, y))| TouchscreenContact {
                identity: i as u8 + 1,
                touching: down,
                x: unit(x),
                y: unit(y),
            })
            .collect();
        self.with_hid(async |h, surface| {
            let report = build_multitouch_report(&contacts, None)?;
            h.send_report(surface, report).await
        })
        .await
    }

    pub async fn tap(&self, x: f64, y: f64, hold: Duration) -> R<()> {
        let (x, y) = (unit(x), unit(y));
        self.with_hid(async |h, surface| {
            h.send_report(
                surface,
                build_touchscreen_report(TOUCHSCREEN_STATE_CONTACT, x, y, None),
            )
            .await?;
            tokio::time::sleep(hold).await;
            h.send_report(
                surface,
                build_touchscreen_report(TOUCHSCREEN_STATE_RELEASE, x, y, None),
            )
            .await
        })
        .await
    }

    /// 滑动；`hold` 大于零时先按住再移动，即长按拖动。
    pub async fn swipe(
        &self,
        from: (f64, f64),
        to: (f64, f64),
        duration: Duration,
        hold: Duration,
    ) -> R<()> {
        let steps = (duration.as_millis() / 16).clamp(8, 200) as u32;
        let pause = duration / steps;
        self.with_hid(async |h, surface| {
            h.send_report(
                surface,
                build_touchscreen_report(
                    TOUCHSCREEN_STATE_CONTACT,
                    unit(from.0),
                    unit(from.1),
                    None,
                ),
            )
            .await?;
            tokio::time::sleep(hold).await;
            for i in 1..=steps {
                let t = i as f64 / steps as f64;
                let (x, y) = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
                h.send_report(
                    surface,
                    build_touchscreen_report(TOUCHSCREEN_STATE_CONTACT, unit(x), unit(y), None),
                )
                .await?;
                tokio::time::sleep(pause).await;
            }
            h.send_report(
                surface,
                build_touchscreen_report(TOUCHSCREEN_STATE_RELEASE, unit(to.0), unit(to.1), None),
            )
            .await
        })
        .await
    }

    /// 双指缩放：两指以 (x, y) 为中心，间距从 `from` 变到 `to`（都是屏幕宽度的比例）。
    pub async fn pinch(&self, x: f64, y: f64, from: f64, to: f64, duration: Duration) -> R<()> {
        let steps = (duration.as_millis() / 16).clamp(8, 200) as u32;
        let pause = duration / steps;
        let frame = |gap: f64, touching: bool| {
            [
                TouchscreenContact {
                    identity: 1,
                    touching,
                    x: unit(x - gap / 2.0),
                    y: unit(y),
                },
                TouchscreenContact {
                    identity: 2,
                    touching,
                    x: unit(x + gap / 2.0),
                    y: unit(y),
                },
            ]
        };
        self.with_hid(async |h, surface| {
            for i in 0..=steps {
                let gap = from + (to - from) * i as f64 / steps as f64;
                let report = build_multitouch_report(&frame(gap, true), None)?;
                h.send_report(surface, report).await?;
                tokio::time::sleep(pause).await;
            }
            let report = build_multitouch_report(&frame(to, false), None)?;
            h.send_report(surface, report).await
        })
        .await
    }

    pub async fn home(&self) -> R<()> {
        let mut indigo: IndigoHidClient<Box2> = self.tunnel.connect().await?;
        indigo
            .send_button(0x0C, 0x40, ButtonState::Down)
            .await
            .map_err(err)?;
        tokio::time::sleep(Duration::from_millis(60)).await;
        indigo
            .send_button(0x0C, 0x40, ButtonState::Up)
            .await
            .map_err(err)
    }

    /// 按下一组键（HID 键盘用法码），随后移除虚拟键盘，手机才会重新显示屏幕键盘。
    pub async fn keys(&self, usages: &[u16]) -> R<()> {
        let usages: Vec<KeyboardUsage> = usages
            .iter()
            .map(|u| KeyboardUsage::new(*u).map_err(err))
            .collect::<R<_>>()?;
        let mut client: UniversalHidServiceClient<Box2> = self.tunnel.connect().await?;
        let mut kb = client.create_main_keyboard().await.map_err(err)?;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut result = Ok(());
        for u in &usages {
            result = result.and(client.main_keyboard_key_down(&mut kb, *u).await);
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
        for u in usages.iter().rev() {
            result = result.and(client.main_keyboard_key_up(&mut kb, *u).await);
        }
        let removed = client.remove_main_keyboard(&mut kb).await;
        result.and(removed).map_err(err)
    }

    /// 经剪贴板粘贴输入任意文字，完成后恢复原剪贴板。
    pub async fn type_text(&self, text: &str, submit: bool) -> R<()> {
        let mut pb: PasteboardServiceClient<Box2> = self.tunnel.connect().await?;
        let saved = pb.get("general").await.ok();
        pb.set_text(text, "general").await.map_err(err)?;
        let pasted = self.keys(&[0xE3, 0x19]).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let mut pb: PasteboardServiceClient<Box2> = self.tunnel.connect().await?;
        match saved.as_ref() {
            Some(s) if s.text().is_some() => pb
                .set_text(&s.text().unwrap(), "general")
                .await
                .map_err(err)?,
            Some(s) if s.image().is_some() => {
                let (uti, bytes) = s.image().unwrap();
                pb.set_image(&bytes, uti, "general").await.map_err(err)?
            }
            _ => pb.set_text("", "general").await.map_err(err)?,
        }
        pasted?;
        if submit {
            self.keys(&[0x28]).await?;
        }
        Ok(())
    }

    pub async fn screenshot(&self) -> R<Vec<u8>> {
        let unique_id = self
            .tunnel
            .active_display()
            .await
            .filter(|d| d.multiple_integrated && !d.primary)
            .and_then(|d| d.unique_id);
        let mut c: ScreenCaptureServiceClient<Box2> = self.tunnel.connect().await?;
        match c
            .take_screenshot(unique_id.as_deref(), ImageFormat::Png)
            .await
        {
            Ok(bytes) => Ok(bytes),
            Err(_) if unique_id.is_some() => {
                c.take_screenshot(None, ImageFormat::Png).await.map_err(err)
            }
            Err(e) => Err(err(e)),
        }
    }

    /// 真机只接受 PNG 截图。给智能体的预览在电脑上缩小并编码。
    pub async fn preview(&self) -> R<Vec<u8>> {
        let png = self.screenshot().await?;
        tokio::task::spawn_blocking(move || {
            let image =
                image::load_from_memory_with_format(&png, image::ImageFormat::Png).map_err(err)?;
            let image = if image.width().max(image.height()) > 1440 {
                image.thumbnail(1440, 1440)
            } else {
                image
            };
            let rgb = image.to_rgb8();
            let mut bytes = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 85)
                .encode_image(&rgb)
                .map_err(err)?;
            Ok(bytes)
        })
        .await
        .map_err(err)?
    }

    /// 已安装的应用：包名和名称。`own` 为真时只列出自己开发的应用。
    pub async fn apps(&self, own: bool) -> R<Vec<(String, String)>> {
        use futures_util::TryStreamExt;
        let list: Vec<_> = timeout(Duration::from_secs(15), async {
            let mut c: AppServiceClient<Box2> = self.tunnel.connect().await?;
            c.stream_apps(false, true, false, false, !own)
                .try_collect()
                .await
                .map_err(err)
        })
        .await
        .map_err(|_| "读取手机应用列表超时，请解锁后重试。")??;
        Ok(list
            .into_iter()
            .filter(|a| !a.is_hidden && (!own || a.is_developer_app))
            .map(|a| (a.bundle_identifier, a.name))
            .collect())
    }

    pub async fn launch(&self, bundle: &str) -> R<()> {
        let mut c: AppServiceClient<Box2> = self.tunnel.connect().await?;
        c.launch_application(bundle, &[], false, false, None, None, None)
            .await
            .map(|_| ())
            .map_err(err)
    }

    pub async fn uninstall(&self, bundle: &str) -> R<()> {
        let mut c: AppServiceClient<Box2> = self.tunnel.connect().await?;
        c.uninstall_app(bundle).await.map_err(err)
    }
}

fn unit(v: f64) -> u16 {
    (v.clamp(0.0, 1.0) * 65535.0).round() as u16
}

async fn receive(
    udp: Arc<UdpSocketHandle>,
    st: Arc<Shared>,
    frames: broadcast::Sender<Arc<Frame>>,
) {
    let mut dep = Depacketizer::default();
    let (mut au, mut au_ts, mut bad) = (Vec::<Vec<u8>>::new(), None::<u32>, false);
    let (mut last_seq, mut cycles, mut config) = (None::<u16>, 0u32, Vec::<u8>::new());
    while !st.stopped.load(Ordering::SeqCst) {
        let dg = match udp.recv().await {
            Ok(d) => d,
            Err(e) => return st.fail(format!("画面连接中断：{e}")),
        };
        st.last_packet.store(st.ms(), Ordering::SeqCst);
        let b = &dg.data;
        if is_rtcp(b) {
            let mut rest = &b[..];
            while rest.len() >= 4 {
                let len = 4 * (u16::from_be_bytes([rest[2], rest[3]]) as usize + 1);
                if len > rest.len() {
                    break;
                }
                if rest[1] == 203 {
                    return st.fail("手机结束了画面。".into());
                }
                if rest[1] == 200 && len >= 16 {
                    let ntp = u32::from_be_bytes([rest[10], rest[11], rest[12], rest[13]]);
                    let mut s = st.stats.lock().unwrap();
                    s.2 = ntp;
                    s.3 = st.ms() as u32;
                }
                rest = &rest[len..];
            }
            continue;
        }
        let Some(p) = RtpPacket::parse(b) else {
            continue;
        };
        let mut gap = false;
        if let Some(last) = last_seq {
            let d = p.sequence_number.wrapping_sub(last);
            if d == 0 || (d >= 0x8000 && last.wrapping_sub(p.sequence_number) <= 100) {
                continue; // 重复或迟到的包
            }
            if d != 1 {
                gap = true;
                if d < 0x8000 {
                    st.stats.lock().unwrap().1 += d as u32 - 1;
                }
            }
            if p.sequence_number < last && d < 0x8000 {
                cycles += 1 << 16;
            }
        }
        last_seq = Some(p.sequence_number);
        st.stats.lock().unwrap().0 = cycles | p.sequence_number as u32;
        if au_ts.is_some_and(|t| t != p.timestamp) {
            finish(&mut au, &mut bad, &mut config, &st, &udp, &frames).await;
        }
        if gap {
            bad = true;
            dep.reset();
        }
        au_ts = Some(p.timestamp);
        dep.push(p.payload, &mut au);
        if p.marker {
            finish(&mut au, &mut bad, &mut config, &st, &udp, &frames).await;
            au_ts = None;
            let _ = udp
                .send_to(st.port, build_frame_ack(st.host_ssrc, p.timestamp))
                .await;
        }
    }
}

async fn finish(
    au: &mut Vec<Vec<u8>>,
    bad: &mut bool,
    config: &mut Vec<u8>,
    st: &Shared,
    udp: &UdpSocketHandle,
    frames: &broadcast::Sender<Arc<Frame>>,
) {
    let nals = std::mem::take(au);
    if nals.is_empty() {
        return;
    }
    if std::mem::take(bad) {
        st.want_key.store(true, Ordering::SeqCst);
        return st.pli(udp, Duration::from_millis(500)).await;
    }
    let kind = |n: &Vec<u8>| n.first().map(|b| b & 0x1f).unwrap_or(0);
    let cfg: Vec<_> = nals
        .iter()
        .filter(|n| matches!(kind(n), 7 | 8))
        .cloned()
        .collect();
    if !cfg.is_empty() {
        *config = annex_b(&cfg);
    }
    let key = nals.iter().any(|n| kind(n) == 5) && !config.is_empty();
    let body: Vec<_> = nals
        .into_iter()
        .filter(|n| !matches!(kind(n), 7 | 8))
        .collect();
    if body.is_empty() {
        return;
    }
    if key {
        st.want_key.store(false, Ordering::SeqCst);
    }
    let mut data = if key { config.clone() } else { Vec::new() };
    data.extend(annex_b(&body));
    let _ = frames.send(Arc::new(Frame { key, data }));
}

/// 每秒发送接收报告（手机 10 秒收不到就会停止推流），有人等关键帧时每 600 毫秒请求一次，5 秒没有任何数据视为中断。
async fn feedback(udp: Arc<UdpSocketHandle>, st: Arc<Shared>) {
    let mut last_report = 0u64;
    while !st.stopped.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let now = st.ms();
        if now.saturating_sub(st.last_packet.load(Ordering::SeqCst)) > 5000 {
            return st.fail("手机画面 5 秒没有数据。".into());
        }
        if now - last_report >= 1000 {
            last_report = now;
            let (seq, lost, lsr, at) = *st.stats.lock().unwrap();
            let dlsr = if lsr == 0 {
                0
            } else {
                ((now as u32).wrapping_sub(at) as u64 * 65536 / 1000) as u32
            };
            let block = ReportBlock {
                source_ssrc: st.device_ssrc,
                cumulative_lost: lost,
                highest_seq: seq,
                lsr,
                dlsr,
                ..Default::default()
            };
            let _ = udp
                .send_to(st.port, build_liveness(st.host_ssrc, "", &[block]))
                .await;
        }
        if st.want_key.load(Ordering::SeqCst) {
            st.pli(&udp, Duration::from_millis(600)).await;
        }
    }
}

pub fn run_mcp(device: String) -> R<()> {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(16 << 20)
                .build()
                .map_err(err)?
                .block_on(crate::mcp::serve("ios", &device))
                .map_err(err)
        })
        .map_err(err)?
        .join()
        .map_err(|_| "iPhone 调试线程异常退出".to_owned())?
}

pub async fn unpair(udid: &str) -> R<()> {
    let _ = crate::ios_legacy::stop_wda(udid).await;
    for ext in ["json", "rp"] {
        match std::fs::remove_file(wifi_file(udid, ext)?) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("删除无线连接记录失败：{e}"))
            }
            _ => {}
        }
    }
    let Some(dev) = listed().await?.into_iter().find(|d| d.udid == udid) else {
        return Ok(());
    };
    let provider = provider(&dev);
    let record = provider.get_pairing_file().await.map_err(err)?;
    let mut client = LockdownClient::connect(&provider).await.map_err(err)?;
    client.start_session(&record).await.map_err(err)?;
    client.unpair(record.host_id).await.map_err(err)?;
    mux().await?.delete_pair_record(udid).await.map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_supports_ios_17_4_and_later() {
        assert!(!supported("17.3.1"));
        assert!(supported("17.4"));
        assert!(supported("18.6.2"));
        assert!(!any_supported("14.8.1"));
        assert!(any_supported("15.0"));
        assert!(any_supported("15.4.1"));
        assert!(any_supported("16.7.10"));
        assert!(any_supported("17.3.1"));
        assert!(any_supported("17.4"));
        assert!(!has_video("26.0.1"));
        assert!(has_video("27.2.1"));
        assert!(!supported(""));
        assert!(!any_supported(""));
    }

    #[test]
    fn wifi_address_comes_from_outgoing_ipv4_packets() {
        let mut data = vec![0; 34];
        data[12..14].copy_from_slice(&[8, 0]);
        data[14] = 0x45;
        data[26..30].copy_from_slice(&[10, 8, 2, 119]);
        let packet = |name: &str, io| DevicePacket {
            header_length: 0,
            header_version: 0,
            packet_length: 0,
            interface_type: 0,
            unit: 0,
            io,
            protocol_family: 0,
            frame_pre_length: 14,
            frame_post_length: 0,
            interface_name: name.into(),
            pid: 0,
            comm: String::new(),
            svc: 0,
            epid: 0,
            ecomm: String::new(),
            seconds: 0,
            microseconds: 0,
            data: data.clone(),
        };
        assert_eq!(
            sender_ip(&packet("en0", 1)),
            Some(Ipv4Addr::new(10, 8, 2, 119))
        );
        assert_eq!(sender_ip(&packet("en0", 0)), None);
        assert_eq!(sender_ip(&packet("pdp_ip0", 1)), None);
    }

    #[test]
    fn avc_sample_description_supplies_parameter_sets() {
        let record = [1, 100, 0, 51, 255, 225, 0, 2, 0x67, 1, 1, 0, 2, 0x68, 2];
        let size = 86 + 8 + record.len();
        let mut packet = vec![0x92, 0, 0, 0];
        packet.extend((size as u32).to_be_bytes());
        packet.extend(b"avc1");
        packet.resize(4 + 86, 0);
        packet.extend(((8 + record.len()) as u32).to_be_bytes());
        packet.extend(b"avcC");
        packet.extend(record);
        let mut nals = Vec::new();
        Depacketizer::default().push(&packet, &mut nals);
        assert_eq!(nals, [vec![0x67, 1], vec![0x68, 2]]);
        packet.pop();
        assert!(avc_parameters(&packet).is_none());
    }

    #[test]
    fn active_display_prefers_lit_integrated_screen_on_dual_display_device() {
        let display =
            |id: i64, primary: bool, external: bool, uid: Option<&str>, backlight: &str| {
                let mut d = plist::Dictionary::new();
                d.insert("displayId".into(), plist::Value::Integer(id.into()));
                d.insert("primary".into(), plist::Value::Boolean(primary));
                d.insert("external".into(), plist::Value::Boolean(external));
                d.insert(
                    "backlightState".into(),
                    plist::Value::String(backlight.into()),
                );
                if let Some(uid) = uid {
                    d.insert("uniqueId".into(), plist::Value::String(uid.into()));
                }
                plist::Value::Dictionary(d)
            };
        let wrap = |list: Vec<plist::Value>| {
            let mut root = plist::Dictionary::new();
            root.insert("displays".into(), plist::Value::Array(list));
            plist::Value::Dictionary(root)
        };

        // 展开内屏时，外屏（displayId=1, primary=true）背光为 off，内屏（displayId=2）为 activeOn。
        let unfolded = wrap(vec![
            display(1, true, false, Some("987-654-321"), "off"),
            display(2, false, false, Some("123-456-789"), "activeOn"),
            display(3, false, true, None, "activeOn"),
        ]);
        assert_eq!(
            pick_active_display(&unfolded),
            Some(DisplayTarget {
                id: 2,
                primary: false,
                unique_id: Some("123-456-789".into()),
                multiple_integrated: true,
            })
        );

        // 合盖使用外屏时，回到 displayId=1。
        let folded = wrap(vec![
            display(1, true, false, Some("987-654-321"), "activeOn"),
            display(2, false, false, Some("123-456-789"), "off"),
        ]);
        assert_eq!(
            pick_active_display(&folded),
            Some(DisplayTarget {
                id: 1,
                primary: true,
                unique_id: Some("987-654-321".into()),
                multiple_integrated: true,
            })
        );

        // 两块屏均熄屏时回退到 primary。
        let asleep = wrap(vec![
            display(1, true, false, Some("987-654-321"), "off"),
            display(2, false, false, Some("123-456-789"), "off"),
        ]);
        assert_eq!(pick_active_display(&asleep).map(|d| d.id), Some(1));

        // 单屏设备标记 multiple_integrated=false。
        let single = wrap(vec![display(1, true, false, Some("111"), "activeOn")]);
        assert_eq!(
            pick_active_display(&single),
            Some(DisplayTarget {
                id: 1,
                primary: true,
                unique_id: Some("111".into()),
                multiple_integrated: false,
            })
        );
    }

    #[test]
    fn touchscreen_service_matches_active_display_unique_id() {
        let surfaces = vec![
            HidSurface {
                service_id: 257,
                product: Some("CoreDevice touchscreen(987-654-321)".into()),
                primary_usage: Some(4),
                primary_usage_page: Some(13),
            },
            HidSurface {
                service_id: 258,
                product: Some("CoreDevice touchscreen(123-456-789)".into()),
                primary_usage: Some(4),
                primary_usage_page: Some(13),
            },
            HidSurface {
                service_id: 512,
                product: Some("CoreDevice keyboard".into()),
                primary_usage: Some(0),
                primary_usage_page: Some(0),
            },
        ];
        let screens = extract_touchscreens(&surfaces);
        assert_eq!(
            screens,
            vec![
                (257, Some("987-654-321".into())),
                (258, Some("123-456-789".into())),
            ]
        );
        assert_eq!(pick_touchscreen_service(&screens, Some("123-456-789")), 258);
        assert_eq!(pick_touchscreen_service(&screens, Some("987-654-321")), 257);
        assert_eq!(pick_touchscreen_service(&screens, None), 257);

        let single = extract_touchscreens(&[HidSurface {
            service_id: 257,
            product: Some("CoreDevice touchscreen(nil)".into()),
            primary_usage: Some(4),
            primary_usage_page: Some(13),
        }]);
        assert_eq!(single, vec![(257, None)]);
        assert_eq!(pick_touchscreen_service(&single, Some("anything")), 257);
        assert_eq!(
            pick_touchscreen_service(&[], Some("123-456-789")),
            DIGITIZER_SURFACE_MAIN_TOUCHSCREEN
        );
    }

    #[test]
    fn model_name_maps_common_ipads() {
        assert_eq!(model_name("iPad16,3"), "iPad Pro 11-inch (M4)");
        assert_eq!(model_name("iPad16,5"), "iPad Pro 13-inch (M4)");
        assert_eq!(model_name("iPad14,1"), "iPad mini (6th generation)");
        assert_eq!(model_name("iPad99,9"), "iPad99,9");
    }

    #[test]
    fn wireless_record_expires_and_deletes_files_after_24_hours() {
        let dir = std::env::temp_dir().join(format!("xwx-ios-wifi-ttl-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let now = 1_800_000_000u64;
        let fresh = Saved {
            ip: Some("10.0.0.10".parse().unwrap()),
            name: "Fresh iPhone".into(),
            model: "iPhone 16".into(),
            os: "26.2".into(),
            last_used_at: now - 3600,
            expired_at: 0,
        };
        let stale = Saved {
            ip: Some("10.0.0.11".parse().unwrap()),
            name: "Stale iPhone".into(),
            model: "iPhone 16".into(),
            os: "26.2".into(),
            last_used_at: now - WIRELESS_PAIRING_TTL_SECS,
            expired_at: 0,
        };
        fresh.save_in(&dir, "fresh-udid").unwrap();
        std::fs::write(dir.join("fresh-udid.rp"), b"fresh-rp").unwrap();
        stale.save_in(&dir, "stale-udid").unwrap();
        std::fs::write(dir.join("stale-udid.rp"), b"stale-rp").unwrap();

        let kept = remembered_in(&dir, now);
        assert_eq!(kept.len(), 2);
        let fresh_row = kept
            .iter()
            .find(|(id, _)| id == "fresh-udid")
            .unwrap()
            .1
            .row("fresh-udid", true);
        assert_eq!(fresh_row["state"], "online");
        assert_eq!(
            fresh_row["wirelessExpiresAt"],
            now - 3600 + WIRELESS_PAIRING_TTL_SECS
        );

        let stale_saved = &kept.iter().find(|(id, _)| id == "stale-udid").unwrap().1;
        assert!(stale_saved.is_expired());
        assert!(stale_saved.ip.is_none(), "expired record must clear IP");
        assert!(
            !dir.join("stale-udid.rp").exists(),
            "expired rp certificate must be deleted immediately"
        );
        assert!(
            Saved::load_in(&dir, "stale-udid", now).is_none(),
            "expired record cannot open wireless tunnel"
        );
        let stale_row = stale_saved.row("stale-udid", false);
        assert_eq!(stale_row["state"], "expired");
        assert_eq!(stale_row["endpoint"], "");

        // 7 天后连无凭证提示也会自动清除。
        let after_week = remembered_in(&dir, now + EXPIRED_NOTICE_TTL_SECS);
        assert!(!after_week.iter().any(|(id, _)| id == "stale-udid"));
        assert!(!dir.join("stale-udid.json").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
