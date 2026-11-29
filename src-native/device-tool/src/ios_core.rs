//! Windows 上的 iPhone / iPad：经 Apple 驱动自带的 usbmuxd 和 CoreDevice 服务控制 iOS 27 真机，手机上不装应用。
//! 画面协商、RTP 回执和 HID 报文参考 Pinky（Apache-2.0，https://github.com/DIYgod/pinky）。
use idevice::{
    amfi::AmfiClient,
    core_device::{
        build_frame_ack, build_liveness, build_pli, is_rtcp, AppServiceClient, ButtonState,
        DisplayServiceClient, ImageFormat, IndigoHidClient, KeyboardUsage, PasteboardServiceClient,
        ReportBlock, RtpPacket, ScreenCaptureServiceClient, TouchscreenContact,
        UniversalHidServiceClient, TOUCHSCREEN_STATE_CONTACT, TOUCHSCREEN_STATE_RELEASE,
    },
    core_device_proxy::CoreDeviceProxy,
    cryptexd::{install_ddi, installed_ddi, Cryptex1Assets},
    lockdown::LockdownClient,
    provider::{IdeviceProvider, RsdProvider},
    rsd::RsdHandshake,
    tcp::handle::{AdapterHandle, UdpSocketHandle},
    usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdConnection, UsbmuxdDevice},
    xpc::{Dictionary, XPCObject},
    IdeviceError, IdeviceService, ReadWrite, RsdService,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, LazyLock, Mutex as StdMutex,
    },
    time::{Duration, Instant},
};
use tokio::{sync::broadcast, sync::Mutex, time::timeout};

pub type R<T> = std::result::Result<T, String>;
type Box2 = Box<dyn ReadWrite>;
const LABEL: &str = "XwX Deck";
const DISPLAY_SERVICE: &str = "com.apple.coredevice.displayservice";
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

/// usbmuxd 里的手机。同一台手机同时出现 USB 和网络连接时只保留 USB。
async fn listed() -> R<Vec<UsbmuxdDevice>> {
    let mut all = mux().await?.get_devices().await.map_err(err)?;
    all.sort_by_key(|d| d.connection_type != Connection::Usb);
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
        .ok_or_else(|| "没有找到这台设备，请插上数据线并解锁。".to_owned())
}

fn provider(dev: &UsbmuxdDevice) -> idevice::provider::UsbmuxdProvider {
    dev.to_provider(UsbmuxdAddr::default(), LABEL)
}

struct Tunnel {
    handle: AdapterHandle,
    hs: RsdHandshake,
}

impl Tunnel {
    async fn open(dev: &UsbmuxdDevice) -> R<Self> {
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
        Ok(Self { handle, hs })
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
    if major(&os) < 27 {
        return step(
            row,
            "update",
            format!("Windows 目前支持 iOS 27 及以上，这台设备是 iOS {os}。"),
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
        match Tunnel::open(dev).await {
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
    row["state"] = json!("online");
    row
}

pub async fn phones() -> R<Vec<Value>> {
    let mut rows = Vec::new();
    for dev in listed().await? {
        rows.push(inspect(&dev).await);
    }
    Ok(rows)
}

pub async fn setup(udid: &str) -> R<Value> {
    Ok(inspect(&device(udid).await?).await)
}

/// 已通过 USB 信任的设备可以用同一份配对记录接受无线连接。
pub async fn enable_wireless(udid: &str) -> R<()> {
    let dev = device(udid).await?;
    if dev.connection_type != Connection::Usb {
        return Err("首次启用无线连接需要 USB。".into());
    }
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
    Ok(())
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

/// 装载映像。签名请求经 Apple 服务器完成；cryptexd 的调用链很深，放在 64 MB 栈的线程上运行。
pub async fn mount_disk_image(udid: &str, root: &Path) -> R<()> {
    mount_image_folder(udid, &disk_image(root)).await
}

pub async fn mount_image_folder(udid: &str, folder: &Path) -> R<()> {
    let dir = [folder.to_path_buf(), folder.join("Restore")]
        .into_iter()
        .find(|path| path.join("BuildManifest.plist").is_file())
        .ok_or("在所选文件夹和 Restore 子目录中均未找到 BuildManifest.plist。")?;
    let dir = dir.canonicalize().map_err(err)?;
    let read = |path: &Path| -> R<Vec<u8>> {
        let file = dir
            .join(path)
            .canonicalize()
            .map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
        if !file.starts_with(&dir) {
            return Err(format!("映像文件不在所选文件夹中：{}", path.display()));
        }
        std::fs::read(file).map_err(err)
    };
    let manifest: plist::Dictionary =
        plist::from_bytes(&read(Path::new("BuildManifest.plist"))?).map_err(err)?;
    let identity = idevice::tss::select_cryptex_build_identity(&manifest).map_err(err)?;
    let payload = |key: &str| -> R<Vec<u8>> {
        let path = identity
            .get("Manifest")
            .and_then(plist::Value::as_dictionary)
            .and_then(|m| m.get(key))
            .and_then(plist::Value::as_dictionary)
            .and_then(|m| m.get("Info"))
            .and_then(plist::Value::as_dictionary)
            .and_then(|m| m.get("Path"))
            .and_then(plist::Value::as_string)
            .ok_or_else(|| format!("映像清单缺少 {key} 的文件路径"))?;
        read(Path::new(path))
    };
    let assets = Cryptex1Assets::from_parts(
        payload("Cryptex1,GenericDmg")?,
        payload("Cryptex1,GenericTrustCache")?,
        payload("Cryptex1,CryptexInfoPlist")?,
        payload("Cryptex1,GenericVolume")?,
        identity.clone(),
    );
    let udid = udid.to_owned();
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let run = async {
                let dev = device(&udid).await?;
                let t = Tunnel::open(&dev).await?;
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

impl Session {
    async fn open(udid: &str) -> R<Self> {
        let dev = device(udid).await?;
        let tunnel = Tunnel::open(&dev).await?;
        let udp = Arc::new(tunnel.handle.bind_udp(0).await.map_err(err)?);
        let mut display: DisplayServiceClient<Box2> = tunnel.connect().await?;
        let mut options = Dictionary::new();
        options.insert(
            "AVCMediaStreamNegotiatorAccessNetworkType".into(),
            coded("int", XPCObject::Int64(1)),
        );
        options.insert(
            "AVCMediaStreamNegotiatorTransportProtocolType".into(),
            coded("int", XPCObject::Int64(2)),
        );
        options.insert(
            "CoreDeviceVideoDisplayMode".into(),
            coded("string", XPCObject::String("DisplayByID".into())),
        );
        options.insert(
            "VideoStreamForDisplayID".into(),
            coded("int", XPCObject::Int64(1)),
        );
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
        p.insert(
            "receiverPort".into(),
            XPCObject::UInt64(udp.local_port() as u64),
        );
        p.insert(
            "senderIP".into(),
            XPCObject::String(tunnel.handle.peer_ip().to_string()),
        );
        p.insert("timeout".into(), XPCObject::UInt64(10));
        p.insert("type".into(), XPCObject::String("video".into()));
        let answer = timeout(Duration::from_secs(15), display.start_media_stream(p))
            .await
            .map_err(|_| "手机没有回应画面请求。".to_owned())?
            .map_err(|e| format!("手机拒绝了画面请求：{e}"))?;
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

pub struct Controls {
    tunnel: Tunnel,
    hid: Mutex<Option<UniversalHidServiceClient<Box2>>>,
}
impl Controls {
    pub async fn open(device_id: &str) -> R<Self> {
        let tunnel = Tunnel::open(&device(device_id).await?).await?;
        Ok(Self {
            tunnel,
            hid: Mutex::new(None),
        })
    }

    async fn with_hid<T>(
        &self,
        f: impl AsyncFnOnce(&mut UniversalHidServiceClient<Box2>) -> Result<T, IdeviceError>,
    ) -> R<T> {
        let mut guard = self.hid.lock().await;
        if guard.is_none() {
            *guard = Some(self.tunnel.connect().await?);
        }
        let result = f(guard.as_mut().unwrap()).await;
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
        self.with_hid(async |h| h.send_multitouch(&contacts, None).await)
            .await
    }

    pub async fn tap(&self, x: f64, y: f64, hold: Duration) -> R<()> {
        let (x, y) = (unit(x), unit(y));
        self.with_hid(async |h| {
            h.send_touchscreen(TOUCHSCREEN_STATE_CONTACT, x, y, None)
                .await?;
            tokio::time::sleep(hold).await;
            h.send_touchscreen(TOUCHSCREEN_STATE_RELEASE, x, y, None)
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
        self.with_hid(async |h| {
            h.send_touchscreen(TOUCHSCREEN_STATE_CONTACT, unit(from.0), unit(from.1), None)
                .await?;
            tokio::time::sleep(hold).await;
            for i in 1..=steps {
                let t = i as f64 / steps as f64;
                let (x, y) = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
                h.send_touchscreen(TOUCHSCREEN_STATE_CONTACT, unit(x), unit(y), None)
                    .await?;
                tokio::time::sleep(pause).await;
            }
            h.send_touchscreen(TOUCHSCREEN_STATE_RELEASE, unit(to.0), unit(to.1), None)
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
        self.with_hid(async |h| {
            for i in 0..=steps {
                let gap = from + (to - from) * i as f64 / steps as f64;
                h.send_multitouch(&frame(gap, true), None).await?;
                tokio::time::sleep(pause).await;
            }
            h.send_multitouch(&frame(to, false), None).await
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
        let mut c: ScreenCaptureServiceClient<Box2> = self.tunnel.connect().await?;
        c.take_screenshot(None, ImageFormat::Png).await.map_err(err)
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
    let key = nals.iter().any(|n| kind(n) == 5);
    let body: Vec<_> = nals
        .into_iter()
        .filter(|n| !matches!(kind(n), 7 | 8))
        .collect();
    if body.is_empty() {
        return;
    }
    if key && !config.is_empty() {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}

pub async fn unpair(udid: &str) -> R<()> {
    let dev = device(udid).await?;
    let provider = provider(&dev);
    let record = provider.get_pairing_file().await.map_err(err)?;
    let mut client = LockdownClient::connect(&provider).await.map_err(err)?;
    client.start_session(&record).await.map_err(err)?;
    client.unpair(record.host_id).await.map_err(err)?;
    mux().await?.delete_pair_record(udid).await.map_err(err)
}
