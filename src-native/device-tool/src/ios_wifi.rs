//! Reach a previously USB-paired iPhone at a known IP when Bonjour does not cross the router.
use crate::ios_control::{self, Result, BUNDLE, CONTROL_PORT, IMAGE_PORT};
use idevice::{
    core_device::AppServiceClient, core_device_proxy::CoreDeviceProxy, provider::RsdProvider,
    rsd::RsdHandshake, tcp::handle::AdapterHandle, Idevice, RsdService,
};
use openssl::{
    pkey::PKey,
    ssl::{SslConnector, SslMethod, SslVerifyMode},
    x509::X509,
};
use plist::{Dictionary, Value};
use std::{
    fs, io::Cursor, net::IpAddr, os::unix::fs::DirBuilderExt, path::PathBuf, pin::Pin,
    process::Stdio, time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UnixListener, UnixStream},
    time::timeout,
};
use tokio_openssl::SslStream;

const PROXY: &str = "com.apple.internal.devicecompute.CoreDeviceProxy";
const WIRELESS_PAIRING_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const VERIFY: u16 = 1;
const LAUNCH: u16 = 2;
const CLOSE: u16 = 3;
const STOP: u16 = 4;

fn directory() -> Result<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("HOME").ok_or("无法确定设备目录")?)
        .join(".xwxdeck/ios-wifi");
    Ok(dir)
}

fn address_path(device: &str) -> Result<PathBuf> {
    crate::identifier(device).map_err(|e| e.to_string())?;
    Ok(directory()?.join(format!("{device}.ip")))
}

pub fn address(device: &str) -> Result<Option<IpAddr>> {
    let path = address_path(device)?;
    if let Ok(meta) = fs::metadata(&path) {
        if meta
            .modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= WIRELESS_PAIRING_TTL)
        {
            let _ = fs::remove_file(&path);
            return Ok(None);
        }
    }
    match fs::read_to_string(&path) {
        Ok(text) => Ok(Some(text.trim().parse()?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn socket_path(device: &str, ip: IpAddr) -> Result<PathBuf> {
    let hash = openssl::sha::sha256(format!("{device}/{ip}").as_bytes());
    Ok(directory()?.join(format!(
        "{:016x}.sock",
        u64::from_be_bytes(hash[..8].try_into()?)
    )))
}

async fn lockdown(
    stream: &mut (impl AsyncReadExt + AsyncWriteExt + Unpin),
    mut message: Dictionary,
) -> Result<Dictionary> {
    message.insert("Label".into(), "XwX Deck".into());
    let mut bytes = Vec::new();
    plist::to_writer_xml(&mut bytes, &message)?;
    stream.write_u32(bytes.len().try_into()?).await?;
    stream.write_all(&bytes).await?;
    let size = stream.read_u32().await?;
    if size > 1024 * 1024 {
        return Err("手机返回了无效的配对响应".into());
    }
    bytes.resize(size as usize, 0);
    stream.read_exact(&mut bytes).await?;
    let response: Dictionary = plist::from_reader(Cursor::new(bytes))?;
    if let Some(error) = response.get("Error").and_then(Value::as_string) {
        return Err(format!("iPhone 配对服务：{error}").into());
    }
    Ok(response)
}

struct Identity(SslConnector);

impl Identity {
    fn new(record: &Dictionary) -> Result<Self> {
        let cert = |key: &str| {
            record
                .get(key)
                .and_then(Value::as_data)
                .ok_or("设备配对记录缺少证书")
        };
        let mut tls = SslConnector::builder(SslMethod::tls_client())?;
        tls.set_certificate(X509::from_pem(cert("HostCertificate")?)?.as_ref())?;
        tls.set_private_key(PKey::private_key_from_pem(cert("HostPrivateKey")?)?.as_ref())?;
        let phone = X509::from_pem(cert("DeviceCertificate")?)?;
        let key = phone.public_key()?;
        // Apple supplies the peer key in the USB pair record, outside the public CA hierarchy.
        tls.set_verify_callback(SslVerifyMode::PEER, move |_, chain| {
            chain.error_depth() != 0
                || chain
                    .current_cert()
                    .and_then(|c| c.public_key().ok())
                    .is_some_and(|p| p.public_eq(&key))
        });
        Ok(Self(tls.build()))
    }
    async fn service(
        &self,
        session: &mut SslStream<TcpStream>,
        ip: IpAddr,
        name: &str,
    ) -> Result<SslStream<TcpStream>> {
        let reply = lockdown(
            session,
            [("Request", "StartService"), ("Service", name)]
                .into_iter()
                .collect(),
        )
        .await?;
        let port = reply
            .get("Port")
            .and_then(Value::as_unsigned_integer)
            .and_then(|v| u16::try_from(v).ok())
            .ok_or("手机未提供服务端口")?;
        if reply.get("EnableServiceSSL").and_then(Value::as_boolean) != Some(true) {
            return Err(format!("手机未提供已认证的服务：{name}").into());
        }
        self.connect(TcpStream::connect((ip, port)).await?).await
    }

    async fn connect(&self, tcp: TcpStream) -> Result<SslStream<TcpStream>> {
        let config = self
            .0
            .configure()?
            .verify_hostname(false)
            .use_server_name_indication(false);
        let mut stream = SslStream::new(config.into_ssl("iphone")?, tcp)?;
        Pin::new(&mut stream).connect().await?;
        Ok(stream)
    }
}

struct Tunnel {
    device: String,
    handle: AdapterHandle,
    rsd_port: u16,
    heartbeat: tokio::task::JoinHandle<()>,
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.heartbeat.abort();
    }
}

impl Tunnel {
    async fn open(device: &str, ip: IpAddr) -> Result<Self> {
        let record = ios_control::pair_record(device)?.ok_or("请先通过 USB 信任这台电脑")?;
        let identity = Identity::new(&record)?;
        let mut plain = timeout(Duration::from_secs(4), TcpStream::connect((ip, 62078)))
            .await
            .map_err(|_| {
                "连接已保存的 iPhone 无线地址超时。请检查手机的 Wi-Fi，或用 USB 刷新地址。"
            })??;
        let mut start: Dictionary = [("Request", "StartSession")].into_iter().collect();
        for key in ["HostID", "SystemBUID"] {
            start.insert(
                key.into(),
                record.get(key).ok_or("设备配对记录不完整")?.clone(),
            );
        }
        let reply = lockdown(&mut plain, start).await?;
        if reply.get("EnableSessionSSL").and_then(Value::as_boolean) != Some(true) {
            return Err("手机未开启已配对的无线 TLS 会话".into());
        }
        let mut session = identity.connect(plain).await?;
        let reply = lockdown(
            &mut session,
            [("Request", "GetValue"), ("Key", "UniqueDeviceID")]
                .into_iter()
                .collect(),
        )
        .await?;
        if !reply
            .get("Value")
            .and_then(Value::as_string)
            .is_some_and(|id| id.eq_ignore_ascii_case(device))
        {
            return Err("无线地址对应的手机与所选设备不一致".into());
        }
        let beat = identity
            .service(&mut session, ip, "com.apple.mobile.heartbeat")
            .await?;
        let mut beat =
            idevice::heartbeat::HeartbeatClient::new(Idevice::new(Box::new(beat), "XwX Deck"));
        let mut interval = beat.get_marco(8).await?;
        beat.send_polo().await?;
        let service = identity.service(&mut session, ip, PROXY).await?;
        let proxy = CoreDeviceProxy::new(Idevice::new(Box::new(service), "XwX Deck"))
            .await
            .map_err(|e| format!("无线隧道握手失败：{e:?}"))?;
        let rsd_port = proxy.tunnel_info().server_rsd_port;
        let handle = proxy.create_software_tunnel()?.to_async_handle();
        let heartbeat = tokio::spawn(async move {
            while let Ok(next) = beat.get_marco(interval.saturating_mul(3).max(10)).await {
                if beat.send_polo().await.is_err() {
                    break;
                }
                interval = next;
            }
        });
        Ok(Self {
            device: device.to_owned(),
            handle,
            rsd_port,
            heartbeat,
        })
    }

    async fn apps(&mut self) -> Result<AppServiceClient<Box<dyn idevice::ReadWrite>>> {
        let stream = self.handle.connect_to_service_port(self.rsd_port).await?;
        let mut rsd = RsdHandshake::new(stream).await?;
        Ok(AppServiceClient::connect_rsd(&mut self.handle, &mut rsd).await?)
    }

    async fn stop(&mut self) -> Result<()> {
        let mut apps = self.apps().await?;
        let procs = apps.list_processes().await?;
        let candidates: Vec<_> = procs
            .iter()
            .filter_map(|p| {
                let url = &p.executable_url.as_ref()?.relative;
                std::path::Path::new(url)
                    .file_name()
                    .is_some_and(|name| name == "WebDriverAgentRunner-Runner")
                    .then_some((p.pid, url))
            })
            .collect();
        if candidates.is_empty() {
            return Ok(());
        }
        use futures_util::TryStreamExt;
        let mut stream = std::pin::pin!(apps.stream_apps(false, true, false, false, false));
        let mut matched_paths = Vec::new();
        while let Some(app) = stream.try_next().await? {
            if ios_control::is_helper_bundle_for(Some(&self.device), &app.bundle_identifier) {
                matched_paths.push(app.path);
            }
        }
        if !matched_paths.is_empty() {
            let mut control = self.apps().await?;
            for (pid, exe) in candidates {
                if matched_paths
                    .iter()
                    .any(|path| ios_control::runner_in(path, exe))
                {
                    control.send_signal(pid, 15).await?;
                }
            }
        }
        Ok(())
    }

    async fn launch(&mut self) -> Result<()> {
        use futures_util::TryStreamExt;
        let mut installed = Vec::new();
        {
            let mut apps = self.apps().await?;
            let mut stream = std::pin::pin!(apps.stream_apps(false, true, false, false, false));
            while let Some(app) = stream.try_next().await? {
                if ios_control::is_helper_bundle_for(Some(&self.device), &app.bundle_identifier) {
                    installed.push(app.bundle_identifier);
                }
            }
        }
        let bundle = ios_control::select_helper_bundle_for(
            Some(&self.device),
            installed.iter().map(String::as_str),
        )
        .map(str::to_owned)
        .or_else(ios_control::configured_bundle)
        .or_else(|| ios_control::remembered_bundle(&self.device))
        .unwrap_or_else(|| BUNDLE.to_owned());
        let mut apps = self.apps().await?;
        let env = ios_control::runner_environment(&self.handle.peer_ip().to_string(), &bundle);
        let env: Dictionary = plist::from_value(&plist::to_value(&env)?)?;
        let options = [("ActivateSuspended", Value::Boolean(true))]
            .into_iter()
            .collect();
        apps.launch_application(&bundle, &[], true, false, Some(env), Some(options), None)
            .await?;
        Ok(())
    }
}

pub async fn verify(device: &str, ip: IpAddr) -> Result<()> {
    channel(device, ip, VERIFY).await?;
    Ok(())
}

pub async fn remember(device: &str, ip: IpAddr) -> Result<()> {
    let _update = crate::helper_usage::address_update(device).await?;
    verify(device, ip).await?;
    save_address(device, ip).await
}

pub(super) async fn save_address(device: &str, ip: IpAddr) -> Result<()> {
    use std::io::Write;
    let old = address(device)?;
    if old == Some(ip) {
        return Ok(());
    }
    let path = address_path(device)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory()?)?;
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    writeln!(temp, "{ip}")?;
    temp.persist(path)?;
    if let Some(old_ip) = old {
        close_at(device, old_ip).await?;
    }
    Ok(())
}

// Closing an idle or forgotten route must never start a new relay.
pub async fn close_existing(device: &str) -> Result<()> {
    let Some(ip) = address(device)? else {
        return Ok(());
    };
    close_at(device, ip).await
}

async fn close_at(device: &str, ip: IpAddr) -> Result<()> {
    let path = socket_path(device, ip)?;
    let mut stream = match UnixStream::connect(path).await {
        Ok(stream) => stream,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(())
        }
        Err(e) => return Err(e.into()),
    };
    stream.write_u16(CLOSE).await?;
    let done = timeout(Duration::from_secs(22), stream.read_u16()).await??;
    if done != 0 {
        return Err("无线通道没有正常关闭".into());
    }
    Ok(())
}

pub async fn forget(device: &str) -> Result<()> {
    let _update = crate::helper_usage::address_update(device).await?;
    let closed = close_existing(device).await;
    match fs::remove_file(address_path(device)?) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    closed
}

pub async fn stop_runner(device: &str) -> Result<()> {
    let ip = address(device)?.ok_or("没有无线地址")?;
    channel(device, ip, STOP).await?;
    Ok(())
}

pub async fn launch(device: &str, ip: IpAddr) -> Result<()> {
    channel(device, ip, LAUNCH).await?;
    Ok(())
}

pub async fn channel(device: &str, ip: IpAddr, op: u16) -> Result<UnixStream> {
    let path = socket_path(device, ip)?;
    let mut local = match UnixStream::connect(&path).await {
        Ok(s) => s,
        Err(_) => {
            let mut child = tokio::process::Command::new(std::env::current_exe()?)
                .args(["--ios-wireless-relay", device, &ip.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
            timeout(Duration::from_secs(4), async {
                loop {
                    if let Ok(stream) = UnixStream::connect(&path).await {
                        return stream;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .map_err(|_| "无法启动本机无线设备通道")?
        }
    };
    local.write_u16(op).await?;
    let size = timeout(Duration::from_secs(22), local.read_u16()).await?? as usize;
    if size != 0 {
        let mut error = vec![0; size];
        local.read_exact(&mut error).await?;
        return Err(String::from_utf8_lossy(&error).into_owned().into());
    }
    if op != STOP {
        if let Ok(ip_file) = address_path(device) {
            if ip_file.exists() {
                let _ = fs::write(ip_file, format!("{ip}\n"));
            }
        }
    }
    Ok(local)
}

// The workbench, frame stream and MCP must use one tunnel address for the signed helper.
pub async fn serve(device: &str, ip: IpAddr) -> Result<()> {
    let path = socket_path(device, ip)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory()?)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))?;
    if let Err(e) = lock.try_lock() {
        return match e {
            std::fs::TryLockError::WouldBlock => Ok(()),
            _ => Err(e.into()),
        };
    }
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let mut tunnel: Option<Tunnel> = None;
    let mut streams = tokio::task::JoinSet::new();
    loop {
        let (mut client, _) = tokio::select! {
            accepted = listener.accept() => accepted?,
            _ = streams.join_next(), if !streams.is_empty() => continue,
            _ = tokio::time::sleep(Duration::from_secs(120)), if streams.is_empty() => break,
        };
        let Ok(Ok(op)) = timeout(Duration::from_secs(2), client.read_u16()).await else {
            continue;
        };
        if op == CLOSE {
            streams.abort_all();
            drop(tunnel.take());
            fs::remove_file(&path)?;
            client.write_u16(0).await?;
            return Ok(());
        }
        let result: Result<_> = timeout(Duration::from_secs(18), async {
            if tunnel.as_ref().is_none_or(|t| t.heartbeat.is_finished()) {
                tunnel = Some(Tunnel::open(device, ip).await?);
            }
            let active = tunnel.as_mut().unwrap();
            match op {
                VERIFY => Ok(None),
                STOP => {
                    active.stop().await?;
                    Ok(None)
                }
                LAUNCH => {
                    active.launch().await?;
                    Ok(None)
                }
                CONTROL_PORT | IMAGE_PORT => Ok(Some(active.handle.connect(op).await?)),
                _ => Err("未知无线调试操作".into()),
            }
        })
        .await
        .unwrap_or_else(|_| Err("等待 iPhone 无线调试响应超时".into()));
        match result {
            Ok(stream) => {
                if client.write_u16(0).await.is_ok() {
                    if let Some(mut stream) = stream {
                        streams.spawn(async move {
                            let _ = tokio::io::copy_bidirectional(&mut client, &mut stream).await;
                        });
                    }
                }
            }
            Err(e) => {
                // A refused helper port means it has not been launched on this tunnel yet.
                if op == LAUNCH
                    || op == VERIFY
                    || e.downcast_ref::<std::io::Error>().is_some_and(|e| {
                        matches!(
                            e.kind(),
                            std::io::ErrorKind::NetworkUnreachable | std::io::ErrorKind::BrokenPipe
                        )
                    })
                {
                    tunnel = None;
                }
                let mut msg = e.to_string();
                let mut cause = e.source();
                while let Some(source) = cause {
                    msg.push_str(&format!("：{source}"));
                    cause = source.source();
                }
                let buf = msg.as_bytes();
                let n = buf.len().min(u16::MAX as usize);
                let _ = client.write_u16(n as u16).await;
                let _ = client.write_all(&buf[..n]).await;
            }
        }
    }
    fs::remove_file(path)?;
    Ok(())
}
