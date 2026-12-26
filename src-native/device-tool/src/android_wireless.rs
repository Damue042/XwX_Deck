use super::*;
use mdns_sd::{ServiceDaemon, ServiceEvent};
use qrcodegen::{QrCode, QrCodeEcc};
use std::net::{Ipv4Addr, SocketAddr};

const PAIR: &str = "_adb-tls-pairing._tcp";
const CONNECT: &str = "_adb-tls-connect._tcp";

#[derive(Clone)]
pub(crate) struct QrPairing {
    instance: String,
    password: String,
}

struct Discovery(Option<ServiceDaemon>);
impl Drop for Discovery {
    fn drop(&mut self) {
        if let Some(daemon) = &self.0 {
            let _ = daemon.shutdown();
        }
    }
}

impl Discovery {
    async fn endpoint(
        &self,
        adb: &Adb,
        kind: &str,
        name: Option<&str>,
        host: Option<&str>,
        limit: Duration,
    ) -> Result<String, String> {
        let suffix = format!(".{kind}.local.");
        let events = self.0.as_ref().and_then(|d| d.browse(&suffix[1..]).ok());
        let matches = |instance: &str, endpoint: &str| match name {
            Some(n) => n == instance,
            None => parse_endpoint(endpoint, "连接地址")
                .ok()
                .is_some_and(|(_, ip)| Some(ip.as_str()) == host),
        };
        let deadline = Instant::now() + limit;
        loop {
            if let Some(rx) = &events {
                while let Ok(event) = rx.try_recv() {
                    if let ServiceEvent::ServiceResolved(service) = event {
                        if let Some(instance) = service.get_fullname().strip_suffix(&suffix) {
                            for ip in service.get_addresses_v4() {
                                let endpoint =
                                    SocketAddr::from((ip, service.get_port())).to_string();
                                if matches(instance, &endpoint) {
                                    return Ok(endpoint);
                                }
                            }
                        }
                    }
                }
            }
            if kind == CONNECT {
                if let Some(guid) = name {
                    let serial = format!("{guid}.{CONNECT}");
                    let list = adb.list().await?;
                    if transports(&list).any(|row| row.serial == serial && row.status == "device") {
                        return Ok(serial);
                    }
                }
            }
            let output = match adb.run(None, &["mdns", "services"]).await {
                Ok(output) => output,
                Err(_) if events.is_some() => Vec::new(),
                Err(error) => return Err(error),
            };
            for line in String::from_utf8_lossy(&output).lines() {
                let fields: Vec<_> = line.split_whitespace().collect();
                if let [instance, service, address] = fields.as_slice() {
                    if service.trim_end_matches('.') == kind && matches(instance, address) {
                        return parse_endpoint(address, "设备地址").map(|v| v.0);
                    }
                }
            }
            if Instant::now() >= deadline {
                return Err(if kind == PAIR { "等待手机扫码超时。请在开发者选项的「无线调试」中扫码，并确认局域网允许设备发现。" } else { "配对已完成，未发现手机的连接端口。可在「无线调试」查看连接地址后直接连接。" }.into());
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
}

fn qr_image(instance: &str, password: &str) -> Result<image::GrayImage, String> {
    let payload = format!("WIFI:T:ADB;S:{instance};P:{password};;");
    let qr = QrCode::encode_text(&payload, QrCodeEcc::Medium).map_err(|e| e.to_string())?;
    let size = (qr.size() as u32 + 8) * 8;
    Ok(image::GrayImage::from_fn(size, size, |x, y| {
        image::Luma([if qr.get_module((x / 8) as i32 - 4, (y / 8) as i32 - 4) {
            0
        } else {
            255
        }])
    }))
}

fn png(image: &image::GrayImage) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    image::DynamicImage::ImageLuma8(image.clone())
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn wifi_ip(output: &str, interface: &str) -> Option<Ipv4Addr> {
    output.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        fields.next()?;
        let name = fields.next()?.split('@').next()?;
        if !(name == interface || name.starts_with("wlan") || name.starts_with("wifi")) {
            return None;
        }
        let ip = fields
            .skip_while(|&s| s != "inet")
            .nth(1)?
            .split('/')
            .next()?
            .parse::<Ipv4Addr>()
            .ok()?;
        (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
    })
}

impl Android {
    /// Issue a pairing QR and keep its password on this side. The picture is returned,
    /// not opened, so the guide can show it and the phone can be scanned in place.
    pub(crate) async fn qr_start(&self, root: &Path) -> Result<(String, Vec<u8>), String> {
        self.prepare(root).await?;
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).map_err(|e| e.to_string())?;
        let instance = format!("XwX-{}", hex(&random[..8]));
        let password = hex(&random[8..]);
        let png = png(&qr_image(&instance, &password)?)?;
        *self.pairing.lock().await = Some(QrPairing {
            instance: instance.clone(),
            password,
        });
        Ok((instance, png))
    }

    pub(crate) async fn qr_wait(
        &self,
        root: &Path,
        pairing: &str,
    ) -> Result<(String, Vec<Value>), String> {
        self.wait_qr(root, pairing, Duration::from_secs(120)).await
    }

    async fn wait_qr(
        &self,
        root: &Path,
        pairing: &str,
        limit: Duration,
    ) -> Result<(String, Vec<Value>), String> {
        let adb = self.prepare(root).await?;
        let pending = {
            let mut slot = self.pairing.lock().await;
            match slot.as_ref() {
                Some(current) if current.instance == pairing => slot.take(),
                _ => None,
            }
        };
        let Some(pending) = pending else {
            return Err("这个二维码已被使用或已过期，请重新生成后再扫。".into());
        };
        let discovery = Discovery(ServiceDaemon::new().ok());
        self.complete_qr(
            root,
            &adb,
            discovery,
            &pending.instance,
            &pending.password,
            limit,
        )
        .await
    }

    fn open_file_in_system_viewer(path: &Path) -> Result<(), String> {
        #[cfg(windows)]
        {
            std::process::Command::new("cmd")
                .args(["/C", "start", ""])
                .arg(path)
                .spawn()
                .map_err(|e| format!("无法打开图片：{e}"))?;
            Ok(())
        }
        #[cfg(target_os = "macos")]
        {
            std::process::Command::new("/usr/bin/open")
                .arg(path)
                .spawn()
                .map_err(|e| format!("无法打开图片：{e}"))?;
            Ok(())
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            std::process::Command::new("xdg-open")
                .arg(path)
                .spawn()
                .map_err(|e| format!("无法打开图片：{e}"))?;
            Ok(())
        }
    }

    /// The native command shows the QR in the system viewer and then waits for the scan.
    pub(crate) async fn pair_qr(&self, root: &Path) -> Result<(String, Vec<Value>), String> {
        let (pairing, png) = self.qr_start(root).await?;
        let file = tempfile::Builder::new()
            .prefix("XwX-Android-")
            .suffix(".png")
            .tempfile()
            .map_err(|e| e.to_string())?;
        std::fs::write(file.path(), &png).map_err(|e| e.to_string())?;
        Self::open_file_in_system_viewer(file.path())?;
        self.qr_wait(root, &pairing).await
    }

    async fn complete_qr(
        &self,
        root: &Path,
        adb: &Adb,
        discovery: Discovery,
        instance: &str,
        password: &str,
        limit: Duration,
    ) -> Result<(String, Vec<Value>), String> {
        let address = discovery
            .endpoint(adb, PAIR, Some(instance), None, limit)
            .await?;
        let (_, host) = parse_endpoint(&address, "配对地址")?;
        let guid = adb.pair_at(&address, password).await?;
        let endpoint = discovery
            .endpoint(
                adb,
                CONNECT,
                guid.as_deref(),
                Some(&host),
                Duration::from_secs(15),
            )
            .await?;
        if endpoint.ends_with(CONNECT) {
            let id = adb.wireless_id(&endpoint).await?;
            return Ok((format!("android:{id}"), self.devices(root, adb).await?));
        }
        self.connect_wireless(root, adb, &endpoint).await
    }

    pub(crate) async fn usb_to_wifi(
        &self,
        root: &Path,
        id: &str,
    ) -> Result<(String, Vec<Value>), String> {
        let adb = self.prepare(root).await?;
        let serial = id.strip_prefix("android:").unwrap_or(id);
        let list = adb.list().await?;
        if !transports(&list).any(|t| !t.wifi && t.serial == serial && t.status == "device") {
            return Err("请用 USB 连接所选 Android 手机，并在手机上允许 USB 调试。".into());
        }
        let iface = adb
            .property(serial, "wifi.interface")
            .await
            .unwrap_or_default();
        let ips = adb.shell(serial, "ip -o -4 addr show").await?;
        let ip = wifi_ip(&ips, &iface).ok_or("手机没有无线局域网 IPv4 地址，请先连接 Wi-Fi。")?;
        let endpoint = format!("{ip}:5555");
        adb.run(Some(serial), &["tcpip", "5555"]).await?;
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            match adb.connect_endpoint(&endpoint).await {
                Ok(()) => break,
                Err(error) if Instant::now() >= deadline => return Err(error),
                Err(_) => tokio::time::sleep(Duration::from_millis(400)).await,
            }
        }
        let connected = adb.wait_wireless_id(&endpoint).await?;
        if connected != serial {
            adb.disconnect_endpoint(&endpoint).await?;
            return Err("无线设备的序列号与所选 USB 手机不一致。".into());
        }
        let rows = self.devices(root, &adb).await?;
        Ok((format!("android:{serial}"), rows))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn pairing_and_usb_conversion_select_the_correct_phone_and_port() {
        let temp = tempfile::tempdir().unwrap();
        let executable = temp.path().join("adb");
        std::fs::write(&executable, r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
shift 2
case "$*" in
'mdns services') printf '%s\n' 'other _adb-tls-pairing._tcp 192.0.2.1:1000' 'XwX-test _adb-tls-pairing._tcp. 192.0.2.8:1234' 'adb-Test123-abc _adb-tls-connect._tcp. 192.0.2.8:4321';;
'pair 192.0.2.8:1234 test-password') echo 'Successfully paired to 192.0.2.8:1234 [guid=adb-Test123-abc]';;
'connect 192.0.2.8:4321'|'connect 192.0.2.8:5555') echo "$2" > endpoint; echo "connected to $2";;
'devices -l') echo 'Test123 device usb:1 model:Test'; if test -s endpoint; then echo "$(cat endpoint) device model:Test"; fi;;
'-s Test123 shell getprop wifi.interface') echo radio0;;
'-s Test123 shell ip -o -4 addr show') printf '%s\n' '1: lo inet 127.0.0.1/8' '2: rmnet0 inet 192.0.2.5/24' '3: radio0 inet 192.0.2.8/24';;
'-s Test123 tcpip 5555') echo tcpip > converted;;
*'shell getprop ro.serialno') echo Test123;;
*'shell getprop ro.product.marketname') echo Test;;
*'shell getprop ro.build.version.release') echo 10;;
*) exit 1;;
esac
"#).unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        let adb = Adb(executable);
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let android = Android::default();
                *android.install.lock().await = Some(adb.clone());
                let root = temp.path();
                let (id, rows) = android
                    .complete_qr(
                        root,
                        &adb,
                        Discovery(None),
                        "XwX-test",
                        "test-password",
                        Duration::from_secs(2),
                    )
                    .await
                    .unwrap();
                assert_eq!(id, "android:Test123");
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0]["endpoint"], "192.0.2.8:4321");
                assert!(android.usb_to_wifi(root, "missing").await.is_err());
                assert!(!root.join("converted").exists());
                let (id, rows) = android.usb_to_wifi(root, &id).await.unwrap();
                assert_eq!(id, "android:Test123");
                assert!(root.join("converted").exists());
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0]["endpoint"], "192.0.2.8:5555");
                assert_eq!(rows[0]["connection"], "usb");
            });
    }

    #[test]
    fn qr_pairing_returns_a_picture_once_and_rejects_stale_or_repeated_ids() {
        let temp = tempfile::tempdir().unwrap();
        let executable = temp.path().join("adb");
        std::fs::write(
            &executable,
            r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
shift 2
case "$*" in
'mdns services'|'devices -l') exit 0;;
*) exit 1;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let android = Android::default();
                *android.install.lock().await = Some(Adb(executable));
                let root = temp.path();
                let (pairing, image) = android.qr_start(root).await.unwrap();
                assert!(pairing.starts_with("XwX-"));
                assert_eq!(&image[..8], b"\x89PNG\r\n\x1a\n");
                assert!(android.qr_wait(root, "XwX-other").await.is_err());
                // 仍在等待的那一个二维码不会因为别的编号被拒绝而作废。
                let error = android
                    .wait_qr(root, &pairing, Duration::from_millis(30))
                    .await
                    .unwrap_err();
                assert!(error.contains("等待手机扫码超时"), "{error}");
                // 每一次生成只对应一次等待；超时后原编号不能再用。
                assert!(android.qr_wait(root, &pairing).await.is_err());
            });
    }
}
