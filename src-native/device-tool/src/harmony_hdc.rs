//! 纯 Rust 鸿蒙 HDC（HarmonyOS Device Connector）客户端与会话管理。
//!
//! 同时支持：
//! - **外部 HDC 服务复用**：若本机已有 DevEco Studio 或官方 `hdc` 服务监听 `127.0.0.1:8710`
//!   （或 `OHOS_HDC_SERVER_PORT` / `HDC_SERVER_PORT`），通过 48 字节 `"OHOS HDC"` 协议复用，不抢占 USB。
//! - **内置纯 Rust USB / TCP 直连**：无需下载数 GB 的 OpenHarmony SDK 或额外 DLL。
//!   USB 层通过 `nusb` 直接使用 Windows WinUSB / macOS IOKit 驱动；TCP 层直连无线调试 `ip:port`。
//! - **新旧 HDC 协议兼容**：同时支持 HarmonyOS 5 / 6 / 7 的 RSA-3072 PSS SHA-512 鉴权、
//!   早期 OpenHarmony / HarmonyOS 的 `RSA_ENCRYPT`（PKCS#1 v1.5）鉴权以及最早期无鉴权设备；
//!   密钥沿用 `%USERPROFILE%\.harmony\hdckey`（macOS 为 `~/.harmony/hdckey`），与 DevEco Studio 共享信任。
//! - **跨进程桥接**：主窗口持有 USB 会话时，通过带随机令牌的本机环回桥接服务让 `--device-mcp harmony`
//!   子进程并发共享同一会话，避免 WinUSB 独占冲突。

use base64::{engine::general_purpose::STANDARD, Engine};
#[cfg(target_os = "macos")]
use nusb::transfer::{Buffer, Bulk, Direction, In, Out, TransferError};
#[cfg(target_os = "macos")]
use nusb::{DeviceInfo, Endpoint, Interface};
#[cfg(windows)]
use ring::digest as ring_digest;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex, RwLock};
use tokio::time::timeout;

// ============================================================================
// HDC 协议常量与命令编号（对齐 OpenHarmony developtools_hdc 3.2.0f 及旧版）
// ============================================================================

const PACKET_FLAG: [u8; 2] = *b"HW";
const USB_PACKET_FLAG: [u8; 2] = *b"UB";
const USB_OPTION_HEADER: u8 = 1;
const USB_OPTION_RESET: u8 = 2;
const VER_PROTOCOL: u8 = 1;
const PAYLOAD_VCODE: u8 = 0x09;
const HDC_BUF_MAX_SIZE: usize = 16 * 1024 * 1024;
const HEAD_SIZE: usize = 11;
const USB_HEAD_SIZE: usize = 11;
const HANDSHAKE_MESSAGE: &str = "OHOS HDC";
const HOST_VERSION_BANNER: &str = "Ver: 3.2.0f47d583e40754ffe6";
const HEARTBEAT_INTERVAL_MS: u64 = 5000;

const HARMONY_USB_CLASS: u8 = 0xFF;
const HARMONY_USB_SUBCLASS: u8 = 0x50;
const HARMONY_USB_PROTOCOL: u8 = 0x01;

const AUTH_TYPE_NONE: u8 = 0;
const AUTH_TYPE_TOKEN: u8 = 1;
const AUTH_TYPE_SIGNATURE: u8 = 2;
const AUTH_TYPE_PUBLICKEY: u8 = 3;
const AUTH_TYPE_OK: u8 = 4;
const AUTH_TYPE_FAIL: u8 = 5;

const RSA_KEY_BITS: usize = 3072;
const RSA_PRIKEY_DIR: &str = ".harmony";
const RSA_PRIKEY_NAME: &str = "hdckey";
const PUBKEY_SEPARATOR: char = '\x0C';

const CMD_KERNEL_HANDSHAKE: u32 = 1;
const CMD_KERNEL_CHANNEL_CLOSE: u32 = 2;
const CMD_KERNEL_ECHO: u32 = 9;
const CMD_KERNEL_ECHO_RAW: u32 = 10;
const CMD_KERNEL_WAKEUP_SLAVETASK: u32 = 12;
const CMD_UNITY_EXECUTE: u32 = 1001;
const CMD_UNITY_RUNMODE: u32 = 1004;
const CMD_FILE_INIT: u32 = 3000;
const CMD_FILE_CHECK: u32 = 3001;
const CMD_FILE_BEGIN: u32 = 3002;
const CMD_FILE_DATA: u32 = 3003;
const CMD_FILE_FINISH: u32 = 3004;
const CMD_HEARTBEAT_MSG: u32 = 5000;

const SERVER_DEFAULT_PORT: u16 = 8710;
const BRIDGE_MAGIC: &[u8; 8] = b"XWXHDC01";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AuthVerifyMode {
    /// 早期 OpenHarmony / HarmonyOS daemon：PKCS#1 v1.5 私钥加密（`RSA_private_encrypt`）。
    RsaEncrypt,
    /// 新版 HarmonyOS 5 / 6 / 7 daemon：RSA-3072 PSS + SHA-512。
    Rsa3072Sha512,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HdcTarget {
    pub connect_key: String,
    pub wifi: bool,
    /// `"online"` | `"unauthorized"` | `"offline"`
    pub status: String,
    pub auth_denied: bool,
    pub dev_name: String,
    pub version: String,
}

impl HdcTarget {
    fn to_json(&self) -> Value {
        json!({
            "connect_key": self.connect_key,
            "wifi": self.wifi,
            "status": self.status,
            "auth_denied": self.auth_denied,
            "dev_name": self.dev_name,
            "version": self.version,
        })
    }

    fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            connect_key: v.get("connect_key")?.as_str()?.to_owned(),
            wifi: v.get("wifi")?.as_bool()?,
            status: v.get("status")?.as_str()?.to_owned(),
            auth_denied: v
                .get("auth_denied")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            dev_name: v
                .get("dev_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            version: v
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
        })
    }
}

// ============================================================================
// Wire 序列化与反序列化（大端定长头 + Protobuf 风格 TLV）
// ============================================================================

const WIRE_VARINT: u32 = 0;
const WIRE_FIXED64: u32 = 1;
const WIRE_LENGTH_DELIMITED: u32 = 2;
const WIRE_FIXED32: u32 = 5;

fn write_varint_u64(mut v: u64, buf: &mut Vec<u8>) {
    loop {
        let mut b = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        buf.push(b);
        if v == 0 {
            break;
        }
    }
}

fn read_varint_u64(bytes: &[u8], offset: &mut usize) -> io::Result<u64> {
    let mut value = 0u64;
    let mut shift = 0u32;
    loop {
        if *offset >= bytes.len() {
            return Err(Error::new(ErrorKind::InvalidData, "varint 截断"));
        }
        let b = bytes[*offset];
        *offset += 1;
        value |= ((b & 0x7f) as u64) << shift;
        if b & 0x80 == 0 {
            return Ok(value);
        }
        shift += 7;
        if shift >= 64 {
            return Err(Error::new(ErrorKind::InvalidData, "varint 溢出"));
        }
    }
}

fn read_varint_u32(bytes: &[u8], offset: &mut usize) -> io::Result<u32> {
    let v = read_varint_u64(bytes, offset)?;
    u32::try_from(v).map_err(|_| Error::new(ErrorKind::InvalidData, "u32 varint 溢出"))
}

fn write_tag(field: u32, wire: u32, buf: &mut Vec<u8>) {
    write_varint_u64(((field << 3) | wire) as u64, buf);
}

fn write_u32_field(field: u32, val: u32, buf: &mut Vec<u8>) {
    if val != 0 {
        write_tag(field, WIRE_VARINT, buf);
        write_varint_u64(val as u64, buf);
    }
}

fn write_string_field(field: u32, val: &str, buf: &mut Vec<u8>) {
    if !val.is_empty() {
        write_tag(field, WIRE_LENGTH_DELIMITED, buf);
        write_varint_u64(val.len() as u64, buf);
        buf.extend_from_slice(val.as_bytes());
    }
}

fn read_string_field(wire: u32, bytes: &[u8], offset: &mut usize) -> io::Result<String> {
    if wire != WIRE_LENGTH_DELIMITED {
        return Err(Error::new(ErrorKind::InvalidData, "字符串字段类型错误"));
    }
    let len = read_varint_u32(bytes, offset)? as usize;
    if *offset + len > bytes.len() {
        return Err(Error::new(ErrorKind::InvalidData, "字符串字段截断"));
    }
    let s = String::from_utf8_lossy(&bytes[*offset..*offset + len]).into_owned();
    *offset += len;
    Ok(s)
}

fn skip_unknown_field(wire: u32, bytes: &[u8], offset: &mut usize) -> io::Result<()> {
    match wire {
        WIRE_VARINT => {
            read_varint_u64(bytes, offset)?;
        }
        WIRE_FIXED64 => {
            if *offset + 8 > bytes.len() {
                return Err(Error::new(ErrorKind::InvalidData, "fixed64 截断"));
            }
            *offset += 8;
        }
        WIRE_LENGTH_DELIMITED => {
            let len = read_varint_u32(bytes, offset)? as usize;
            if *offset + len > bytes.len() {
                return Err(Error::new(ErrorKind::InvalidData, "字节字段截断"));
            }
            *offset += len;
        }
        WIRE_FIXED32 => {
            if *offset + 4 > bytes.len() {
                return Err(Error::new(ErrorKind::InvalidData, "fixed32 截断"));
            }
            *offset += 4;
        }
        _ => return Err(Error::new(ErrorKind::InvalidData, "未知 TLV 类型")),
    }
    Ok(())
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct UsbHead {
    flag: [u8; 2],
    option: u8,
    session_id: u32,
    data_size: u32,
}

impl UsbHead {
    fn encode(&self) -> [u8; USB_HEAD_SIZE] {
        let mut out = [0u8; USB_HEAD_SIZE];
        out[0..2].copy_from_slice(&self.flag);
        out[2] = self.option;
        out[3..7].copy_from_slice(&self.session_id.to_be_bytes());
        out[7..11].copy_from_slice(&self.data_size.to_be_bytes());
        out
    }

    fn decode(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() < USB_HEAD_SIZE {
            return Err(Error::new(ErrorKind::InvalidData, "UsbHead 过短"));
        }
        Ok(Self {
            flag: [bytes[0], bytes[1]],
            option: bytes[2],
            session_id: u32::from_be_bytes([bytes[3], bytes[4], bytes[5], bytes[6]]),
            data_size: u32::from_be_bytes([bytes[7], bytes[8], bytes[9], bytes[10]]),
        })
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct PayloadHead {
    flag: [u8; 2],
    reserve: [u8; 2],
    protocol_ver: u8,
    head_size: u16,
    data_size: u32,
}

impl PayloadHead {
    fn encode(&self) -> [u8; HEAD_SIZE] {
        let mut out = [0u8; HEAD_SIZE];
        out[0..2].copy_from_slice(&self.flag);
        out[2..4].copy_from_slice(&self.reserve);
        out[4] = self.protocol_ver;
        out[5..7].copy_from_slice(&self.head_size.to_be_bytes());
        out[7..11].copy_from_slice(&self.data_size.to_be_bytes());
        out
    }

    fn decode(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() < HEAD_SIZE {
            return Err(Error::new(ErrorKind::InvalidData, "PayloadHead 过短"));
        }
        let head = Self {
            flag: [bytes[0], bytes[1]],
            reserve: [bytes[2], bytes[3]],
            protocol_ver: bytes[4],
            head_size: u16::from_be_bytes([bytes[5], bytes[6]]),
            data_size: u32::from_be_bytes([bytes[7], bytes[8], bytes[9], bytes[10]]),
        };
        if head.flag != PACKET_FLAG {
            return Err(Error::new(ErrorKind::InvalidData, "HDC 数据包标志无效"));
        }
        Ok(head)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct PayloadProtect {
    channel_id: u32,
    command_flag: u32,
    check_sum: u8,
    v_code: u8,
}

impl PayloadProtect {
    fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(16);
        write_u32_field(1, self.channel_id, &mut buf);
        write_u32_field(2, self.command_flag, &mut buf);
        if self.check_sum != 0 {
            write_tag(3, WIRE_VARINT, &mut buf);
            buf.push(self.check_sum);
        }
        if self.v_code != 0 {
            write_tag(4, WIRE_VARINT, &mut buf);
            buf.push(self.v_code);
        }
        buf
    }

    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let mut out = Self::default();
        let mut off = 0;
        while off < bytes.len() {
            let tag = read_varint_u32(bytes, &mut off)?;
            let (field, wire) = (tag >> 3, tag & 7);
            match field {
                1 if wire == WIRE_VARINT => out.channel_id = read_varint_u32(bytes, &mut off)?,
                2 if wire == WIRE_VARINT => out.command_flag = read_varint_u32(bytes, &mut off)?,
                3 if wire == WIRE_VARINT => out.check_sum = read_varint_u32(bytes, &mut off)? as u8,
                4 if wire == WIRE_VARINT => out.v_code = read_varint_u32(bytes, &mut off)? as u8,
                _ => skip_unknown_field(wire, bytes, &mut off)?,
            }
        }
        Ok(out)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct SessionHandShake {
    banner: String,
    auth_type: u8,
    session_id: u32,
    connect_key: String,
    buf: String,
    version: String,
}

impl SessionHandShake {
    fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(128);
        write_string_field(1, &self.banner, &mut buf);
        // 与官方 C++ 保持一致，authType 即使为 0 也写入。
        write_tag(2, WIRE_VARINT, &mut buf);
        buf.push(self.auth_type);
        write_u32_field(3, self.session_id, &mut buf);
        write_string_field(4, &self.connect_key, &mut buf);
        write_string_field(5, &self.buf, &mut buf);
        write_string_field(6, &self.version, &mut buf);
        buf
    }

    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let mut out = Self::default();
        let mut off = 0;
        while off < bytes.len() {
            let tag = read_varint_u32(bytes, &mut off)?;
            let (field, wire) = (tag >> 3, tag & 7);
            match field {
                1 => out.banner = read_string_field(wire, bytes, &mut off)?,
                2 if wire == WIRE_VARINT => out.auth_type = read_varint_u32(bytes, &mut off)? as u8,
                3 if wire == WIRE_VARINT => out.session_id = read_varint_u32(bytes, &mut off)?,
                4 => out.connect_key = read_string_field(wire, bytes, &mut off)?,
                5 => out.buf = read_string_field(wire, bytes, &mut off)?,
                6 => out.version = read_string_field(wire, bytes, &mut off)?,
                _ => skip_unknown_field(wire, bytes, &mut off)?,
            }
        }
        Ok(out)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct TransferConfig {
    file_size: u64,
    optional_name: String,
}

impl TransferConfig {
    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let mut out = Self::default();
        let mut off = 0;
        while off < bytes.len() {
            let tag = read_varint_u32(bytes, &mut off)?;
            let (field, wire) = (tag >> 3, tag & 7);
            match field {
                1 if wire == WIRE_VARINT => out.file_size = read_varint_u64(bytes, &mut off)?,
                6 => out.optional_name = read_string_field(wire, bytes, &mut off)?,
                _ => skip_unknown_field(wire, bytes, &mut off)?,
            }
        }
        Ok(out)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct TransferPayload {
    index: u64,
    compress_type: u8,
    compress_size: u32,
    uncompress_size: u32,
}

impl TransferPayload {
    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let mut out = Self::default();
        let mut off = 0;
        while off < bytes.len() {
            let tag = read_varint_u32(bytes, &mut off)?;
            let (field, wire) = (tag >> 3, tag & 7);
            match field {
                1 if wire == WIRE_VARINT => out.index = read_varint_u64(bytes, &mut off)?,
                2 if wire == WIRE_VARINT => {
                    out.compress_type = read_varint_u32(bytes, &mut off)? as u8
                }
                3 if wire == WIRE_VARINT => out.compress_size = read_varint_u32(bytes, &mut off)?,
                4 if wire == WIRE_VARINT => out.uncompress_size = read_varint_u32(bytes, &mut off)?,
                _ => skip_unknown_field(wire, bytes, &mut off)?,
            }
        }
        Ok(out)
    }
}

#[derive(Debug, Clone)]
struct TaskMessage {
    channel_id: u32,
    command: u32,
    payload: Vec<u8>,
}

fn pack_task_message(msg: &TaskMessage) -> Vec<u8> {
    let protect = PayloadProtect {
        channel_id: msg.channel_id,
        command_flag: msg.command,
        check_sum: 0,
        v_code: PAYLOAD_VCODE,
    }
    .encode();
    let head = PayloadHead {
        flag: PACKET_FLAG,
        reserve: [0, 0],
        protocol_ver: VER_PROTOCOL,
        head_size: protect.len() as u16,
        data_size: msg.payload.len() as u32,
    }
    .encode();
    let mut out = Vec::with_capacity(HEAD_SIZE + protect.len() + msg.payload.len());
    out.extend_from_slice(&head);
    out.extend_from_slice(&protect);
    out.extend_from_slice(&msg.payload);
    out
}

fn unpack_task_message(bytes: &[u8]) -> io::Result<TaskMessage> {
    if bytes.len() < HEAD_SIZE {
        return Err(Error::new(ErrorKind::InvalidData, "HDC 帧长度不足"));
    }
    let head = PayloadHead::decode(&bytes[..HEAD_SIZE])?;
    let head_size = head.head_size as usize;
    let data_size = head.data_size as usize;
    if head_size + data_size == 0 || head_size + data_size > HDC_BUF_MAX_SIZE {
        return Err(Error::new(ErrorKind::InvalidData, "HDC 帧载荷长度异常"));
    }
    if HEAD_SIZE + head_size + data_size > bytes.len() {
        return Err(Error::new(ErrorKind::InvalidData, "HDC 帧数据不完整"));
    }
    let protect = PayloadProtect::decode(&bytes[HEAD_SIZE..HEAD_SIZE + head_size])?;
    if protect.v_code != PAYLOAD_VCODE {
        return Err(Error::new(ErrorKind::InvalidData, "HDC 校验码不匹配"));
    }
    Ok(TaskMessage {
        channel_id: protect.channel_id,
        command: protect.command_flag,
        payload: bytes[HEAD_SIZE + head_size..HEAD_SIZE + head_size + data_size].to_vec(),
    })
}

fn make_tlv(tag: &str, val: &str) -> String {
    format!("{tag:<16}{:<16}{}", val.len(), val)
}

fn parse_tlv(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let bytes = raw.as_bytes();
    let mut off = 0usize;
    while off + 32 <= bytes.len() {
        let Ok(tag) = std::str::from_utf8(&bytes[off..off + 16]) else {
            break;
        };
        let Ok(len_str) = std::str::from_utf8(&bytes[off + 16..off + 32]) else {
            break;
        };
        let tag = tag.trim();
        let Ok(val_len) = len_str.trim().parse::<usize>() else {
            break;
        };
        off += 32;
        if off + val_len > bytes.len() {
            break;
        }
        let val = String::from_utf8_lossy(&bytes[off..off + val_len]).into_owned();
        off += val_len;
        if !tag.is_empty() {
            map.insert(tag.to_owned(), val);
        }
    }
    map
}

fn detect_daemon_auth_mode(daemon_buf: &str) -> AuthVerifyMode {
    let tlv = parse_tlv(daemon_buf);
    if tlv.get("authtype").map(String::as_str) == Some("1") {
        AuthVerifyMode::Rsa3072Sha512
    } else {
        AuthVerifyMode::RsaEncrypt
    }
}

fn build_initial_handshake_buf() -> String {
    let mut buf = String::new();
    buf.push_str(&make_tlv("authtype", "1"));
    if let Ok(pubkey) = host_public_key_info() {
        buf.push_str(&make_tlv("pubkey", &pubkey));
    }
    buf.push_str(&make_tlv("supportfeatures", "heartbeat"));
    buf
}

// ============================================================================
// Host RSA-3072 密钥管理（原生 OS CNG / Security.framework，零大体积加密依赖）
// 沿用 ~/.harmony/hdckey，与 DevEco Studio 共享信任
// ============================================================================

struct HostKeys {
    pkcs1_der: Vec<u8>,
    public_pem: String,
    hostname: String,
}

static HOST_KEYS: OnceLock<Result<HostKeys, String>> = OnceLock::new();

#[derive(Debug, Clone)]
#[cfg_attr(not(windows), allow(dead_code))]
struct RsaComponents {
    n: Vec<u8>,
    e: Vec<u8>,
    d: Vec<u8>,
    p: Vec<u8>,
    q: Vec<u8>,
    dp: Vec<u8>,
    dq: Vec<u8>,
    qinv: Vec<u8>,
}

fn der_push_len(len: usize, out: &mut Vec<u8>) {
    if len < 0x80 {
        out.push(len as u8);
    } else if len <= 0xFF {
        out.push(0x81);
        out.push(len as u8);
    } else if len <= 0xFFFF {
        out.push(0x82);
        out.push((len >> 8) as u8);
        out.push(len as u8);
    } else {
        out.push(0x83);
        out.push((len >> 16) as u8);
        out.push((len >> 8) as u8);
        out.push(len as u8);
    }
}

fn der_tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 5);
    out.push(tag);
    der_push_len(body.len(), &mut out);
    out.extend_from_slice(body);
    out
}

fn strip_leading_zeros(bytes: &[u8]) -> &[u8] {
    let first = bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len());
    if first == bytes.len() {
        &bytes[bytes.len().saturating_sub(1)..]
    } else {
        &bytes[first..]
    }
}

fn der_integer(unsigned_be: &[u8]) -> Vec<u8> {
    let trimmed = strip_leading_zeros(unsigned_be);
    let mut body = Vec::with_capacity(trimmed.len() + 1);
    if trimmed.is_empty() {
        body.push(0);
    } else {
        if trimmed[0] & 0x80 != 0 {
            body.push(0);
        }
        body.extend_from_slice(trimmed);
    }
    der_tlv(0x02, &body)
}

fn der_read_tlv<'a>(data: &'a [u8], off: &mut usize) -> Result<(u8, &'a [u8]), String> {
    if *off >= data.len() {
        return Err("DER 数据截断".into());
    }
    let tag = data[*off];
    *off += 1;
    if *off >= data.len() {
        return Err("DER 长度缺失".into());
    }
    let first = data[*off];
    *off += 1;
    let len = if first < 0x80 {
        usize::from(first)
    } else {
        let count = usize::from(first & 0x7F);
        if count == 0 || count > 4 || *off + count > data.len() {
            return Err("DER 长度字段无效".into());
        }
        let mut l = 0usize;
        for _ in 0..count {
            l = (l << 8) | usize::from(data[*off]);
            *off += 1;
        }
        l
    };
    if *off + len > data.len() {
        return Err("DER 值越界".into());
    }
    let slice = &data[*off..*off + len];
    *off += len;
    Ok((tag, slice))
}

fn encode_pem(label: &str, der: &[u8]) -> String {
    let b64 = STANDARD.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or(""));
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn decode_pem(pem: &str) -> Result<(String, Vec<u8>), String> {
    let begin_prefix = "-----BEGIN ";
    let start_idx = pem.find(begin_prefix).ok_or("无效 PEM：缺少 BEGIN 头")?;
    let after_begin = &pem[start_idx + begin_prefix.len()..];
    let header_end = after_begin
        .find("-----")
        .ok_or("无效 PEM：BEGIN 头未闭合")?;
    let label = after_begin[..header_end].trim().to_owned();
    let body_start = &after_begin[header_end + 5..];
    let end_marker = format!("-----END {label}-----");
    let end_idx = body_start
        .find(&end_marker)
        .ok_or("无效 PEM：缺少 END 尾")?;
    let compact: String = body_start[..end_idx]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let der = STANDARD
        .decode(compact)
        .map_err(|e| format!("解码 PEM Base64 失败：{e}"))?;
    Ok((label, der))
}

fn pkcs1_from_pem(pem: &str) -> Result<Vec<u8>, String> {
    let (label, der) = decode_pem(pem)?;
    if label == "RSA PRIVATE KEY" {
        return Ok(der);
    }
    if label == "PRIVATE KEY" {
        let mut off = 0;
        let (tag, seq) = der_read_tlv(&der, &mut off)?;
        if tag != 0x30 {
            return Err("无效 PKCS#8 私钥结构".into());
        }
        let mut inner = 0;
        let _ = der_read_tlv(seq, &mut inner)?; // version
        let _ = der_read_tlv(seq, &mut inner)?; // algorithmIdentifier
        let (oct_tag, oct) = der_read_tlv(seq, &mut inner)?;
        if oct_tag != 0x04 {
            return Err("无效 PKCS#8 私钥数据".into());
        }
        return Ok(oct.to_vec());
    }
    Err(format!("不支持的 PEM 私钥类型：{label}"))
}

fn is_valid_spki_pem(pem: &str) -> bool {
    let Ok((label, der)) = decode_pem(pem) else {
        return false;
    };
    if label != "PUBLIC KEY" {
        return false;
    }
    let mut off = 0;
    let Ok((0x30, seq)) = der_read_tlv(&der, &mut off) else {
        return false;
    };
    let mut inner = 0;
    let Ok((0x30, _alg)) = der_read_tlv(seq, &mut inner) else {
        return false;
    };
    let Ok((0x03, bits)) = der_read_tlv(seq, &mut inner) else {
        return false;
    };
    bits.len() > 32 && bits[0] == 0
}

impl RsaComponents {
    fn from_pkcs1_der(der: &[u8]) -> Result<Self, String> {
        let mut off = 0;
        let (tag, seq) = der_read_tlv(der, &mut off)?;
        if tag != 0x30 {
            return Err("无效 PKCS#1 私钥结构".into());
        }
        let mut inner = 0;
        let mut ints = Vec::with_capacity(9);
        for _ in 0..9 {
            let (t, v) = der_read_tlv(seq, &mut inner)?;
            if t != 0x02 {
                return Err("PKCS#1 私钥缺少整数项".into());
            }
            ints.push(strip_leading_zeros(v).to_vec());
        }
        Ok(Self {
            n: ints.remove(1),
            e: ints.remove(1),
            d: ints.remove(1),
            p: ints.remove(1),
            q: ints.remove(1),
            dp: ints.remove(1),
            dq: ints.remove(1),
            qinv: ints.remove(1),
        })
    }

    #[cfg(windows)]
    fn to_pkcs1_der(&self) -> Vec<u8> {
        let mut body = Vec::with_capacity(2048);
        body.extend_from_slice(&der_integer(&[0]));
        body.extend_from_slice(&der_integer(&self.n));
        body.extend_from_slice(&der_integer(&self.e));
        body.extend_from_slice(&der_integer(&self.d));
        body.extend_from_slice(&der_integer(&self.p));
        body.extend_from_slice(&der_integer(&self.q));
        body.extend_from_slice(&der_integer(&self.dp));
        body.extend_from_slice(&der_integer(&self.dq));
        body.extend_from_slice(&der_integer(&self.qinv));
        der_tlv(0x30, &body)
    }

    fn to_pkcs1_pub_der(&self) -> Vec<u8> {
        let mut body = Vec::with_capacity(self.n.len() + self.e.len() + 16);
        body.extend_from_slice(&der_integer(&self.n));
        body.extend_from_slice(&der_integer(&self.e));
        der_tlv(0x30, &body)
    }

    fn to_spki_der(&self) -> Vec<u8> {
        // SEQUENCE { OID 1.2.840.113549.1.1.1 (rsaEncryption), NULL }
        const RSA_ALG_ID: [u8; 15] = [
            0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05,
            0x00,
        ];
        let pub_der = self.to_pkcs1_pub_der();
        let mut bit_str = Vec::with_capacity(1 + pub_der.len());
        bit_str.push(0x00);
        bit_str.extend_from_slice(&pub_der);
        let bit_tlv = der_tlv(0x03, &bit_str);
        let mut seq_body = Vec::with_capacity(RSA_ALG_ID.len() + bit_tlv.len());
        seq_body.extend_from_slice(&RSA_ALG_ID);
        seq_body.extend_from_slice(&bit_tlv);
        der_tlv(0x30, &seq_body)
    }
}

#[cfg(windows)]
mod native_rsa {
    use super::*;
    use std::ffi::c_void;
    use std::ptr;

    type NtStatus = i32;
    type BcryptAlgHandle = *mut c_void;
    type BcryptKeyHandle = *mut c_void;

    const BCRYPT_RSAFULLPRIVATE_MAGIC: u32 = 0x3341_5352; // "RSA3"
    const BCRYPT_PAD_PKCS1: u32 = 0x0000_0002;
    const BCRYPT_PAD_PSS: u32 = 0x0000_0008;

    #[repr(C)]
    struct BcryptRsaKeyBlob {
        magic: u32,
        bit_length: u32,
        cb_public_exp: u32,
        cb_modulus: u32,
        cb_prime1: u32,
        cb_prime2: u32,
    }

    #[repr(C)]
    struct BcryptPssPaddingInfo {
        psz_alg_id: *const u16,
        cb_salt: u32,
    }

    #[repr(C)]
    struct BcryptPkcs1PaddingInfo {
        psz_alg_id: *const u16,
    }

    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptOpenAlgorithmProvider(
            ph_algorithm: *mut BcryptAlgHandle,
            psz_alg_id: *const u16,
            psz_implementation: *const u16,
            dw_flags: u32,
        ) -> NtStatus;
        fn BCryptCloseAlgorithmProvider(h_algorithm: BcryptAlgHandle, dw_flags: u32) -> NtStatus;
        fn BCryptGenerateKeyPair(
            h_algorithm: BcryptAlgHandle,
            ph_key: *mut BcryptKeyHandle,
            dw_length: u32,
            dw_flags: u32,
        ) -> NtStatus;
        fn BCryptFinalizeKeyPair(h_key: BcryptKeyHandle, dw_flags: u32) -> NtStatus;
        fn BCryptDestroyKey(h_key: BcryptKeyHandle) -> NtStatus;
        fn BCryptExportKey(
            h_key: BcryptKeyHandle,
            h_export_key: BcryptKeyHandle,
            psz_blob_type: *const u16,
            pb_output: *mut u8,
            cb_output: u32,
            pcb_result: *mut u32,
            dw_flags: u32,
        ) -> NtStatus;
        fn BCryptImportKeyPair(
            h_algorithm: BcryptAlgHandle,
            h_import_key: BcryptKeyHandle,
            psz_blob_type: *const u16,
            ph_key: *mut BcryptKeyHandle,
            pb_input: *const u8,
            cb_input: u32,
            dw_flags: u32,
        ) -> NtStatus;
        fn BCryptSignHash(
            h_key: BcryptKeyHandle,
            p_padding_info: *const c_void,
            pb_input: *const u8,
            cb_input: u32,
            pb_output: *mut u8,
            cb_output: u32,
            pcb_result: *mut u32,
            dw_flags: u32,
        ) -> NtStatus;
        #[cfg(test)]
        fn BCryptVerifySignature(
            h_key: BcryptKeyHandle,
            p_padding_info: *const c_void,
            pb_hash: *const u8,
            cb_hash: u32,
            pb_signature: *const u8,
            cb_signature: u32,
            dw_flags: u32,
        ) -> NtStatus;
    }

    struct AlgGuard(BcryptAlgHandle);
    impl Drop for AlgGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    BCryptCloseAlgorithmProvider(self.0, 0);
                }
            }
        }
    }

    struct KeyGuard(BcryptKeyHandle);
    impl Drop for KeyGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    BCryptDestroyKey(self.0);
                }
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn open_rsa_alg() -> Result<AlgGuard, String> {
        let alg_id = wide("RSA");
        let mut handle: BcryptAlgHandle = ptr::null_mut();
        let st =
            unsafe { BCryptOpenAlgorithmProvider(&mut handle, alg_id.as_ptr(), ptr::null(), 0) };
        if st < 0 || handle.is_null() {
            return Err(format!(
                "无法初始化 Windows RSA 加密提供程序（0x{:08x}）",
                st as u32
            ));
        }
        Ok(AlgGuard(handle))
    }

    fn left_pad(bytes: &[u8], target: usize) -> Result<Vec<u8>, String> {
        let trimmed = strip_leading_zeros(bytes);
        if trimmed.len() > target {
            return Err("RSA 密钥分量长度超出预期".into());
        }
        let mut out = vec![0u8; target];
        out[target - trimmed.len()..].copy_from_slice(trimmed);
        Ok(out)
    }

    fn build_full_private_blob(c: &RsaComponents) -> Result<Vec<u8>, String> {
        let cb_exp = c.e.len();
        let cb_mod = c.n.len();
        let cb_p1 = c.p.len();
        let cb_p2 = c.q.len();
        let header = BcryptRsaKeyBlob {
            magic: BCRYPT_RSAFULLPRIVATE_MAGIC,
            bit_length: (cb_mod * 8) as u32,
            cb_public_exp: cb_exp as u32,
            cb_modulus: cb_mod as u32,
            cb_prime1: cb_p1 as u32,
            cb_prime2: cb_p2 as u32,
        };
        let header_bytes = unsafe {
            std::slice::from_raw_parts(
                (&header as *const BcryptRsaKeyBlob).cast::<u8>(),
                std::mem::size_of::<BcryptRsaKeyBlob>(),
            )
        };
        let mut blob =
            Vec::with_capacity(header_bytes.len() + cb_exp + cb_mod * 2 + cb_p1 * 3 + cb_p2 * 2);
        blob.extend_from_slice(header_bytes);
        blob.extend_from_slice(&c.e);
        blob.extend_from_slice(&c.n);
        blob.extend_from_slice(&c.p);
        blob.extend_from_slice(&c.q);
        blob.extend_from_slice(&left_pad(&c.dp, cb_p1)?);
        blob.extend_from_slice(&left_pad(&c.dq, cb_p2)?);
        blob.extend_from_slice(&left_pad(&c.qinv, cb_p1)?);
        blob.extend_from_slice(&left_pad(&c.d, cb_mod)?);
        Ok(blob)
    }

    pub(super) fn generate_rsa_3072_pkcs1() -> Result<Vec<u8>, String> {
        let alg = open_rsa_alg()?;
        let mut key_handle: BcryptKeyHandle = ptr::null_mut();
        let st = unsafe { BCryptGenerateKeyPair(alg.0, &mut key_handle, RSA_KEY_BITS as u32, 0) };
        if st < 0 || key_handle.is_null() {
            return Err(format!("生成 HDC 3072 位密钥失败（0x{:08x}）", st as u32));
        }
        let key = KeyGuard(key_handle);
        let st = unsafe { BCryptFinalizeKeyPair(key.0, 0) };
        if st < 0 {
            return Err(format!(
                "完成 HDC 3072 位密钥生成失败（0x{:08x}）",
                st as u32
            ));
        }
        let blob_type = wide("RSAFULLPRIVATEBLOB");
        let mut needed = 0u32;
        let st = unsafe {
            BCryptExportKey(
                key.0,
                ptr::null_mut(),
                blob_type.as_ptr(),
                ptr::null_mut(),
                0,
                &mut needed,
                0,
            )
        };
        if st < 0 || needed < std::mem::size_of::<BcryptRsaKeyBlob>() as u32 {
            return Err(format!("导出 HDC 私钥大小失败（0x{:08x}）", st as u32));
        }
        let mut buf = vec![0u8; needed as usize];
        let mut written = 0u32;
        let st = unsafe {
            BCryptExportKey(
                key.0,
                ptr::null_mut(),
                blob_type.as_ptr(),
                buf.as_mut_ptr(),
                needed,
                &mut written,
                0,
            )
        };
        if st < 0 {
            return Err(format!("导出 HDC 私钥失败（0x{:08x}）", st as u32));
        }
        let hdr = unsafe { ptr::read_unaligned(buf.as_ptr().cast::<BcryptRsaKeyBlob>()) };
        if hdr.magic != BCRYPT_RSAFULLPRIVATE_MAGIC {
            return Err("导出的 RSA 私钥格式异常".into());
        }
        let mut off = std::mem::size_of::<BcryptRsaKeyBlob>();
        let mut take = |len: u32| -> Result<Vec<u8>, String> {
            let n = len as usize;
            if off + n > buf.len() {
                return Err("导出的 RSA 私钥缓冲区截断".into());
            }
            let s = buf[off..off + n].to_vec();
            off += n;
            Ok(s)
        };
        let e = take(hdr.cb_public_exp)?;
        let n = take(hdr.cb_modulus)?;
        let p = take(hdr.cb_prime1)?;
        let q = take(hdr.cb_prime2)?;
        let dp = take(hdr.cb_prime1)?;
        let dq = take(hdr.cb_prime2)?;
        let qinv = take(hdr.cb_prime1)?;
        let d = take(hdr.cb_modulus)?;
        Ok(RsaComponents {
            n,
            e,
            d,
            p,
            q,
            dp,
            dq,
            qinv,
        }
        .to_pkcs1_der())
    }

    pub(super) fn sign(
        pkcs1_der: &[u8],
        challenge: &[u8],
        mode: AuthVerifyMode,
    ) -> Result<Vec<u8>, String> {
        let comp = RsaComponents::from_pkcs1_der(pkcs1_der)?;
        let blob = build_full_private_blob(&comp)?;
        let alg = open_rsa_alg()?;
        let blob_type = wide("RSAFULLPRIVATEBLOB");
        let mut key_handle: BcryptKeyHandle = ptr::null_mut();
        let st = unsafe {
            BCryptImportKeyPair(
                alg.0,
                ptr::null_mut(),
                blob_type.as_ptr(),
                &mut key_handle,
                blob.as_ptr(),
                blob.len() as u32,
                0,
            )
        };
        if st < 0 || key_handle.is_null() {
            return Err(format!("导入 HDC 私钥失败（0x{:08x}）", st as u32));
        }
        let key = KeyGuard(key_handle);

        let sha512_w = wide("SHA512");
        let digest = ring_digest::digest(&ring_digest::SHA512, challenge);
        let pss_info = BcryptPssPaddingInfo {
            psz_alg_id: sha512_w.as_ptr(),
            cb_salt: 64,
        };
        let pkcs1_info = BcryptPkcs1PaddingInfo {
            psz_alg_id: ptr::null(),
        };
        let (pad_ptr, flags, input_bytes): (*const c_void, u32, &[u8]) = match mode {
            AuthVerifyMode::Rsa3072Sha512 => (
                (&pss_info as *const BcryptPssPaddingInfo).cast::<c_void>(),
                BCRYPT_PAD_PSS,
                digest.as_ref(),
            ),
            AuthVerifyMode::RsaEncrypt => (
                (&pkcs1_info as *const BcryptPkcs1PaddingInfo).cast::<c_void>(),
                BCRYPT_PAD_PKCS1,
                challenge,
            ),
        };
        let mut sig_len = 0u32;
        let st = unsafe {
            BCryptSignHash(
                key.0,
                pad_ptr,
                input_bytes.as_ptr(),
                input_bytes.len() as u32,
                ptr::null_mut(),
                0,
                &mut sig_len,
                flags,
            )
        };
        if st < 0 || sig_len == 0 {
            return Err(format!("计算 HDC RSA 签名长度失败（0x{:08x}）", st as u32));
        }
        let mut sig = vec![0u8; sig_len as usize];
        let mut written = 0u32;
        let st = unsafe {
            BCryptSignHash(
                key.0,
                pad_ptr,
                input_bytes.as_ptr(),
                input_bytes.len() as u32,
                sig.as_mut_ptr(),
                sig_len,
                &mut written,
                flags,
            )
        };
        if st < 0 {
            return Err(format!("HDC RSA 签名失败（0x{:08x}）", st as u32));
        }
        sig.truncate(written as usize);
        Ok(sig)
    }

    #[cfg(test)]
    pub(super) fn verify_legacy_pkcs1(
        pkcs1_der: &[u8],
        challenge: &[u8],
        sig: &[u8],
    ) -> Result<(), String> {
        let comp = RsaComponents::from_pkcs1_der(pkcs1_der)?;
        let blob = build_full_private_blob(&comp)?;
        let alg = open_rsa_alg()?;
        let blob_type = wide("RSAFULLPRIVATEBLOB");
        let mut key_handle: BcryptKeyHandle = ptr::null_mut();
        let st = unsafe {
            BCryptImportKeyPair(
                alg.0,
                ptr::null_mut(),
                blob_type.as_ptr(),
                &mut key_handle,
                blob.as_ptr(),
                blob.len() as u32,
                0,
            )
        };
        if st < 0 || key_handle.is_null() {
            return Err(format!("导入测试公钥失败（0x{:08x}）", st as u32));
        }
        let key = KeyGuard(key_handle);
        let pkcs1_info = BcryptPkcs1PaddingInfo {
            psz_alg_id: ptr::null(),
        };
        let st = unsafe {
            BCryptVerifySignature(
                key.0,
                (&pkcs1_info as *const BcryptPkcs1PaddingInfo).cast::<c_void>(),
                challenge.as_ptr(),
                challenge.len() as u32,
                sig.as_ptr(),
                sig.len() as u32,
                BCRYPT_PAD_PKCS1,
            )
        };
        if st < 0 {
            return Err(format!("旧版 PKCS#1 v1.5 验签失败（0x{:08x}）", st as u32));
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod native_rsa {
    use super::*;
    use std::ffi::c_void;
    use std::ptr;

    type CFTypeRef = *const c_void;
    type CFAllocatorRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFDataRef = *const c_void;
    type CFErrorRef = *const c_void;
    type CFNumberRef = *const c_void;
    type CFStringRef = *const c_void;
    type SecKeyRef = *const c_void;

    const K_CF_NUMBER_SINT32_TYPE: isize = 3;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;
        fn CFRelease(cf: CFTypeRef);
        fn CFDictionaryCreate(
            allocator: CFAllocatorRef,
            keys: *const CFTypeRef,
            values: *const CFTypeRef,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFDictionaryRef;
        fn CFNumberCreate(
            allocator: CFAllocatorRef,
            the_type: isize,
            value_ptr: *const c_void,
        ) -> CFNumberRef;
        fn CFDataCreate(allocator: CFAllocatorRef, bytes: *const u8, length: isize) -> CFDataRef;
        fn CFDataGetLength(the_data: CFDataRef) -> isize;
        fn CFDataGetBytePtr(the_data: CFDataRef) -> *const u8;
    }

    #[link(name = "Security", kind = "framework")]
    extern "C" {
        static kSecAttrKeyType: CFStringRef;
        static kSecAttrKeyTypeRSA: CFStringRef;
        static kSecAttrKeySizeInBits: CFStringRef;
        static kSecAttrKeyClass: CFStringRef;
        static kSecAttrKeyClassPrivate: CFStringRef;
        static kSecKeyAlgorithmRSASignatureMessagePSSSHA512: CFStringRef;
        static kSecKeyAlgorithmRSASignatureDigestPKCS1v15Raw: CFStringRef;
        fn SecKeyCreateRandomKey(parameters: CFDictionaryRef, error: *mut CFErrorRef) -> SecKeyRef;
        fn SecKeyCreateWithData(
            key_data: CFDataRef,
            attributes: CFDictionaryRef,
            error: *mut CFErrorRef,
        ) -> SecKeyRef;
        fn SecKeyCopyExternalRepresentation(key: SecKeyRef, error: *mut CFErrorRef) -> CFDataRef;
        fn SecKeyCreateSignature(
            key: SecKeyRef,
            algorithm: CFStringRef,
            data_to_sign: CFDataRef,
            error: *mut CFErrorRef,
        ) -> CFDataRef;
    }

    struct CfGuard(CFTypeRef);
    impl Drop for CfGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CFRelease(self.0);
                }
            }
        }
    }

    fn cf_data_to_vec(data: CFDataRef) -> Vec<u8> {
        let len = unsafe { CFDataGetLength(data) }.max(0) as usize;
        if len == 0 {
            return Vec::new();
        }
        let ptr = unsafe { CFDataGetBytePtr(data) };
        unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec()
    }

    pub(super) fn generate_rsa_3072_pkcs1() -> Result<Vec<u8>, String> {
        let bits = RSA_KEY_BITS as i32;
        let bits_num = CfGuard(unsafe {
            CFNumberCreate(
                ptr::null(),
                K_CF_NUMBER_SINT32_TYPE,
                (&bits as *const i32).cast::<c_void>(),
            )
        });
        let keys = unsafe {
            [
                kSecAttrKeyType as CFTypeRef,
                kSecAttrKeySizeInBits as CFTypeRef,
            ]
        };
        let vals = unsafe { [kSecAttrKeyTypeRSA as CFTypeRef, bits_num.0] };
        let dict = CfGuard(unsafe {
            CFDictionaryCreate(
                ptr::null(),
                keys.as_ptr(),
                vals.as_ptr(),
                2,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            )
        });
        let mut err: CFErrorRef = ptr::null();
        let key = CfGuard(unsafe { SecKeyCreateRandomKey(dict.0, &mut err) });
        if !err.is_null() {
            unsafe {
                CFRelease(err);
            }
        }
        if key.0.is_null() {
            return Err("无法生成 HDC 3072 位 RSA 密钥".into());
        }
        let mut exp_err: CFErrorRef = ptr::null();
        let data = CfGuard(unsafe { SecKeyCopyExternalRepresentation(key.0, &mut exp_err) });
        if !exp_err.is_null() {
            unsafe {
                CFRelease(exp_err);
            }
        }
        if data.0.is_null() {
            return Err("无法导出 HDC RSA 私钥".into());
        }
        Ok(cf_data_to_vec(data.0))
    }

    pub(super) fn sign(
        pkcs1_der: &[u8],
        challenge: &[u8],
        mode: AuthVerifyMode,
    ) -> Result<Vec<u8>, String> {
        let key_data = CfGuard(unsafe {
            CFDataCreate(ptr::null(), pkcs1_der.as_ptr(), pkcs1_der.len() as isize)
        });
        let keys = unsafe { [kSecAttrKeyType as CFTypeRef, kSecAttrKeyClass as CFTypeRef] };
        let vals = unsafe {
            [
                kSecAttrKeyTypeRSA as CFTypeRef,
                kSecAttrKeyClassPrivate as CFTypeRef,
            ]
        };
        let dict = CfGuard(unsafe {
            CFDictionaryCreate(
                ptr::null(),
                keys.as_ptr(),
                vals.as_ptr(),
                2,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            )
        });
        let mut err: CFErrorRef = ptr::null();
        let key = CfGuard(unsafe { SecKeyCreateWithData(key_data.0, dict.0, &mut err) });
        if !err.is_null() {
            unsafe {
                CFRelease(err);
            }
        }
        if key.0.is_null() {
            return Err("无法加载 HDC RSA 私钥".into());
        }
        let msg = CfGuard(unsafe {
            CFDataCreate(ptr::null(), challenge.as_ptr(), challenge.len() as isize)
        });
        let algo = unsafe {
            match mode {
                AuthVerifyMode::Rsa3072Sha512 => kSecKeyAlgorithmRSASignatureMessagePSSSHA512,
                AuthVerifyMode::RsaEncrypt => kSecKeyAlgorithmRSASignatureDigestPKCS1v15Raw,
            }
        };
        let mut sign_err: CFErrorRef = ptr::null();
        let sig = CfGuard(unsafe { SecKeyCreateSignature(key.0, algo, msg.0, &mut sign_err) });
        if !sign_err.is_null() {
            unsafe {
                CFRelease(sign_err);
            }
        }
        if sig.0.is_null() {
            return Err("HDC RSA 签名失败".into());
        }
        Ok(cf_data_to_vec(sig.0))
    }
}

fn key_dir() -> Result<PathBuf, String> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .ok_or("找不到用户主目录，无法读取 HDC 密钥")?;
    Ok(PathBuf::from(home).join(RSA_PRIKEY_DIR))
}

fn host_name() -> String {
    #[cfg(windows)]
    {
        std::env::var("COMPUTERNAME").unwrap_or_else(|_| "xwx-deck".into())
    }
    #[cfg(not(windows))]
    {
        extern "C" {
            fn gethostname(name: *mut core::ffi::c_char, len: usize) -> core::ffi::c_int;
        }
        let mut buf = [0u8; 256];
        let rc = unsafe { gethostname(buf.as_mut_ptr() as *mut core::ffi::c_char, buf.len()) };
        if rc == 0 {
            let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            String::from_utf8_lossy(&buf[..len]).into_owned()
        } else {
            "xwx-deck".into()
        }
    }
}

fn load_or_generate_keys() -> Result<&'static HostKeys, String> {
    let res = HOST_KEYS.get_or_init(|| {
        let dir = key_dir()?;
        let pri_path = dir.join(RSA_PRIKEY_NAME);
        let pub_path = dir.join(format!("{RSA_PRIKEY_NAME}.pub"));
        let (pkcs1_der, public_pem) = if pri_path.exists() {
            let pri_pem = std::fs::read_to_string(&pri_path)
                .map_err(|e| format!("读取 HDC 私钥失败：{e}"))?;
            let pkcs1_der =
                pkcs1_from_pem(&pri_pem).map_err(|e| format!("解析 HDC 私钥失败：{e}"))?;
            let comp = RsaComponents::from_pkcs1_der(&pkcs1_der)?;
            let public_pem = if pub_path.exists() {
                let raw = std::fs::read_to_string(&pub_path)
                    .map_err(|e| format!("读取 HDC 公钥失败：{e}"))?;
                if is_valid_spki_pem(&raw) {
                    raw
                } else {
                    encode_pem("PUBLIC KEY", &comp.to_spki_der())
                }
            } else {
                encode_pem("PUBLIC KEY", &comp.to_spki_der())
            };
            (pkcs1_der, public_pem)
        } else {
            let pkcs1_der = native_rsa::generate_rsa_3072_pkcs1()?;
            let comp = RsaComponents::from_pkcs1_der(&pkcs1_der)?;
            let pri_pem = encode_pem("RSA PRIVATE KEY", &pkcs1_der);
            let public_pem = encode_pem("PUBLIC KEY", &comp.to_spki_der());
            std::fs::create_dir_all(&dir).map_err(|e| format!("创建 .harmony 目录失败：{e}"))?;
            write_private_key_file(&pri_path, pri_pem.as_bytes())?;
            std::fs::write(&pub_path, public_pem.as_bytes())
                .map_err(|e| format!("写入 HDC 公钥失败：{e}"))?;
            (pkcs1_der, public_pem)
        };
        Ok(HostKeys {
            pkcs1_der,
            public_pem,
            hostname: host_name(),
        })
    });
    res.as_ref().map_err(Clone::clone)
}

fn write_private_key_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).write(true).truncate(true).mode(0o600);
        let mut f = opts
            .open(path)
            .map_err(|e| format!("写入 HDC 私钥失败：{e}"))?;
        f.write_all(bytes)
            .map_err(|e| format!("写入 HDC 私钥失败：{e}"))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, bytes).map_err(|e| format!("写入 HDC 私钥失败：{e}"))
    }
}

fn host_public_key_info() -> Result<String, String> {
    let keys = load_or_generate_keys()?;
    Ok(format!(
        "{}{}{}",
        keys.hostname, PUBKEY_SEPARATOR, keys.public_pem
    ))
}

fn sign_challenge(challenge: &str, mode: AuthVerifyMode) -> Result<String, String> {
    let keys = load_or_generate_keys()?;
    let bytes = native_rsa::sign(&keys.pkcs1_der, challenge.as_bytes(), mode)?;
    Ok(STANDARD.encode(bytes))
}

// ============================================================================
// 外部 HDC 服务客户端（优先复用已运行的 DevEco Studio / 官方 hdc 服务）
// ============================================================================

fn external_server_port() -> u16 {
    std::env::var("OHOS_HDC_SERVER_PORT")
        .or_else(|_| std::env::var("HDC_SERVER_PORT"))
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|&p| p > 0)
        .unwrap_or(SERVER_DEFAULT_PORT)
}

async fn external_server_exchange(
    connect_key: &str,
    command: &str,
    limit: Duration,
) -> Option<Result<Vec<u8>, String>> {
    let port = external_server_port();
    let mut stream = match timeout(
        Duration::from_millis(350),
        TcpStream::connect(("127.0.0.1", port)),
    )
    .await
    {
        Ok(Ok(s)) => s,
        _ => return None,
    };
    // 48 字节 HDC client-server 握手：[4B BE len=44]["OHOS HDC"][4B 0][32B connect_key]
    let mut hs = [0u8; 48];
    hs[0..4].copy_from_slice(&44u32.to_be_bytes());
    hs[4..12].copy_from_slice(HANDSHAKE_MESSAGE.as_bytes());
    let key_bytes = connect_key.as_bytes();
    let copy_len = key_bytes.len().min(32);
    hs[16..16 + copy_len].copy_from_slice(&key_bytes[..copy_len]);

    let exchange = async {
        stream.write_all(&hs).await.map_err(|e| e.to_string())?;
        let mut echo = [0u8; 48];
        stream
            .read_exact(&mut echo)
            .await
            .map_err(|e| format!("外部 HDC 服务握手失败：{e}"))?;
        if &echo[4..12] != HANDSHAKE_MESSAGE.as_bytes() {
            return Err("非标准 HDC 服务".into());
        }
        let mut cmd_bytes = command.as_bytes().to_vec();
        cmd_bytes.push(0);
        stream
            .write_all(&(cmd_bytes.len() as u32).to_be_bytes())
            .await
            .map_err(|e| e.to_string())?;
        stream
            .write_all(&cmd_bytes)
            .await
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        loop {
            let mut len_buf = [0u8; 4];
            match stream.read_exact(&mut len_buf).await {
                Ok(_) => {
                    let n = u32::from_be_bytes(len_buf) as usize;
                    if n == 0 {
                        continue;
                    }
                    if n > HDC_BUF_MAX_SIZE {
                        return Err("外部 HDC 服务返回长度异常".into());
                    }
                    let mut chunk = vec![0u8; n];
                    stream
                        .read_exact(&mut chunk)
                        .await
                        .map_err(|e| format!("读取外部 HDC 服务响应失败：{e}"))?;
                    out.extend_from_slice(&chunk);
                }
                Err(e) if e.kind() == ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(format!("外部 HDC 服务通信中断：{e}")),
            }
        }
        Ok(out)
    };
    Some(
        timeout(limit, exchange)
            .await
            .map_err(|_| "外部 HDC 服务响应超时".to_owned())
            .and_then(|r| r),
    )
}

fn parse_external_targets(raw: &str) -> Vec<HdcTarget> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("[Empty]") {
            continue;
        }
        let cols: Vec<&str> = trimmed.split_whitespace().collect();
        if cols.is_empty() {
            continue;
        }
        let key = cols[0].to_owned();
        let wifi = cols.get(1).is_some_and(|c| c.eq_ignore_ascii_case("TCP")) || key.contains(':');
        let status = match cols.get(2).map(|s| s.to_ascii_lowercase()).as_deref() {
            Some("connected") => "online",
            Some("unauthorized") => "unauthorized",
            Some("ready") => "unauthorized",
            Some("offline") => "offline",
            _ if cols.len() == 1 => "online",
            _ => "offline",
        }
        .to_owned();
        out.push(HdcTarget {
            connect_key: key,
            wifi,
            status,
            auth_denied: false,
            dev_name: String::new(),
            version: String::new(),
        });
    }
    out
}

// ============================================================================
// 原生 USB（Windows 直接 WinUSB FFI / macOS nusb IOKit）与 TCP 传输层
// ============================================================================

#[cfg(windows)]
mod usb_io {
    use super::*;
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, Ordering};

    type Handle = *mut c_void;
    type HDevInfo = *mut c_void;
    type HKey = *mut c_void;
    type WinUsbHandleRaw = *mut c_void;
    type Bool = i32;

    const INVALID_HANDLE_VALUE: Handle = (-1isize) as Handle;
    const DIGCF_PRESENT: u32 = 0x0000_0002;
    const DIGCF_ALLCLASSES: u32 = 0x0000_0004;
    const DICS_FLAG_GLOBAL: u32 = 0x0000_0001;
    const DIREG_DEV: u32 = 0x0000_0001;
    const KEY_READ: u32 = 0x0002_0019;
    const SPDRP_DEVICEDESC: u32 = 0;
    const SPDRP_HARDWAREID: u32 = 1;
    const SPDRP_COMPATIBLEIDS: u32 = 2;
    const SPDRP_SERVICE: u32 = 4;
    const SPDRP_FRIENDLYNAME: u32 = 12;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
    const ERROR_IO_PENDING: u32 = 997;
    const ERROR_OPERATION_ABORTED: u32 = 995;
    const ERROR_DEVICE_NOT_CONNECTED: u32 = 1167;
    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_TIMEOUT: u32 = 258;
    const INFINITE: u32 = 0xFFFF_FFFF;
    const USBD_PIPE_TYPE_BULK: u32 = 2;
    const AUTO_CLEAR_STALL: u32 = 0x02;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const GUID_DEVINTERFACE_USB_DEVICE: Guid = Guid {
        data1: 0xA5DC_BF10,
        data2: 0x6530,
        data3: 0x11D2,
        data4: [0x90, 0x1F, 0x00, 0xC0, 0x4F, 0xB9, 0x51, 0xED],
    };

    #[repr(C)]
    struct SpDevinfoData {
        cb_size: u32,
        class_guid: Guid,
        dev_inst: u32,
        reserved: usize,
    }

    #[repr(C, packed)]
    struct UsbInterfaceDescriptor {
        b_length: u8,
        b_descriptor_type: u8,
        b_interface_number: u8,
        b_alternate_setting: u8,
        b_num_endpoints: u8,
        b_interface_class: u8,
        b_interface_sub_class: u8,
        b_interface_protocol: u8,
        i_interface: u8,
    }

    #[repr(C)]
    struct WinUsbPipeInformation {
        pipe_type: u32,
        pipe_id: u8,
        maximum_packet_size: u16,
        interval: u8,
    }

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: Handle,
    }

    #[link(name = "setupapi")]
    extern "system" {
        fn SetupDiGetClassDevsW(
            class_guid: *const Guid,
            enumerator: *const u16,
            hwnd_parent: Handle,
            flags: u32,
        ) -> HDevInfo;
        fn SetupDiDestroyDeviceInfoList(device_info_set: HDevInfo) -> Bool;
        fn SetupDiEnumDeviceInfo(
            device_info_set: HDevInfo,
            member_index: u32,
            device_info_data: *mut SpDevinfoData,
        ) -> Bool;
        fn SetupDiGetDeviceRegistryPropertyW(
            device_info_set: HDevInfo,
            device_info_data: *const SpDevinfoData,
            property: u32,
            property_reg_data_type: *mut u32,
            property_buffer: *mut u8,
            property_buffer_size: u32,
            required_size: *mut u32,
        ) -> Bool;
        fn SetupDiGetDeviceInstanceIdW(
            device_info_set: HDevInfo,
            device_info_data: *const SpDevinfoData,
            device_instance_id: *mut u16,
            device_instance_id_size: u32,
            required_size: *mut u32,
        ) -> Bool;
        fn SetupDiOpenDevRegKey(
            device_info_set: HDevInfo,
            device_info_data: *mut SpDevinfoData,
            scope: u32,
            hw_profile: u32,
            key_type: u32,
            sam_desired: u32,
        ) -> HKey;
    }

    #[link(name = "cfgmgr32")]
    extern "system" {
        fn CM_Get_Parent(pdn_dev_inst: *mut u32, dn_dev_inst: u32, ul_flags: u32) -> u32;
        fn CM_Get_Device_IDW(
            dn_dev_inst: u32,
            buffer: *mut u16,
            buffer_len: u32,
            ul_flags: u32,
        ) -> u32;
        fn CM_Get_Device_Interface_List_SizeW(
            pul_len: *mut u32,
            interface_class_guid: *const Guid,
            p_device_id: *const u16,
            ul_flags: u32,
        ) -> u32;
        fn CM_Get_Device_Interface_ListW(
            interface_class_guid: *const Guid,
            p_device_id: *const u16,
            buffer: *mut u16,
            buffer_len: u32,
            ul_flags: u32,
        ) -> u32;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn RegQueryValueExW(
            h_key: HKey,
            lp_value_name: *const u16,
            lp_reserved: *mut u32,
            lp_type: *mut u32,
            lp_data: *mut u8,
            lpcb_data: *mut u32,
        ) -> i32;
        fn RegCloseKey(h_key: HKey) -> i32;
    }

    #[link(name = "winusb")]
    extern "system" {
        fn WinUsb_Initialize(device_handle: Handle, interface_handle: *mut WinUsbHandleRaw)
            -> Bool;
        fn WinUsb_Free(interface_handle: WinUsbHandleRaw) -> Bool;
        fn WinUsb_QueryInterfaceSettings(
            interface_handle: WinUsbHandleRaw,
            alternate_interface_number: u8,
            usb_alt_interface_descriptor: *mut UsbInterfaceDescriptor,
        ) -> Bool;
        fn WinUsb_QueryPipe(
            interface_handle: WinUsbHandleRaw,
            alternate_interface_number: u8,
            pipe_index: u8,
            pipe_information: *mut WinUsbPipeInformation,
        ) -> Bool;
        fn WinUsb_SetPipePolicy(
            interface_handle: WinUsbHandleRaw,
            pipe_id: u8,
            policy_type: u32,
            value_length: u32,
            value: *const c_void,
        ) -> Bool;
        fn WinUsb_ReadPipe(
            interface_handle: WinUsbHandleRaw,
            pipe_id: u8,
            buffer: *mut u8,
            buffer_length: u32,
            length_transferred: *mut u32,
            overlapped: *mut Overlapped,
        ) -> Bool;
        fn WinUsb_WritePipe(
            interface_handle: WinUsbHandleRaw,
            pipe_id: u8,
            buffer: *const u8,
            buffer_length: u32,
            length_transferred: *mut u32,
            overlapped: *mut Overlapped,
        ) -> Bool;
        fn WinUsb_GetOverlappedResult(
            interface_handle: WinUsbHandleRaw,
            lp_overlapped: *mut Overlapped,
            lp_number_of_bytes_transferred: *mut u32,
            b_wait: Bool,
        ) -> Bool;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *const c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: Handle,
        ) -> Handle;
        fn CloseHandle(h_object: Handle) -> Bool;
        fn CreateEventW(
            lp_event_attributes: *const c_void,
            b_manual_reset: Bool,
            b_initial_state: Bool,
            lp_name: *const u16,
        ) -> Handle;
        fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: u32) -> u32;
        fn CancelIoEx(h_file: Handle, lp_overlapped: *const Overlapped) -> Bool;
        fn GetLastError() -> u32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn parse_guid(raw: &str) -> Option<Guid> {
        let s = raw.trim().trim_matches('{').trim_matches('}');
        let parts: Vec<&str> = s.split('-').collect();
        if parts.len() != 5 {
            return None;
        }
        let d1 = u32::from_str_radix(parts[0], 16).ok()?;
        let d2 = u16::from_str_radix(parts[1], 16).ok()?;
        let d3 = u16::from_str_radix(parts[2], 16).ok()?;
        let p4 = parts[3];
        let p5 = parts[4];
        if p4.len() != 4 || p5.len() != 12 {
            return None;
        }
        let mut d4 = [0u8; 8];
        for i in 0..2 {
            d4[i] = u8::from_str_radix(&p4[i * 2..i * 2 + 2], 16).ok()?;
        }
        for i in 0..6 {
            d4[2 + i] = u8::from_str_radix(&p5[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(Guid {
            data1: d1,
            data2: d2,
            data3: d3,
            data4: d4,
        })
    }

    fn decode_multi_sz(bytes: &[u8]) -> Vec<String> {
        let words: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        words
            .split(|&w| w == 0)
            .filter(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .collect()
    }

    fn get_reg_prop_strings(set: HDevInfo, info: &SpDevinfoData, prop: u32) -> Vec<String> {
        let mut needed = 0u32;
        let mut ty = 0u32;
        unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                set,
                info,
                prop,
                &mut ty,
                ptr::null_mut(),
                0,
                &mut needed,
            );
        }
        if needed == 0 || needed > 65536 {
            return Vec::new();
        }
        let mut buf = vec![0u8; needed as usize];
        let ok = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                set,
                info,
                prop,
                &mut ty,
                buf.as_mut_ptr(),
                needed,
                &mut needed,
            )
        };
        if ok == 0 {
            return Vec::new();
        }
        decode_multi_sz(&buf[..needed as usize])
    }

    fn get_instance_id(set: HDevInfo, info: &SpDevinfoData) -> Option<String> {
        let mut buf = vec![0u16; 512];
        let mut req = 0u32;
        let ok = unsafe {
            SetupDiGetDeviceInstanceIdW(set, info, buf.as_mut_ptr(), buf.len() as u32, &mut req)
        };
        if ok == 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }

    fn get_parent_instance_id(dev_inst: u32) -> Option<String> {
        let mut parent = 0u32;
        if unsafe { CM_Get_Parent(&mut parent, dev_inst, 0) } != 0 {
            return None;
        }
        let mut buf = vec![0u16; 512];
        if unsafe { CM_Get_Device_IDW(parent, buf.as_mut_ptr(), buf.len() as u32, 0) } != 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }

    fn serial_from_instance(instance: &str) -> Option<String> {
        let serial = instance.split('\\').nth(2)?.trim();
        if serial.is_empty() || serial.contains('&') {
            return None;
        }
        Some(serial.to_owned())
    }

    fn query_device_interface_guids(set: HDevInfo, info: &mut SpDevinfoData) -> Vec<Guid> {
        let mut out = Vec::new();
        let hkey =
            unsafe { SetupDiOpenDevRegKey(set, info, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ) };
        if !hkey.is_null() && hkey != INVALID_HANDLE_VALUE {
            for name in ["DeviceInterfaceGUIDs", "DeviceInterfaceGUID"] {
                let wname = wide(name);
                let mut len = 0u32;
                let mut ty = 0u32;
                let rc = unsafe {
                    RegQueryValueExW(
                        hkey,
                        wname.as_ptr(),
                        ptr::null_mut(),
                        &mut ty,
                        ptr::null_mut(),
                        &mut len,
                    )
                };
                if rc == 0 && len > 0 && len <= 8192 {
                    let mut buf = vec![0u8; len as usize];
                    let rc2 = unsafe {
                        RegQueryValueExW(
                            hkey,
                            wname.as_ptr(),
                            ptr::null_mut(),
                            &mut ty,
                            buf.as_mut_ptr(),
                            &mut len,
                        )
                    };
                    if rc2 == 0 {
                        for s in decode_multi_sz(&buf[..len as usize]) {
                            if let Some(g) = parse_guid(&s) {
                                out.push(g);
                            }
                        }
                    }
                }
            }
            unsafe {
                RegCloseKey(hkey);
            }
        }
        out.push(GUID_DEVINTERFACE_USB_DEVICE);
        out
    }

    fn find_interface_path(instance_id: &str, guids: &[Guid]) -> Option<String> {
        let inst_w = wide(instance_id);
        for guid in guids {
            let mut len = 0u32;
            let rc =
                unsafe { CM_Get_Device_Interface_List_SizeW(&mut len, guid, inst_w.as_ptr(), 0) };
            if rc != 0 || len <= 1 || len > 32768 {
                continue;
            }
            let mut buf = vec![0u16; len as usize];
            let rc2 = unsafe {
                CM_Get_Device_Interface_ListW(guid, inst_w.as_ptr(), buf.as_mut_ptr(), len, 0)
            };
            if rc2 != 0 {
                continue;
            }
            if let Some(first) = buf.split(|&c| c == 0).find(|s| !s.is_empty()) {
                return Some(String::from_utf16_lossy(first));
            }
        }
        None
    }

    #[derive(Clone, Debug)]
    pub(super) struct UsbCandidate {
        pub(super) serial: String,
        device_path: String,
    }

    struct SharedWinUsb {
        file: Handle,
        winusb: WinUsbHandleRaw,
        closed: AtomicBool,
    }
    unsafe impl Send for SharedWinUsb {}
    unsafe impl Sync for SharedWinUsb {}

    impl SharedWinUsb {
        fn cancel(&self) {
            self.closed.store(true, Ordering::SeqCst);
            unsafe {
                CancelIoEx(self.file, ptr::null());
            }
        }
    }

    impl Drop for SharedWinUsb {
        fn drop(&mut self) {
            unsafe {
                if !self.winusb.is_null() {
                    WinUsb_Free(self.winusb);
                }
                if !self.file.is_null() && self.file != INVALID_HANDLE_VALUE {
                    CloseHandle(self.file);
                }
            }
        }
    }

    pub(super) struct UsbIn {
        dev: Arc<SharedWinUsb>,
        pipe_id: u8,
    }

    impl Drop for UsbIn {
        fn drop(&mut self) {
            self.dev.cancel();
        }
    }

    pub(super) struct UsbOut {
        dev: Arc<SharedWinUsb>,
        pipe_id: u8,
    }

    pub(super) struct UsbCloser {
        dev: Arc<SharedWinUsb>,
    }

    impl UsbCloser {
        pub(super) fn cancel(&self) {
            self.dev.cancel();
        }
    }

    pub(super) struct OpenedUsb {
        pub(super) ep_in: UsbIn,
        pub(super) ep_out: UsbOut,
        pub(super) closer: UsbCloser,
        pub(super) max_packet_out: usize,
        pub(super) max_packet_in: usize,
        pub(super) read_buf: VecDeque<u8>,
    }

    struct EventGuard(Handle);
    impl Drop for EventGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    impl UsbOut {
        pub(super) async fn write_bulk(&mut self, data: &[u8], limit: Duration) -> io::Result<()> {
            let dev = self.dev.clone();
            let pipe_id = self.pipe_id;
            let payload = data.to_vec();
            tokio::task::spawn_blocking(move || {
                if dev.closed.load(Ordering::SeqCst) {
                    return Err(Error::new(ErrorKind::ConnectionAborted, "USB 已关闭"));
                }
                let ev_handle = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
                if ev_handle.is_null() {
                    return Err(Error::other("创建 WinUSB 写入事件失败"));
                }
                let _ev = EventGuard(ev_handle);
                let mut ov = Overlapped {
                    internal: 0,
                    internal_high: 0,
                    offset: 0,
                    offset_high: 0,
                    h_event: ev_handle,
                };
                let mut written = 0u32;
                let ok = unsafe {
                    WinUsb_WritePipe(
                        dev.winusb,
                        pipe_id,
                        payload.as_ptr(),
                        payload.len() as u32,
                        &mut written,
                        &mut ov,
                    )
                };
                if ok == 0 {
                    let err = unsafe { GetLastError() };
                    if err != ERROR_IO_PENDING {
                        return Err(Error::from_raw_os_error(err as i32));
                    }
                    let ms = limit.as_millis().min(u128::from(INFINITE - 1)) as u32;
                    match unsafe { WaitForSingleObject(ev_handle, ms) } {
                        WAIT_OBJECT_0 => {
                            let res = unsafe {
                                WinUsb_GetOverlappedResult(dev.winusb, &mut ov, &mut written, 1)
                            };
                            if res == 0 {
                                let e = unsafe { GetLastError() };
                                return Err(Error::from_raw_os_error(e as i32));
                            }
                        }
                        WAIT_TIMEOUT => {
                            unsafe {
                                CancelIoEx(dev.file, &ov);
                                WinUsb_GetOverlappedResult(dev.winusb, &mut ov, &mut written, 1);
                            }
                            return Err(Error::new(ErrorKind::TimedOut, "USB 写入超时"));
                        }
                        _ => return Err(Error::other("等待 WinUSB 写入失败")),
                    }
                }
                Ok(())
            })
            .await
            .map_err(Error::other)?
        }
    }

    impl UsbIn {
        pub(super) async fn read_chunk(
            &mut self,
            max_packet_in: usize,
            req_len: usize,
            limit: Option<Duration>,
        ) -> io::Result<Vec<u8>> {
            let dev = self.dev.clone();
            let pipe_id = self.pipe_id;
            let aligned = req_len.max(max_packet_in).div_ceil(max_packet_in) * max_packet_in;
            tokio::task::spawn_blocking(move || {
                if dev.closed.load(Ordering::SeqCst) {
                    return Err(Error::new(ErrorKind::ConnectionAborted, "USB 已关闭"));
                }
                let ev_handle = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
                if ev_handle.is_null() {
                    return Err(Error::other("创建 WinUSB 读取事件失败"));
                }
                let _ev = EventGuard(ev_handle);
                let mut ov = Overlapped {
                    internal: 0,
                    internal_high: 0,
                    offset: 0,
                    offset_high: 0,
                    h_event: ev_handle,
                };
                let mut buf = vec![0u8; aligned];
                let mut transferred = 0u32;
                let ok = unsafe {
                    WinUsb_ReadPipe(
                        dev.winusb,
                        pipe_id,
                        buf.as_mut_ptr(),
                        buf.len() as u32,
                        &mut transferred,
                        &mut ov,
                    )
                };
                if ok == 0 {
                    let err = unsafe { GetLastError() };
                    if err != ERROR_IO_PENDING {
                        return Err(match err {
                            ERROR_DEVICE_NOT_CONNECTED => {
                                Error::new(ErrorKind::NotConnected, "鸿蒙 USB 设备已断开")
                            }
                            ERROR_OPERATION_ABORTED => {
                                Error::new(ErrorKind::ConnectionAborted, "USB 读取已取消")
                            }
                            _ => Error::from_raw_os_error(err as i32),
                        });
                    }
                    let deadline = limit.map(|d| Instant::now() + d);
                    loop {
                        let wait_ms = match deadline {
                            Some(dl) => {
                                let rem = dl.saturating_duration_since(Instant::now());
                                if rem.is_zero() {
                                    unsafe {
                                        CancelIoEx(dev.file, &ov);
                                        WinUsb_GetOverlappedResult(
                                            dev.winusb,
                                            &mut ov,
                                            &mut transferred,
                                            1,
                                        );
                                    }
                                    return Err(Error::new(ErrorKind::TimedOut, "USB 读取超时"));
                                }
                                rem.as_millis().min(500) as u32
                            }
                            None => 500,
                        };
                        match unsafe { WaitForSingleObject(ev_handle, wait_ms) } {
                            WAIT_OBJECT_0 => {
                                let res = unsafe {
                                    WinUsb_GetOverlappedResult(
                                        dev.winusb,
                                        &mut ov,
                                        &mut transferred,
                                        1,
                                    )
                                };
                                if res == 0 {
                                    let e = unsafe { GetLastError() };
                                    return Err(match e {
                                        ERROR_DEVICE_NOT_CONNECTED => Error::new(
                                            ErrorKind::NotConnected,
                                            "鸿蒙 USB 设备已断开",
                                        ),
                                        ERROR_OPERATION_ABORTED => Error::new(
                                            ErrorKind::ConnectionAborted,
                                            "USB 读取已取消",
                                        ),
                                        _ => Error::from_raw_os_error(e as i32),
                                    });
                                }
                                break;
                            }
                            WAIT_TIMEOUT => {
                                if dev.closed.load(Ordering::SeqCst) {
                                    unsafe {
                                        CancelIoEx(dev.file, &ov);
                                        WinUsb_GetOverlappedResult(
                                            dev.winusb,
                                            &mut ov,
                                            &mut transferred,
                                            1,
                                        );
                                    }
                                    return Err(Error::new(
                                        ErrorKind::ConnectionAborted,
                                        "USB 读取已取消",
                                    ));
                                }
                            }
                            _ => return Err(Error::other("等待 WinUSB 读取失败")),
                        }
                    }
                }
                buf.truncate(transferred as usize);
                Ok(buf)
            })
            .await
            .map_err(Error::other)?
        }
    }

    pub(super) async fn scan_usb_hdc_devices(
        _skip_serials: &std::collections::HashSet<String>,
    ) -> Vec<UsbCandidate> {
        tokio::task::spawn_blocking(scan_blocking)
            .await
            .unwrap_or_default()
    }

    fn scan_blocking() -> Vec<UsbCandidate> {
        let usb_enum = wide("USB");
        let set = unsafe {
            SetupDiGetClassDevsW(
                ptr::null(),
                usb_enum.as_ptr(),
                ptr::null_mut(),
                DIGCF_PRESENT | DIGCF_ALLCLASSES,
            )
        };
        if set.is_null() || set == INVALID_HANDLE_VALUE {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut index = 0u32;
        loop {
            let mut info = SpDevinfoData {
                cb_size: std::mem::size_of::<SpDevinfoData>() as u32,
                class_guid: Guid {
                    data1: 0,
                    data2: 0,
                    data3: 0,
                    data4: [0; 8],
                },
                dev_inst: 0,
                reserved: 0,
            };
            if unsafe { SetupDiEnumDeviceInfo(set, index, &mut info) } == 0 {
                break;
            }
            index += 1;

            let services = get_reg_prop_strings(set, &info, SPDRP_SERVICE);
            if !services.iter().any(|s| s.eq_ignore_ascii_case("winusb")) {
                continue;
            }
            let compat = get_reg_prop_strings(set, &info, SPDRP_COMPATIBLEIDS);
            let is_hdc_class = compat.iter().any(|s| {
                s.to_ascii_lowercase()
                    .contains("class_ff&subclass_50&prot_01")
            });
            let is_named_hdc = if !is_hdc_class {
                let hw = get_reg_prop_strings(set, &info, SPDRP_HARDWAREID);
                let friendly = get_reg_prop_strings(set, &info, SPDRP_FRIENDLYNAME);
                let desc = get_reg_prop_strings(set, &info, SPDRP_DEVICEDESC);
                hw.iter()
                    .any(|s| s.to_ascii_uppercase().contains("VID_12D1"))
                    && friendly
                        .iter()
                        .chain(desc.iter())
                        .any(|s| s.to_ascii_uppercase().contains("HDC"))
            } else {
                false
            };
            if !is_hdc_class && !is_named_hdc {
                continue;
            }

            let Some(instance_id) = get_instance_id(set, &info) else {
                continue;
            };
            let serial = if instance_id.to_ascii_uppercase().contains("&MI_") {
                get_parent_instance_id(info.dev_inst)
                    .and_then(|p| serial_from_instance(&p))
                    .or_else(|| serial_from_instance(&instance_id))
            } else {
                serial_from_instance(&instance_id)
            };
            let Some(serial) = serial else {
                continue;
            };
            if !seen.insert(serial.clone()) {
                continue;
            }
            let guids = query_device_interface_guids(set, &mut info);
            if let Some(device_path) = find_interface_path(&instance_id, &guids) {
                out.push(UsbCandidate {
                    serial,
                    device_path,
                });
            }
        }
        unsafe {
            SetupDiDestroyDeviceInfoList(set);
        }
        out
    }

    pub(super) async fn open_usb_hdc(candidate: &UsbCandidate) -> Result<OpenedUsb, String> {
        let path = candidate.device_path.clone();
        tokio::task::spawn_blocking(move || open_blocking(&path))
            .await
            .map_err(|e| e.to_string())?
    }

    fn open_blocking(path: &str) -> Result<OpenedUsb, String> {
        let wpath = wide(path);
        let file = unsafe {
            CreateFileW(
                wpath.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                ptr::null_mut(),
            )
        };
        if file.is_null() || file == INVALID_HANDLE_VALUE {
            let err = unsafe { GetLastError() };
            return Err(format!(
                "无法打开鸿蒙 USB 设备（可能正被 DevEco Studio 或其他 hdc 占用，错误码 {err}）"
            ));
        }
        let mut winusb: WinUsbHandleRaw = ptr::null_mut();
        if unsafe { WinUsb_Initialize(file, &mut winusb) } == 0 || winusb.is_null() {
            let err = unsafe { GetLastError() };
            unsafe {
                CloseHandle(file);
            }
            return Err(format!("初始化鸿蒙 WinUSB 接口失败（错误码 {err}）"));
        }
        let dev = Arc::new(SharedWinUsb {
            file,
            winusb,
            closed: AtomicBool::new(false),
        });
        let mut iface_desc = UsbInterfaceDescriptor {
            b_length: 0,
            b_descriptor_type: 0,
            b_interface_number: 0,
            b_alternate_setting: 0,
            b_num_endpoints: 0,
            b_interface_class: 0,
            b_interface_sub_class: 0,
            b_interface_protocol: 0,
            i_interface: 0,
        };
        if unsafe { WinUsb_QueryInterfaceSettings(dev.winusb, 0, &mut iface_desc) } == 0 {
            return Err("无法读取鸿蒙 USB 接口描述符".into());
        }
        if iface_desc.b_interface_class != HARMONY_USB_CLASS
            || iface_desc.b_interface_sub_class != HARMONY_USB_SUBCLASS
            || iface_desc.b_interface_protocol != HARMONY_USB_PROTOCOL
        {
            return Err("该 USB 接口不是鸿蒙 HDC 调试接口".into());
        }
        let mut ep_in: Option<(u8, usize)> = None;
        let mut ep_out: Option<(u8, usize)> = None;
        for idx in 0..iface_desc.b_num_endpoints {
            let mut pipe = WinUsbPipeInformation {
                pipe_type: 0,
                pipe_id: 0,
                maximum_packet_size: 0,
                interval: 0,
            };
            if unsafe { WinUsb_QueryPipe(dev.winusb, 0, idx, &mut pipe) } == 0 {
                continue;
            }
            if pipe.pipe_type != USBD_PIPE_TYPE_BULK {
                continue;
            }
            let mps = usize::from(pipe.maximum_packet_size).max(512);
            if (pipe.pipe_id & 0x80) != 0 {
                ep_in = Some((pipe.pipe_id, mps));
            } else {
                ep_out = Some((pipe.pipe_id, mps));
            }
        }
        let (Some((in_id, in_mps)), Some((out_id, out_mps))) = (ep_in, ep_out) else {
            return Err("未找到鸿蒙 HDC Bulk 端点".into());
        };
        let enable: u8 = 1;
        unsafe {
            WinUsb_SetPipePolicy(
                dev.winusb,
                in_id,
                AUTO_CLEAR_STALL,
                1,
                (&enable as *const u8).cast::<c_void>(),
            );
            WinUsb_SetPipePolicy(
                dev.winusb,
                out_id,
                AUTO_CLEAR_STALL,
                1,
                (&enable as *const u8).cast::<c_void>(),
            );
        }
        Ok(OpenedUsb {
            ep_in: UsbIn {
                dev: dev.clone(),
                pipe_id: in_id,
            },
            ep_out: UsbOut {
                dev: dev.clone(),
                pipe_id: out_id,
            },
            closer: UsbCloser { dev },
            max_packet_out: out_mps,
            max_packet_in: in_mps,
            read_buf: VecDeque::with_capacity(65536),
        })
    }
}

#[cfg(target_os = "macos")]
mod usb_io {
    use super::*;

    #[derive(Clone, Debug)]
    pub(super) struct UsbCandidate {
        pub(super) serial: String,
        info: DeviceInfo,
        interface_hint: Option<u8>,
    }

    pub(super) struct UsbIn {
        ep_in: Endpoint<Bulk, In>,
    }

    pub(super) struct UsbOut {
        _interface: Interface,
        ep_out: Endpoint<Bulk, Out>,
    }

    pub(super) struct UsbCloser;

    impl UsbCloser {
        pub(super) fn cancel(&self) {}
    }

    pub(super) struct OpenedUsb {
        pub(super) ep_in: UsbIn,
        pub(super) ep_out: UsbOut,
        pub(super) closer: UsbCloser,
        pub(super) max_packet_out: usize,
        pub(super) max_packet_in: usize,
        pub(super) read_buf: VecDeque<u8>,
    }

    impl UsbOut {
        pub(super) async fn write_bulk(&mut self, data: &[u8], limit: Duration) -> io::Result<()> {
            self.ep_out.submit(data.to_vec().into());
            match timeout(limit, self.ep_out.next_complete()).await {
                Ok(comp) => {
                    comp.status.map_err(io::Error::from)?;
                    Ok(())
                }
                Err(_) => {
                    self.ep_out.cancel_all();
                    let _ = timeout(Duration::from_millis(500), self.ep_out.next_complete()).await;
                    Err(Error::new(ErrorKind::TimedOut, "USB 写入超时"))
                }
            }
        }
    }

    impl UsbIn {
        pub(super) async fn read_chunk(
            &mut self,
            max_packet_in: usize,
            req_len: usize,
            limit: Option<Duration>,
        ) -> io::Result<Vec<u8>> {
            let aligned = req_len.max(max_packet_in).div_ceil(max_packet_in) * max_packet_in;
            self.ep_in.submit(Buffer::new(aligned));
            let comp = if let Some(dur) = limit {
                match timeout(dur, self.ep_in.next_complete()).await {
                    Ok(c) => c,
                    Err(_) => {
                        self.ep_in.cancel_all();
                        let _ =
                            timeout(Duration::from_millis(500), self.ep_in.next_complete()).await;
                        return Err(Error::new(ErrorKind::TimedOut, "USB 读取超时"));
                    }
                }
            } else {
                self.ep_in.next_complete().await
            };
            match comp.status {
                Ok(()) => Ok(comp.buffer[..comp.actual_len].to_vec()),
                Err(TransferError::Disconnected) => {
                    Err(Error::new(ErrorKind::NotConnected, "鸿蒙 USB 设备已断开"))
                }
                Err(e) => Err(io::Error::from(e)),
            }
        }
    }

    fn has_hdc_interface_info(info: &DeviceInfo) -> Option<u8> {
        for iface in info.interfaces() {
            if iface.class() == HARMONY_USB_CLASS
                && iface.subclass() == HARMONY_USB_SUBCLASS
                && iface.protocol() == HARMONY_USB_PROTOCOL
            {
                return Some(iface.interface_number());
            }
        }
        if info.class() == HARMONY_USB_CLASS
            && info.subclass() == HARMONY_USB_SUBCLASS
            && info.protocol() == HARMONY_USB_PROTOCOL
        {
            return Some(0);
        }
        None
    }

    fn might_be_unenumerated_hdc(info: &DeviceInfo) -> bool {
        if info.interfaces().next().is_some() {
            return false;
        }
        if info.vendor_id() == 0x12D1 {
            return true;
        }
        info.product_string()
            .is_some_and(|p| p.to_ascii_uppercase().contains("HDC"))
    }

    pub(super) async fn scan_usb_hdc_devices(
        skip_serials: &std::collections::HashSet<String>,
    ) -> Vec<UsbCandidate> {
        let Ok(list) = nusb::list_devices().await else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for info in list {
            let hint = has_hdc_interface_info(&info);
            if hint.is_none() && !might_be_unenumerated_hdc(&info) {
                continue;
            }
            if let Some(serial) = info
                .serial_number()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if skip_serials.contains(serial) {
                    out.push(UsbCandidate {
                        serial: serial.to_owned(),
                        info,
                        interface_hint: hint,
                    });
                    continue;
                }
            }
            let serial = match info
                .serial_number()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(s) => s.to_owned(),
                None => match info.get_serial_number_string().await {
                    Ok(Some(s)) if !s.trim().is_empty() => s.trim().to_owned(),
                    _ => continue,
                },
            };
            if hint.is_some() {
                out.push(UsbCandidate {
                    serial,
                    info,
                    interface_hint: hint,
                });
                continue;
            }
            if let Ok(dev) = info.open().await {
                if let Ok(cfg) = dev.active_configuration() {
                    let matched = cfg.interface_alt_settings().find(|alt| {
                        alt.class() == HARMONY_USB_CLASS
                            && alt.subclass() == HARMONY_USB_SUBCLASS
                            && alt.protocol() == HARMONY_USB_PROTOCOL
                            && alt.endpoints().count() >= 2
                    });
                    if let Some(alt) = matched {
                        out.push(UsbCandidate {
                            serial,
                            info,
                            interface_hint: Some(alt.interface_number()),
                        });
                    }
                }
            }
        }
        out
    }

    pub(super) async fn open_usb_hdc(candidate: &UsbCandidate) -> Result<OpenedUsb, String> {
        let dev = candidate
            .info
            .open()
            .await
            .map_err(|e| format!("无法打开鸿蒙 USB 设备（可能正被其他程序占用）：{e}"))?;
        let cfg = dev
            .active_configuration()
            .map_err(|e| format!("无法读取鸿蒙 USB 配置描述符：{e}"))?;
        let mut matched = None;
        for alt in cfg.interface_alt_settings() {
            if alt.class() == HARMONY_USB_CLASS
                && alt.subclass() == HARMONY_USB_SUBCLASS
                && alt.protocol() == HARMONY_USB_PROTOCOL
            {
                let mut ep_in = None;
                let mut ep_out = None;
                for ep in alt.endpoints() {
                    if ep.transfer_type() != nusb::descriptors::TransferType::Bulk {
                        continue;
                    }
                    match ep.direction() {
                        Direction::In => ep_in = Some((ep.address(), ep.max_packet_size())),
                        Direction::Out => ep_out = Some((ep.address(), ep.max_packet_size())),
                    }
                }
                if let (Some((in_addr, in_mps)), Some((out_addr, out_mps))) = (ep_in, ep_out) {
                    matched = Some((alt.interface_number(), in_addr, in_mps, out_addr, out_mps));
                    break;
                }
            }
        }
        let (iface_num, in_addr, in_mps, out_addr, out_mps) = matched
            .or_else(|| {
                candidate.interface_hint.and_then(|hint| {
                    cfg.interface_alt_settings()
                        .find(|a| a.interface_number() == hint)
                        .and_then(|alt| {
                            let mut ep_in = None;
                            let mut ep_out = None;
                            for ep in alt.endpoints() {
                                if ep.transfer_type() != nusb::descriptors::TransferType::Bulk {
                                    continue;
                                }
                                match ep.direction() {
                                    Direction::In => {
                                        ep_in = Some((ep.address(), ep.max_packet_size()))
                                    }
                                    Direction::Out => {
                                        ep_out = Some((ep.address(), ep.max_packet_size()))
                                    }
                                }
                            }
                            Some((
                                alt.interface_number(),
                                ep_in?.0,
                                ep_in?.1,
                                ep_out?.0,
                                ep_out?.1,
                            ))
                        })
                })
            })
            .ok_or("未找到鸿蒙 HDC Bulk 端点")?;
        let interface = dev.claim_interface(iface_num).await.map_err(|e| {
            format!("无法占用鸿蒙 USB 调试接口（可能正被 DevEco Studio 或其他 hdc 占用）：{e}")
        })?;
        let ep_in = interface
            .endpoint::<Bulk, In>(in_addr)
            .map_err(|e| format!("无法打开 HDC USB IN 端点：{e}"))?;
        let ep_out = interface
            .endpoint::<Bulk, Out>(out_addr)
            .map_err(|e| format!("无法打开 HDC USB OUT 端点：{e}"))?;
        Ok(OpenedUsb {
            ep_in: UsbIn { ep_in },
            ep_out: UsbOut {
                _interface: interface,
                ep_out,
            },
            closer: UsbCloser,
            max_packet_out: out_mps.max(512),
            max_packet_in: in_mps.max(512),
            read_buf: VecDeque::with_capacity(65536),
        })
    }
}

use usb_io::{
    open_usb_hdc, scan_usb_hdc_devices, OpenedUsb, UsbCandidate, UsbCloser, UsbIn, UsbOut,
};

async fn usb_send_soft_reset(ep_out: &mut UsbOut) -> io::Result<()> {
    let head = UsbHead {
        flag: USB_PACKET_FLAG,
        option: USB_OPTION_RESET,
        session_id: 0,
        data_size: 0,
    }
    .encode();
    ep_out.write_bulk(&head, Duration::from_secs(5)).await
}

async fn usb_send_raw(
    ep_out: &mut UsbOut,
    session_id: u32,
    payload: &[u8],
    max_packet_size: usize,
) -> io::Result<()> {
    let head = UsbHead {
        flag: USB_PACKET_FLAG,
        option: USB_OPTION_HEADER,
        session_id,
        data_size: payload.len() as u32,
    }
    .encode();
    ep_out.write_bulk(&head, Duration::from_secs(15)).await?;
    if !payload.is_empty() {
        ep_out.write_bulk(payload, Duration::from_secs(30)).await?;
    }
    if !payload.is_empty() && payload.len().is_multiple_of(max_packet_size) {
        let dummy = UsbHead {
            flag: USB_PACKET_FLAG,
            option: 0,
            session_id,
            data_size: 0,
        }
        .encode();
        ep_out.write_bulk(&dummy, Duration::from_secs(10)).await?;
    }
    Ok(())
}

async fn usb_drain_stale(ep_in: &mut UsbIn, max_packet_in: usize) {
    let deadline = Instant::now() + Duration::from_millis(250);
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match ep_in
            .read_chunk(max_packet_in, max_packet_in, Some(remaining))
            .await
        {
            Ok(chunk) if !chunk.is_empty() => continue,
            _ => break,
        }
    }
}

async fn usb_read_exact(
    ep_in: &mut UsbIn,
    buf: &mut VecDeque<u8>,
    max_packet_in: usize,
    exact: usize,
    first_timeout: Option<Duration>,
) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(exact);
    let mut first = true;
    while out.len() < exact {
        if !buf.is_empty() {
            let take = (exact - out.len()).min(buf.len());
            out.extend(buf.drain(..take));
            continue;
        }
        let need = exact - out.len();
        let req = need.clamp(max_packet_in, 64 * 1024);
        let limit = if first {
            first_timeout
        } else {
            Some(Duration::from_secs(10))
        };
        first = false;
        let chunk = ep_in.read_chunk(max_packet_in, req, limit).await?;
        if chunk.is_empty() {
            return Err(Error::new(ErrorKind::ConnectionAborted, "USB 连接已关闭"));
        }
        buf.extend(chunk);
    }
    Ok(out)
}

async fn usb_recv_task(
    ep_in: &mut UsbIn,
    buf: &mut VecDeque<u8>,
    max_packet_in: usize,
    first_timeout: Option<Duration>,
) -> io::Result<(u32, TaskMessage)> {
    loop {
        let head_bytes =
            usb_read_exact(ep_in, buf, max_packet_in, USB_HEAD_SIZE, first_timeout).await?;
        let usb_head = UsbHead::decode(&head_bytes)?;
        if usb_head.flag != USB_PACKET_FLAG {
            return Err(Error::new(ErrorKind::InvalidData, "USB 包头魔数无效"));
        }
        let data_size = usb_head.data_size as usize;
        if data_size == 0 || (usb_head.option & USB_OPTION_HEADER) == 0 {
            // 跳过空包 / ZLP 填充头 / reset 包
            continue;
        }
        if data_size > HDC_BUF_MAX_SIZE {
            return Err(Error::new(ErrorKind::InvalidData, "USB 数据包过大"));
        }
        let payload_bytes = usb_read_exact(
            ep_in,
            buf,
            max_packet_in,
            data_size,
            Some(Duration::from_secs(15)),
        )
        .await?;
        let task = unpack_task_message(&payload_bytes)?;
        return Ok((usb_head.session_id, task));
    }
}

async fn tcp_recv_task(
    rd: &mut tokio::net::tcp::OwnedReadHalf,
    first_timeout: Option<Duration>,
) -> io::Result<TaskMessage> {
    let mut head_bytes = [0u8; HEAD_SIZE];
    let read_head = rd.read_exact(&mut head_bytes);
    if let Some(dur) = first_timeout {
        timeout(dur, read_head)
            .await
            .map_err(|_| Error::new(ErrorKind::TimedOut, "TCP 读取超时"))??;
    } else {
        read_head.await?;
    }
    let head = PayloadHead::decode(&head_bytes)?;
    let head_size = head.head_size as usize;
    let data_size = head.data_size as usize;
    if head_size + data_size == 0 || head_size + data_size > HDC_BUF_MAX_SIZE {
        return Err(Error::new(ErrorKind::InvalidData, "TCP 帧长度异常"));
    }
    let mut protect_bytes = vec![0u8; head_size];
    timeout(Duration::from_secs(15), rd.read_exact(&mut protect_bytes))
        .await
        .map_err(|_| Error::new(ErrorKind::TimedOut, "TCP 读取头保护超时"))??;
    let protect = PayloadProtect::decode(&protect_bytes)?;
    if protect.v_code != PAYLOAD_VCODE {
        return Err(Error::new(ErrorKind::InvalidData, "TCP 帧校验码无效"));
    }
    let mut payload = vec![0u8; data_size];
    timeout(Duration::from_secs(30), rd.read_exact(&mut payload))
        .await
        .map_err(|_| Error::new(ErrorKind::TimedOut, "TCP 读取载荷超时"))??;
    Ok(TaskMessage {
        channel_id: protect.channel_id,
        command: protect.command_flag,
        payload,
    })
}

// ============================================================================
// 活动 HDC 会话（多路复用 channel_id，自动处理认证弹窗、心跳与断开清理）
// ============================================================================

#[derive(Clone)]
struct ActiveSession {
    connect_key: String,
    wifi: bool,
    status: Arc<RwLock<String>>,
    auth_denied: Arc<RwLock<bool>>,
    dev_name: Arc<RwLock<String>>,
    version: Arc<RwLock<String>>,
    tx: mpsc::UnboundedSender<Vec<u8>>,
    channels: Arc<Mutex<HashMap<u32, mpsc::UnboundedSender<TaskMessage>>>>,
    next_channel: Arc<AtomicU32>,
    abort: Arc<Mutex<Vec<tokio::task::AbortHandle>>>,
    usb_closer: Option<Arc<UsbCloser>>,
}

impl ActiveSession {
    fn alloc_channel(&self) -> u32 {
        let mut id = self.next_channel.fetch_add(1, Ordering::Relaxed);
        if id == 0 {
            id = self.next_channel.fetch_add(1, Ordering::Relaxed);
        }
        id
    }

    async fn is_connected(&self) -> bool {
        *self.status.read().await == "online"
    }

    async fn snapshot(&self) -> HdcTarget {
        HdcTarget {
            connect_key: self.connect_key.clone(),
            wifi: self.wifi,
            status: self.status.read().await.clone(),
            auth_denied: *self.auth_denied.read().await,
            dev_name: self.dev_name.read().await.clone(),
            version: self.version.read().await.clone(),
        }
    }

    async fn close(&self) {
        *self.status.write().await = "offline".into();
        if let Some(closer) = &self.usb_closer {
            closer.cancel();
        }
        let handles: Vec<_> = self.abort.lock().await.drain(..).collect();
        for h in handles {
            h.abort();
        }
        self.channels.lock().await.clear();
    }

    async fn send_task(&self, msg: &TaskMessage) -> Result<(), String> {
        self.tx
            .send(pack_task_message(msg))
            .map_err(|_| "鸿蒙设备会话已关闭".to_owned())
    }

    async fn run_command_collect(
        &self,
        command: u32,
        payload: Vec<u8>,
        limit: Duration,
    ) -> Result<Vec<u8>, String> {
        if !self.is_connected().await {
            let st = self.status.read().await.clone();
            if st == "unauthorized" {
                return Err("手机尚未允许 USB 调试，请解锁手机并在弹窗中点击「允许」".into());
            }
            return Err("鸿蒙设备尚未就绪".into());
        }
        let cid = self.alloc_channel();
        let (tx, mut rx) = mpsc::unbounded_channel::<TaskMessage>();
        self.channels.lock().await.insert(cid, tx);
        let send_res = self
            .send_task(&TaskMessage {
                channel_id: cid,
                command,
                payload,
            })
            .await;
        if let Err(err) = send_res {
            self.channels.lock().await.remove(&cid);
            return Err(err);
        }
        let mut out = Vec::new();
        let deadline = Instant::now() + limit;
        let result = loop {
            let remain = deadline.saturating_duration_since(Instant::now());
            if remain.is_zero() {
                break Err("鸿蒙调试命令超时，请检查设备连接".to_owned());
            }
            match timeout(remain, rx.recv()).await {
                Ok(Some(task)) => match task.command {
                    CMD_KERNEL_CHANNEL_CLOSE => break Ok(out),
                    CMD_KERNEL_ECHO => {
                        if task.payload.len() > 1 {
                            out.extend_from_slice(&task.payload[1..]);
                        }
                    }
                    CMD_KERNEL_ECHO_RAW => {
                        out.extend_from_slice(&task.payload);
                    }
                    _ => {
                        out.extend_from_slice(&task.payload);
                    }
                },
                Ok(None) => {
                    if !out.is_empty() {
                        break Ok(out);
                    }
                    break Err("鸿蒙设备连接已中断".to_owned());
                }
                Err(_) => break Err("鸿蒙调试命令超时，请检查设备连接".to_owned()),
            }
        };
        self.channels.lock().await.remove(&cid);
        result
    }

    async fn file_recv_bytes(
        &self,
        remote_path: &str,
        max_bytes: usize,
        limit: Duration,
    ) -> Result<Vec<u8>, String> {
        if !self.is_connected().await {
            return Err("鸿蒙设备尚未就绪".into());
        }
        let cid = self.alloc_channel();
        let (tx, mut rx) = mpsc::unbounded_channel::<TaskMessage>();
        self.channels.lock().await.insert(cid, tx);

        let transfer = async {
            let init_payload = format!("recv {remote_path} /xwx-mem").into_bytes();
            self.send_task(&TaskMessage {
                channel_id: cid,
                command: CMD_FILE_INIT,
                payload: init_payload,
            })
            .await?;

            let deadline = Instant::now() + limit;
            // 等待 FileCheck（跳过 WakeupSlavetask）
            let expected_size = loop {
                let remain = deadline.saturating_duration_since(Instant::now());
                if remain.is_zero() {
                    return Err("读取鸿蒙设备文件超时".to_owned());
                }
                match timeout(remain, rx.recv()).await {
                    Ok(Some(task)) => match task.command {
                        CMD_KERNEL_WAKEUP_SLAVETASK => continue,
                        CMD_FILE_CHECK => {
                            let cfg = TransferConfig::decode(&task.payload)
                                .map_err(|e| format!("解析文件头失败：{e}"))?;
                            break cfg.file_size as usize;
                        }
                        CMD_KERNEL_ECHO => {
                            let msg = if task.payload.len() > 1 {
                                String::from_utf8_lossy(&task.payload[1..])
                                    .trim()
                                    .to_owned()
                            } else {
                                String::new()
                            };
                            return Err(if msg.is_empty() {
                                format!("无法读取设备文件：{remote_path}")
                            } else {
                                msg
                            });
                        }
                        CMD_KERNEL_CHANNEL_CLOSE => {
                            return Err(format!("设备未返回文件：{remote_path}"));
                        }
                        other => {
                            return Err(format!("文件传输收到异常响应：{other}"));
                        }
                    },
                    Ok(None) => return Err("鸿蒙设备连接已中断".to_owned()),
                    Err(_) => return Err("读取鸿蒙设备文件超时".to_owned()),
                }
            };
            if expected_size > max_bytes {
                return Err(format!("设备文件过大（{expected_size} 字节）"));
            }

            self.send_task(&TaskMessage {
                channel_id: cid,
                command: CMD_FILE_BEGIN,
                payload: Vec::new(),
            })
            .await?;

            let mut file_bytes = Vec::with_capacity(expected_size);
            let mut finish_sent = false;
            loop {
                let remain = deadline.saturating_duration_since(Instant::now());
                if remain.is_zero() {
                    return Err("接收鸿蒙设备文件超时".to_owned());
                }
                match timeout(remain, rx.recv()).await {
                    Ok(Some(task)) => match task.command {
                        CMD_FILE_DATA => {
                            if task.payload.len() < 64 {
                                continue;
                            }
                            let meta = TransferPayload::decode(&task.payload[..64]).ok();
                            let chunk = &task.payload[64..];
                            let used_len = meta
                                .as_ref()
                                .map(|m| m.uncompress_size as usize)
                                .filter(|&n| n > 0 && n <= chunk.len())
                                .unwrap_or(chunk.len());
                            if file_bytes.len() + used_len > max_bytes {
                                return Err("设备文件超出允许大小".to_owned());
                            }
                            file_bytes.extend_from_slice(&chunk[..used_len]);
                            if !finish_sent
                                && expected_size > 0
                                && file_bytes.len() >= expected_size
                            {
                                let _ = self
                                    .send_task(&TaskMessage {
                                        channel_id: cid,
                                        command: CMD_FILE_FINISH,
                                        payload: vec![1],
                                    })
                                    .await;
                                finish_sent = true;
                            }
                        }
                        CMD_FILE_FINISH => {
                            if task.payload.first() == Some(&1) {
                                let _ = self
                                    .send_task(&TaskMessage {
                                        channel_id: cid,
                                        command: CMD_FILE_FINISH,
                                        payload: vec![0],
                                    })
                                    .await;
                            }
                            break;
                        }
                        CMD_KERNEL_CHANNEL_CLOSE => break,
                        _ => {}
                    },
                    Ok(None) => {
                        if expected_size > 0 && file_bytes.len() >= expected_size {
                            break;
                        }
                        return Err("接收设备文件时连接中断".to_owned());
                    }
                    Err(_) => return Err("接收鸿蒙设备文件超时".to_owned()),
                }
            }
            Ok(file_bytes)
        }
        .await;

        self.channels.lock().await.remove(&cid);
        transfer
    }
}

fn next_session_id() -> u32 {
    let mut b = [0u8; 4];
    let _ = getrandom::fill(&mut b);
    let v = u32::from_be_bytes(b);
    if v == 0 {
        1
    } else {
        v
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_handshake_packet(
    daemon_hs: &SessionHandShake,
    connect_key: &str,
    session_id: &mut u32,
    auth_mode: &mut AuthVerifyMode,
    status: &RwLock<String>,
    auth_denied: &RwLock<bool>,
    dev_name: &RwLock<String>,
    version: &RwLock<String>,
) -> Result<Option<TaskMessage>, String> {
    if daemon_hs.session_id != 0 {
        *session_id = daemon_hs.session_id;
    }
    if !daemon_hs.version.is_empty() {
        *version.write().await = daemon_hs.version.clone();
    }
    match daemon_hs.auth_type {
        AUTH_TYPE_OK => {
            let tlv = parse_tlv(&daemon_hs.buf);
            if let Some(name) = tlv.get("devname").filter(|s| !s.is_empty()) {
                *dev_name.write().await = name.clone();
            }
            if tlv
                .get("daemonauthstatus")
                .is_some_and(|s| s.eq_ignore_ascii_case("DAEMON_UNAUTH"))
            {
                let denied = tlv.get("emgmsg").is_some_and(|m| {
                    m.contains("[E000003]") || m.to_ascii_lowercase().contains("denied")
                });
                *auth_denied.write().await = denied;
                *status.write().await = "unauthorized".into();
            } else {
                *auth_denied.write().await = false;
                *status.write().await = "online".into();
            }
            Ok(None)
        }
        AUTH_TYPE_FAIL => {
            *auth_denied.write().await = true;
            *status.write().await = "unauthorized".into();
            Err("手机拒绝了 USB 调试授权，请解锁后重试".into())
        }
        AUTH_TYPE_PUBLICKEY => {
            *auth_mode = detect_daemon_auth_mode(&daemon_hs.buf);
            *auth_denied.write().await = false;
            *status.write().await = "unauthorized".into();
            let pubkey = host_public_key_info()?;
            let reply = SessionHandShake {
                banner: HANDSHAKE_MESSAGE.into(),
                auth_type: AUTH_TYPE_PUBLICKEY,
                session_id: *session_id,
                connect_key: connect_key.to_owned(),
                buf: pubkey,
                version: HOST_VERSION_BANNER.into(),
            };
            Ok(Some(TaskMessage {
                channel_id: 0,
                command: CMD_KERNEL_HANDSHAKE,
                payload: reply.encode(),
            }))
        }
        AUTH_TYPE_SIGNATURE => {
            let sig = sign_challenge(&daemon_hs.buf, *auth_mode)?;
            let reply = SessionHandShake {
                banner: HANDSHAKE_MESSAGE.into(),
                auth_type: AUTH_TYPE_SIGNATURE,
                session_id: *session_id,
                connect_key: connect_key.to_owned(),
                buf: sig,
                version: HOST_VERSION_BANNER.into(),
            };
            Ok(Some(TaskMessage {
                channel_id: 0,
                command: CMD_KERNEL_HANDSHAKE,
                payload: reply.encode(),
            }))
        }
        AUTH_TYPE_TOKEN => Err("设备要求不支持的 Token 认证".into()),
        other => Err(format!("设备返回未知认证类型：{other}")),
    }
}

enum WireOut {
    Usb { ep: UsbOut, max_packet: usize },
    Tcp(tokio::net::tcp::OwnedWriteHalf),
}

impl WireOut {
    async fn send(&mut self, sid: u32, payload: &[u8]) -> io::Result<()> {
        match self {
            WireOut::Usb { ep, max_packet } => usb_send_raw(ep, sid, payload, *max_packet).await,
            WireOut::Tcp(wr) => wr.write_all(payload).await,
        }
    }
}

enum WireIn {
    Usb {
        ep: UsbIn,
        buf: VecDeque<u8>,
        max_packet: usize,
    },
    Tcp(tokio::net::tcp::OwnedReadHalf),
}

impl WireIn {
    async fn recv(&mut self) -> io::Result<(u32, TaskMessage)> {
        match self {
            WireIn::Usb {
                ep,
                buf,
                max_packet,
            } => usb_recv_task(ep, buf, *max_packet, None).await,
            WireIn::Tcp(rd) => tcp_recv_task(rd, None).await.map(|t| (0, t)),
        }
    }
}

struct SessionTaskInit {
    connect_key: String,
    wifi: bool,
    session_id: u32,
    auth_mode: AuthVerifyMode,
    status: Arc<RwLock<String>>,
    auth_denied: Arc<RwLock<bool>>,
    dev_name: Arc<RwLock<String>>,
    version: Arc<RwLock<String>>,
    usb_closer: Option<Arc<UsbCloser>>,
    sessions: Arc<Mutex<HashMap<String, ActiveSession>>>,
}

fn spawn_session_tasks(
    mut wire_in: WireIn,
    mut wire_out: WireOut,
    init: SessionTaskInit,
) -> ActiveSession {
    let channels: Arc<Mutex<HashMap<u32, mpsc::UnboundedSender<TaskMessage>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let sid_atomic = Arc::new(AtomicU32::new(init.session_id));

    let sid_w = sid_atomic.clone();
    let status_w = init.status.clone();
    let writer_handle = tokio::spawn(async move {
        while let Some(payload) = rx.recv().await {
            let sid = sid_w.load(Ordering::Relaxed);
            if wire_out.send(sid, &payload).await.is_err() {
                *status_w.write().await = "offline".into();
                break;
            }
        }
    });

    let tx_hb = tx.clone();
    let status_hb = init.status.clone();
    let wifi_hb = init.wifi;
    let hb_handle = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(HEARTBEAT_INTERVAL_MS));
        interval.tick().await;
        loop {
            interval.tick().await;
            let st = status_hb.read().await.clone();
            if st == "offline" || (wifi_hb && st != "online") {
                break;
            }
            if st == "online" {
                let hb = pack_task_message(&TaskMessage {
                    channel_id: 0,
                    command: CMD_HEARTBEAT_MSG,
                    payload: Vec::new(),
                });
                if tx_hb.send(hb).is_err() {
                    break;
                }
            }
        }
    });

    let writer_abort = writer_handle.abort_handle();
    let hb_abort = hb_handle.abort_handle();
    let writer_abort_r = writer_abort.clone();
    let hb_abort_r = hb_abort.clone();
    let status_r = init.status.clone();
    let auth_denied_r = init.auth_denied.clone();
    let dev_name_r = init.dev_name.clone();
    let version_r = init.version.clone();
    let channels_r = channels.clone();
    let tx_r = tx.clone();
    let sid_r = sid_atomic;
    let key_r = init.connect_key.clone();
    let sessions_r = init.sessions;
    let wifi_r = init.wifi;
    let mut auth_mode = init.auth_mode;

    let reader_handle = tokio::spawn(async move {
        while let Ok((resp_sid, task)) = wire_in.recv().await {
            if resp_sid != 0 {
                sid_r.store(resp_sid, Ordering::Relaxed);
            }
            if task.command == CMD_HEARTBEAT_MSG {
                continue;
            }
            if task.command == CMD_KERNEL_HANDSHAKE {
                if let Ok(daemon_hs) = SessionHandShake::decode(&task.payload) {
                    let mut sid = sid_r.load(Ordering::Relaxed);
                    match handle_handshake_packet(
                        &daemon_hs,
                        &key_r,
                        &mut sid,
                        &mut auth_mode,
                        &status_r,
                        &auth_denied_r,
                        &dev_name_r,
                        &version_r,
                    )
                    .await
                    {
                        Ok(Some(reply)) => {
                            sid_r.store(sid, Ordering::Relaxed);
                            let _ = tx_r.send(pack_task_message(&reply));
                        }
                        Ok(None) => {
                            sid_r.store(sid, Ordering::Relaxed);
                        }
                        Err(_) if !wifi_r => break,
                        Err(_) => {}
                    }
                }
                continue;
            }
            let target_tx = channels_r.lock().await.get(&task.channel_id).cloned();
            if let Some(ch) = target_tx {
                let _ = ch.send(task);
            }
        }
        *status_r.write().await = "offline".into();
        channels_r.lock().await.clear();
        writer_abort_r.abort();
        hb_abort_r.abort();
        let mut map = sessions_r.lock().await;
        if map
            .get(&key_r)
            .is_some_and(|s| Arc::ptr_eq(&s.status, &status_r))
        {
            map.remove(&key_r);
        }
    });

    ActiveSession {
        connect_key: init.connect_key,
        wifi: init.wifi,
        status: init.status,
        auth_denied: init.auth_denied,
        dev_name: init.dev_name,
        version: init.version,
        tx,
        channels,
        next_channel: Arc::new(AtomicU32::new(1)),
        abort: Arc::new(Mutex::new(vec![
            reader_handle.abort_handle(),
            writer_abort,
            hb_abort,
        ])),
        usb_closer: init.usb_closer,
    }
}

async fn spawn_usb_session(
    candidate: UsbCandidate,
    sessions: Arc<Mutex<HashMap<String, ActiveSession>>>,
) -> Result<ActiveSession, String> {
    let serial = candidate.serial.clone();
    tokio::task::spawn_blocking(load_or_generate_keys)
        .await
        .map_err(|e| e.to_string())??;

    let mut usb = open_usb_hdc(&candidate).await?;
    let session_id = next_session_id();
    usb_send_soft_reset(&mut usb.ep_out)
        .await
        .map_err(|e| format!("发送 USB 软复位失败：{e}"))?;
    usb_drain_stale(&mut usb.ep_in, usb.max_packet_in).await;

    let init_hs = SessionHandShake {
        banner: HANDSHAKE_MESSAGE.into(),
        auth_type: AUTH_TYPE_NONE,
        session_id,
        connect_key: serial.clone(),
        buf: build_initial_handshake_buf(),
        version: HOST_VERSION_BANNER.into(),
    };
    let init_pack = pack_task_message(&TaskMessage {
        channel_id: 0,
        command: CMD_KERNEL_HANDSHAKE,
        payload: init_hs.encode(),
    });
    usb_send_raw(&mut usb.ep_out, session_id, &init_pack, usb.max_packet_out)
        .await
        .map_err(|e| format!("发送 HDC 握手失败：{e}"))?;

    let OpenedUsb {
        ep_in,
        ep_out,
        closer,
        max_packet_out,
        max_packet_in,
        read_buf,
    } = usb;

    let session = spawn_session_tasks(
        WireIn::Usb {
            ep: ep_in,
            buf: read_buf,
            max_packet: max_packet_in,
        },
        WireOut::Usb {
            ep: ep_out,
            max_packet: max_packet_out,
        },
        SessionTaskInit {
            connect_key: serial,
            wifi: false,
            session_id,
            auth_mode: AuthVerifyMode::Rsa3072Sha512,
            status: Arc::new(RwLock::new("unauthorized".to_owned())),
            auth_denied: Arc::new(RwLock::new(false)),
            dev_name: Arc::new(RwLock::new(String::new())),
            version: Arc::new(RwLock::new(String::new())),
            usb_closer: Some(Arc::new(closer)),
            sessions,
        },
    );

    // 短暂等待快速握手（已信任设备通常 30~150ms 内完成 AUTH_OK；首次连接停在 unauthorized 并在后台继续等手机确认）
    let quick_deadline = Instant::now() + Duration::from_millis(650);
    while Instant::now() < quick_deadline {
        let st = session.status.read().await.clone();
        if st == "online" || st == "offline" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    Ok(session)
}

async fn spawn_tcp_session(
    addr: String,
    sessions: Arc<Mutex<HashMap<String, ActiveSession>>>,
) -> Result<ActiveSession, String> {
    tokio::task::spawn_blocking(load_or_generate_keys)
        .await
        .map_err(|e| e.to_string())??;

    let stream = timeout(Duration::from_secs(8), TcpStream::connect(&addr))
        .await
        .map_err(|_| {
            format!(
                "连接鸿蒙无线调试 {addr} 超时，请确认电脑与手机在同一局域网且手机已开启无线调试"
            )
        })?
        .map_err(|e| format!("无法连接鸿蒙无线调试 {addr}：{e}"))?;
    let _ = stream.set_nodelay(true);
    let (mut rd, mut wr) = stream.into_split();

    let mut session_id = next_session_id();
    let init_hs = SessionHandShake {
        banner: HANDSHAKE_MESSAGE.into(),
        auth_type: AUTH_TYPE_NONE,
        session_id,
        connect_key: addr.clone(),
        buf: build_initial_handshake_buf(),
        version: HOST_VERSION_BANNER.into(),
    };
    wr.write_all(&pack_task_message(&TaskMessage {
        channel_id: 0,
        command: CMD_KERNEL_HANDSHAKE,
        payload: init_hs.encode(),
    }))
    .await
    .map_err(|e| format!("发送无线 HDC 握手失败：{e}"))?;

    let status = Arc::new(RwLock::new("unauthorized".to_owned()));
    let auth_denied = Arc::new(RwLock::new(false));
    let dev_name = Arc::new(RwLock::new(String::new()));
    let version = Arc::new(RwLock::new(String::new()));
    let mut auth_mode = AuthVerifyMode::Rsa3072Sha512;

    // TCP 连接通常由用户主动触发，最多等 25 秒完成认证或等待手机弹窗确认
    for attempt in 0..8 {
        let wait = if attempt >= 1 {
            Duration::from_secs(25)
        } else {
            Duration::from_secs(8)
        };
        let task = tcp_recv_task(&mut rd, Some(wait))
            .await
            .map_err(|e| format!("鸿蒙无线调试握手失败：{e}"))?;
        if task.command != CMD_KERNEL_HANDSHAKE {
            continue;
        }
        let daemon_hs = SessionHandShake::decode(&task.payload)
            .map_err(|e| format!("解析鸿蒙无线握手响应失败：{e}"))?;
        match handle_handshake_packet(
            &daemon_hs,
            &addr,
            &mut session_id,
            &mut auth_mode,
            &status,
            &auth_denied,
            &dev_name,
            &version,
        )
        .await?
        {
            Some(reply) => {
                wr.write_all(&pack_task_message(&reply))
                    .await
                    .map_err(|e| format!("发送无线认证响应失败：{e}"))?;
            }
            None => {
                if *status.read().await == "online" {
                    break;
                }
                if *auth_denied.read().await {
                    return Err("手机拒绝或未确认无线调试授权，请解锁后重试".into());
                }
            }
        }
    }
    if *status.read().await != "online" {
        return Err("鸿蒙无线调试认证未完成，请在手机上确认允许调试后重试".into());
    }

    Ok(spawn_session_tasks(
        WireIn::Tcp(rd),
        WireOut::Tcp(wr),
        SessionTaskInit {
            connect_key: addr,
            wifi: true,
            session_id,
            auth_mode,
            status,
            auth_denied,
            dev_name,
            version,
            usb_closer: None,
            sessions,
        },
    ))
}

// ============================================================================
// 跨进程本机桥接（让 --device-mcp harmony 共享 GUI 持有的 WinUSB 会话）
// ============================================================================

fn bridge_info_path(root: &Path) -> PathBuf {
    root.join("hdc-bridge.json")
}

async fn write_framed_value(stream: &mut TcpStream, val: &Value) -> io::Result<()> {
    let bytes =
        serde_json::to_vec(val).map_err(|e| Error::new(ErrorKind::InvalidData, e.to_string()))?;
    stream
        .write_all(&(bytes.len() as u32).to_be_bytes())
        .await?;
    stream.write_all(&bytes).await?;
    Ok(())
}

async fn read_framed_value(stream: &mut TcpStream, limit: Duration) -> io::Result<Value> {
    let mut len_buf = [0u8; 4];
    timeout(limit, stream.read_exact(&mut len_buf))
        .await
        .map_err(|_| Error::new(ErrorKind::TimedOut, "HDC 桥接超时"))??;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > 32 * 1024 * 1024 {
        return Err(Error::new(ErrorKind::InvalidData, "HDC 桥接消息长度异常"));
    }
    let mut buf = vec![0u8; len];
    timeout(limit, stream.read_exact(&mut buf))
        .await
        .map_err(|_| Error::new(ErrorKind::TimedOut, "HDC 桥接读取超时"))??;
    serde_json::from_slice(&buf).map_err(|e| Error::new(ErrorKind::InvalidData, e.to_string()))
}

async fn call_peer_bridge(
    root: &Path,
    req: &Value,
    limit: Duration,
) -> Option<Result<Value, String>> {
    let raw = std::fs::read_to_string(bridge_info_path(root)).ok()?;
    let info: Value = serde_json::from_str(&raw).ok()?;
    let pid = info["pid"].as_u64()? as u32;
    let port = info["port"].as_u64()? as u16;
    let token = info["token"].as_str()?.to_owned();
    if pid == std::process::id() {
        return None;
    }
    let mut stream = match timeout(
        Duration::from_millis(300),
        TcpStream::connect(("127.0.0.1", port)),
    )
    .await
    {
        Ok(Ok(s)) => s,
        _ => return None,
    };
    let run = async {
        stream
            .write_all(BRIDGE_MAGIC)
            .await
            .map_err(|e| e.to_string())?;
        write_framed_value(&mut stream, &Value::String(token))
            .await
            .map_err(|e| e.to_string())?;
        write_framed_value(&mut stream, req)
            .await
            .map_err(|e| e.to_string())?;
        read_framed_value(&mut stream, limit)
            .await
            .map_err(|e| e.to_string())
    };
    Some(run.await)
}

// ============================================================================
// HdcHost：统一对外接口（自动复用外部 hdc 服务 / 桥接 / 内置原生 USB+TCP）
// ============================================================================

#[derive(Clone, Default)]
pub(crate) struct HdcHost {
    sessions: Arc<Mutex<HashMap<String, ActiveSession>>>,
    scan_lock: Arc<Mutex<()>>,
    bridge_started: Arc<Mutex<bool>>,
    last_usb_scan_ms: Arc<AtomicU64>,
}

impl HdcHost {
    pub(crate) async fn ensure_bridge(&self, root: &Path) {
        let mut started = self.bridge_started.lock().await;
        if *started {
            return;
        }
        let Ok(listener) = TcpListener::bind("127.0.0.1:0").await else {
            return;
        };
        let Ok(addr) = listener.local_addr() else {
            return;
        };
        let mut token_bytes = [0u8; 24];
        if getrandom::fill(&mut token_bytes).is_err() {
            return;
        }
        let token: String = token_bytes.iter().map(|b| format!("{b:02x}")).collect();
        let info = json!({
            "pid": std::process::id(),
            "port": addr.port(),
            "token": token,
        });
        if std::fs::create_dir_all(root).is_ok() {
            if let Ok(json_bytes) = serde_json::to_vec(&info) {
                let _ = write_private_key_file(&bridge_info_path(root), &json_bytes);
            }
        }
        *started = true;
        let host = self.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let host = host.clone();
                let token = token.clone();
                tokio::spawn(async move {
                    let mut magic = [0u8; 8];
                    if timeout(Duration::from_secs(2), stream.read_exact(&mut magic))
                        .await
                        .is_err()
                        || &magic != BRIDGE_MAGIC
                    {
                        return;
                    }
                    let Ok(got_token) =
                        read_framed_value(&mut stream, Duration::from_secs(2)).await
                    else {
                        return;
                    };
                    if got_token.as_str() != Some(token.as_str()) {
                        return;
                    }
                    let Ok(req) = read_framed_value(&mut stream, Duration::from_secs(5)).await
                    else {
                        return;
                    };
                    let resp = match req["op"].as_str().unwrap_or("") {
                        "list" => match host.list_targets_local().await {
                            Ok(targets) => json!({
                                "kind": "targets",
                                "targets": targets.iter().map(HdcTarget::to_json).collect::<Vec<_>>(),
                            }),
                            Err(message) => json!({"kind": "err", "message": message}),
                        },
                        "shell" => {
                            let target = req["target"].as_str().unwrap_or("");
                            let command = req["command"].as_str().unwrap_or("");
                            let timeout_ms = req["timeout_ms"].as_u64().unwrap_or(10000);
                            match host
                                .shell_local(target, command, Duration::from_millis(timeout_ms))
                                .await
                            {
                                Ok(bytes) => json!({
                                    "kind": "bytes",
                                    "data_b64": STANDARD.encode(bytes),
                                }),
                                Err(message) => json!({"kind": "err", "message": message}),
                            }
                        }
                        "fileRecv" => {
                            let target = req["target"].as_str().unwrap_or("");
                            let remote = req["remote"].as_str().unwrap_or("");
                            let max_bytes =
                                req["max_bytes"].as_u64().unwrap_or(12 * 1024 * 1024) as usize;
                            let timeout_ms = req["timeout_ms"].as_u64().unwrap_or(10000);
                            match host
                                .file_recv_local(
                                    target,
                                    remote,
                                    max_bytes,
                                    Duration::from_millis(timeout_ms),
                                )
                                .await
                            {
                                Ok(bytes) => json!({
                                    "kind": "bytes",
                                    "data_b64": STANDARD.encode(bytes),
                                }),
                                Err(message) => json!({"kind": "err", "message": message}),
                            }
                        }
                        "connectTcp" => {
                            let address = req["address"].as_str().unwrap_or("");
                            match host.connect_tcp_local(address).await {
                                Ok(()) => json!({"kind": "ok"}),
                                Err(message) => json!({"kind": "err", "message": message}),
                            }
                        }
                        "disconnectTcp" => {
                            let address = req["address"].as_str().unwrap_or("");
                            host.disconnect_local(address).await;
                            json!({"kind": "ok"})
                        }
                        "tmodePort" => {
                            let target = req["target"].as_str().unwrap_or("");
                            let port = req["port"].as_u64().unwrap_or(5555) as u16;
                            match host.tmode_port_local(target, port).await {
                                Ok(()) => json!({"kind": "ok"}),
                                Err(message) => json!({"kind": "err", "message": message}),
                            }
                        }
                        _ => json!({"kind": "err", "message": "未知 HDC 桥接指令"}),
                    };
                    let _ = write_framed_value(&mut stream, &resp).await;
                });
            }
        });
    }

    pub(crate) async fn list_targets(&self, root: &Path) -> Result<Vec<HdcTarget>, String> {
        if let Some(Ok(resp)) =
            call_peer_bridge(root, &json!({"op": "list"}), Duration::from_secs(5)).await
        {
            if resp["kind"] == "targets" {
                if let Some(arr) = resp["targets"].as_array() {
                    return Ok(arr.iter().filter_map(HdcTarget::from_json).collect());
                }
            }
        }
        if let Some(Ok(raw)) =
            external_server_exchange("", "list targets -v", Duration::from_secs(3)).await
        {
            return Ok(parse_external_targets(&String::from_utf8_lossy(&raw)));
        }
        self.list_targets_local().await
    }

    async fn list_targets_local(&self) -> Result<Vec<HdcTarget>, String> {
        let _guard = self.scan_lock.lock().await;
        // 清理已断开的会话，并获取仍在线的 USB 序列号集合
        let mut active_usb = std::collections::HashSet::new();
        {
            let mut map = self.sessions.lock().await;
            let mut dead = Vec::new();
            for (k, s) in map.iter() {
                let st = s.status.read().await.clone();
                if st == "offline" {
                    dead.push(k.clone());
                } else if !s.wifi {
                    active_usb.insert(k.clone());
                }
            }
            for k in dead {
                if let Some(s) = map.remove(&k) {
                    s.close().await;
                }
            }
        }

        // 扫描当前 USB 上的 HDC 设备
        let usb_devices = scan_usb_hdc_devices(&active_usb).await;
        let present_usb: std::collections::HashSet<String> =
            usb_devices.iter().map(|d| d.serial.clone()).collect();

        // 移除物理拔出的 USB 会话
        {
            let mut map = self.sessions.lock().await;
            let removed: Vec<String> = map
                .iter()
                .filter(|(k, s)| !s.wifi && !present_usb.contains(*k))
                .map(|(k, _)| k.clone())
                .collect();
            for k in removed {
                if let Some(s) = map.remove(&k) {
                    s.close().await;
                }
            }
        }

        // 为新接入的 USB 设备建立会话
        let mut fallback_unauthorized = Vec::new();
        for cand in usb_devices {
            if self.sessions.lock().await.contains_key(&cand.serial) {
                continue;
            }
            match spawn_usb_session(cand.clone(), self.sessions.clone()).await {
                Ok(session) => {
                    self.sessions
                        .lock()
                        .await
                        .insert(cand.serial.clone(), session);
                }
                Err(_) => {
                    fallback_unauthorized.push(HdcTarget {
                        connect_key: cand.serial,
                        wifi: false,
                        status: "offline".into(),
                        auth_denied: false,
                        dev_name: String::new(),
                        version: String::new(),
                    });
                }
            }
        }
        self.last_usb_scan_ms.store(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
            Ordering::Relaxed,
        );

        let snapshots: Vec<ActiveSession> = self.sessions.lock().await.values().cloned().collect();
        let mut out = Vec::with_capacity(snapshots.len() + fallback_unauthorized.len());
        for s in snapshots {
            out.push(s.snapshot().await);
        }
        for fb in fallback_unauthorized {
            if !out.iter().any(|item| item.connect_key == fb.connect_key) {
                out.push(fb);
            }
        }
        out.sort_by(|a, b| a.connect_key.cmp(&b.connect_key));
        Ok(out)
    }

    pub(crate) async fn connect_tcp(&self, root: &Path, address: &str) -> Result<(), String> {
        if let Some(res) = call_peer_bridge(
            root,
            &json!({"op": "connectTcp", "address": address}),
            Duration::from_secs(35),
        )
        .await
        {
            let resp = res?;
            return match resp["kind"].as_str() {
                Some("err") => Err(resp["message"].as_str().unwrap_or("HDC 桥接失败").into()),
                _ => Ok(()),
            };
        }
        if let Some(res) =
            external_server_exchange("", &format!("tconn {address}"), Duration::from_secs(15)).await
        {
            let text = String::from_utf8_lossy(&res?).trim().to_owned();
            if text.contains("[Fail]") {
                return Err(text.trim_start_matches("[Fail]").trim().to_owned());
            }
            return Ok(());
        }
        self.connect_tcp_local(address).await
    }

    async fn connect_tcp_local(&self, address: &str) -> Result<(), String> {
        if let Some(existing) = self.sessions.lock().await.get(address).cloned() {
            if existing.is_connected().await {
                return Ok(());
            }
            existing.close().await;
            self.sessions.lock().await.remove(address);
        }
        let session = spawn_tcp_session(address.to_owned(), self.sessions.clone()).await?;
        self.sessions
            .lock()
            .await
            .insert(address.to_owned(), session);
        Ok(())
    }

    pub(crate) async fn disconnect(&self, root: &Path, address: &str) {
        if call_peer_bridge(
            root,
            &json!({"op": "disconnectTcp", "address": address}),
            Duration::from_secs(5),
        )
        .await
        .is_some()
        {
            return;
        }
        if external_server_exchange(
            "",
            &format!("tconn {address} -remove"),
            Duration::from_secs(5),
        )
        .await
        .is_some()
        {
            return;
        }
        self.disconnect_local(address).await;
    }

    /// 主动关闭未授权或被拒绝的 USB 会话并重新发起握手，再次触发手机端授权弹窗。
    pub(crate) async fn retry_auth(
        &self,
        root: &Path,
        target: &str,
    ) -> Result<Vec<HdcTarget>, String> {
        let key = target.strip_prefix("harmony:").unwrap_or(target).trim();
        if !key.is_empty() {
            self.disconnect_local(key).await;
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        self.list_targets(root).await
    }

    async fn disconnect_local(&self, address: &str) {
        if let Some(s) = self.sessions.lock().await.remove(address) {
            s.close().await;
        }
    }

    pub(crate) async fn shell_bytes(
        &self,
        root: &Path,
        target: &str,
        command: &str,
        limit: Duration,
    ) -> Result<Vec<u8>, String> {
        if let Some(res) = call_peer_bridge(
            root,
            &json!({
                "op": "shell",
                "target": target,
                "command": command,
                "timeout_ms": limit.as_millis() as u64,
            }),
            limit + Duration::from_secs(3),
        )
        .await
        {
            let resp = res?;
            return match resp["kind"].as_str() {
                Some("bytes") => STANDARD
                    .decode(resp["data_b64"].as_str().unwrap_or(""))
                    .map_err(|e| format!("解码 HDC 桥接输出失败：{e}")),
                Some("err") => Err(resp["message"].as_str().unwrap_or("HDC 桥接失败").into()),
                _ => Err("HDC 桥接返回无效响应".into()),
            };
        }
        if let Some(res) =
            external_server_exchange(target, &format!("shell {command}"), limit).await
        {
            let bytes = res?;
            let text = String::from_utf8_lossy(&bytes);
            if text.starts_with("[Fail]") {
                return Err(text.trim_start_matches("[Fail]").trim().to_owned());
            }
            return Ok(bytes);
        }
        self.shell_local(target, command, limit).await
    }

    async fn shell_local(
        &self,
        target: &str,
        command: &str,
        limit: Duration,
    ) -> Result<Vec<u8>, String> {
        let session = self.require_session_local(target).await?;
        session
            .run_command_collect(CMD_UNITY_EXECUTE, command.as_bytes().to_vec(), limit)
            .await
    }

    pub(crate) async fn shell(
        &self,
        root: &Path,
        target: &str,
        command: &str,
        limit: Duration,
    ) -> Result<String, String> {
        let bytes = self.shell_bytes(root, target, command, limit).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub(crate) async fn file_recv_bytes(
        &self,
        root: &Path,
        target: &str,
        remote_path: &str,
        max_bytes: usize,
        limit: Duration,
    ) -> Result<Vec<u8>, String> {
        if let Some(res) = call_peer_bridge(
            root,
            &json!({
                "op": "fileRecv",
                "target": target,
                "remote": remote_path,
                "max_bytes": max_bytes,
                "timeout_ms": limit.as_millis() as u64,
            }),
            limit + Duration::from_secs(3),
        )
        .await
        {
            let resp = res?;
            return match resp["kind"].as_str() {
                Some("bytes") => STANDARD
                    .decode(resp["data_b64"].as_str().unwrap_or(""))
                    .map_err(|e| format!("解码 HDC 桥接文件失败：{e}")),
                Some("err") => Err(resp["message"].as_str().unwrap_or("HDC 桥接失败").into()),
                _ => Err("HDC 桥接返回无效响应".into()),
            };
        }
        // 若复用外部 hdc 服务，通过临时文件执行 `file recv <remote> <tmp>`
        if external_server_exchange("", "alive", Duration::from_millis(300))
            .await
            .is_some()
        {
            let tmp = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
            let tmp_path = tmp.path().to_string_lossy().into_owned();
            if let Some(res) = external_server_exchange(
                target,
                &format!("file recv {remote_path} {tmp_path}"),
                limit,
            )
            .await
            {
                let msg = String::from_utf8_lossy(&res?).trim().to_owned();
                if msg.contains("[Fail]") {
                    return Err(msg.trim_start_matches("[Fail]").trim().to_owned());
                }
                let data = std::fs::read(&tmp_path)
                    .map_err(|e| format!("读取已接收的鸿蒙设备文件失败：{e}"))?;
                if data.len() > max_bytes {
                    return Err("设备文件超出允许大小".into());
                }
                return Ok(data);
            }
        }
        self.file_recv_local(target, remote_path, max_bytes, limit)
            .await
    }

    async fn file_recv_local(
        &self,
        target: &str,
        remote_path: &str,
        max_bytes: usize,
        limit: Duration,
    ) -> Result<Vec<u8>, String> {
        let session = self.require_session_local(target).await?;
        session.file_recv_bytes(remote_path, max_bytes, limit).await
    }

    pub(crate) async fn tmode_port(
        &self,
        root: &Path,
        target: &str,
        port: u16,
    ) -> Result<(), String> {
        if let Some(res) = call_peer_bridge(
            root,
            &json!({"op": "tmodePort", "target": target, "port": port}),
            Duration::from_secs(10),
        )
        .await
        {
            let resp = res?;
            return match resp["kind"].as_str() {
                Some("err") => Err(resp["message"].as_str().unwrap_or("HDC 桥接失败").into()),
                _ => Ok(()),
            };
        }
        if let Some(res) = external_server_exchange(
            target,
            &format!("tmode port {port}"),
            Duration::from_secs(10),
        )
        .await
        {
            let text = String::from_utf8_lossy(&res?).trim().to_owned();
            if text.contains("[Fail]") {
                return Err(text.trim_start_matches("[Fail]").trim().to_owned());
            }
            return Ok(());
        }
        self.tmode_port_local(target, port).await
    }

    async fn tmode_port_local(&self, target: &str, port: u16) -> Result<(), String> {
        let session = self.require_session_local(target).await?;
        let out = session
            .run_command_collect(
                CMD_UNITY_RUNMODE,
                format!("port {port}").into_bytes(),
                Duration::from_secs(8),
            )
            .await?;
        let text = String::from_utf8_lossy(&out);
        if text.contains("[Fail]") {
            return Err(text.trim().trim_start_matches("[Fail]").trim().to_owned());
        }
        Ok(())
    }

    async fn require_session_local(&self, target: &str) -> Result<ActiveSession, String> {
        if let Some(s) = self.sessions.lock().await.get(target).cloned() {
            if s.is_connected().await {
                return Ok(s);
            }
            if *s.status.read().await == "unauthorized" {
                return Err("手机尚未允许 USB 调试，请解锁手机并在弹窗中点击「允许」".into());
            }
        }
        // 若尚未建立会话，先尝试扫描一次（USB）或自动重连（TCP）
        if target.contains(':') {
            self.connect_tcp_local(target).await?;
        } else {
            let _ = self.list_targets_local().await?;
        }
        let s = self
            .sessions
            .lock()
            .await
            .get(target)
            .cloned()
            .ok_or_else(|| "鸿蒙设备未连接，请检查 USB 数据线或无线调试连接".to_owned())?;
        if !s.is_connected().await {
            if *s.status.read().await == "unauthorized" {
                return Err("手机尚未允许 USB 调试，请解锁手机并在弹窗中点击「允许」".into());
            }
            return Err("鸿蒙设备当前离线，请重新连接后重试".into());
        }
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_headers_and_task_message_roundtrip() {
        let usb = UsbHead {
            flag: USB_PACKET_FLAG,
            option: USB_OPTION_HEADER,
            session_id: 0x1234_5678,
            data_size: 4096,
        };
        let encoded = usb.encode();
        assert_eq!(encoded.len(), USB_HEAD_SIZE);
        assert_eq!(UsbHead::decode(&encoded).unwrap(), usb);

        let hs = SessionHandShake {
            banner: HANDSHAKE_MESSAGE.into(),
            auth_type: AUTH_TYPE_NONE,
            session_id: 99,
            connect_key: "MJE0223A28001647".into(),
            buf: make_tlv("authtype", "1"),
            version: HOST_VERSION_BANNER.into(),
        };
        let msg = TaskMessage {
            channel_id: 0,
            command: CMD_KERNEL_HANDSHAKE,
            payload: hs.encode(),
        };
        let packed = pack_task_message(&msg);
        let unpacked = unpack_task_message(&packed).unwrap();
        assert_eq!(unpacked.channel_id, 0);
        assert_eq!(unpacked.command, CMD_KERNEL_HANDSHAKE);
        assert_eq!(SessionHandShake::decode(&unpacked.payload).unwrap(), hs);
    }

    #[test]
    fn tlv_detects_new_and_legacy_auth_modes() {
        let new_buf = format!(
            "{}{}",
            make_tlv("authtype", "1"),
            make_tlv("devname", "Mate 60")
        );
        assert_eq!(
            detect_daemon_auth_mode(&new_buf),
            AuthVerifyMode::Rsa3072Sha512
        );
        let parsed = parse_tlv(&new_buf);
        assert_eq!(parsed.get("devname").map(String::as_str), Some("Mate 60"));

        // 旧版 daemon 直接发送原始 tokenRSA 或不含 authtype=1
        assert_eq!(
            detect_daemon_auth_mode("legacy-token"),
            AuthVerifyMode::RsaEncrypt
        );
        assert_eq!(
            detect_daemon_auth_mode(&make_tlv("authtype", "0")),
            AuthVerifyMode::RsaEncrypt
        );
    }

    #[test]
    fn parses_external_hdc_target_list() {
        let raw = "MJE0223A28001647\tUSB\tConnected\tlocalhost\n198.51.100.5:5555 TCP Offline localhost\nDEV2 USB Unauthorized\n";
        let rows = parse_external_targets(raw);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].connect_key, "MJE0223A28001647");
        assert!(!rows[0].wifi);
        assert_eq!(rows[0].status, "online");
        assert!(rows[1].wifi);
        assert_eq!(rows[1].status, "offline");
        assert_eq!(rows[2].status, "unauthorized");
    }

    /// 实机探测测试（需连接开启 USB 调试的鸿蒙真机，手动运行 `--ignored --nocapture`）。
    #[tokio::test]
    #[ignore]
    async fn probe_connected_harmony_device() {
        let dir = tempfile::tempdir().unwrap();
        let host = HdcHost::default();
        let mut targets = host.list_targets(dir.path()).await.unwrap();
        eprintln!("Initial targets: {targets:?}");
        // 若首次连接等待授权，最多等 90 秒等待用户在手机弹窗点击「始终允许」
        for _ in 0..180 {
            if targets.iter().any(|t| t.status == "online") {
                break;
            }
            if targets.iter().any(|t| t.auth_denied) {
                eprintln!("Auth denied on device (screen locked or user declined); stopping wait.");
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            targets = host.list_targets(dir.path()).await.unwrap();
        }
        eprintln!("Final targets: {targets:?}");
        let online = targets
            .iter()
            .find(|t| t.status == "online")
            .expect("no online HarmonyOS device");
        let key = &online.connect_key;
        for cmd in [
            "param get const.product.brand",
            "param get const.product.model",
            "param get const.product.name",
            "param get const.product.software.version",
            "param get const.ohos.apiversion",
            "param get const.ohos.fullname",
            "param get const.ohos.releasetype",
            "param get persist.sys.ohos.marketname",
            "param get const.product.marketname",
            "which snapshot_display; which uitest; which uinput; which power-shell; which aa; which bm; which hidumper",
            "hidumper -s DisplayManagerService -a -a | head -n 45",
            "hidumper -s RenderService -a screen | head -n 30",
            "snapshot_display -f /data/local/tmp/xwx_probe.jpeg; ls -la /data/local/tmp/xwx_probe.jpeg",
            "uitest screenCap -p /data/local/tmp/xwx_probe.png; ls -la /data/local/tmp/xwx_probe.png",
            "uitest dumpLayout -p /data/local/tmp/xwx_layout.json; ls -la /data/local/tmp/xwx_layout.json",
            "aa dump -a | head -n 30",
            "bm dump -a | head -n 20",
        ] {
            let out = host
                .shell(dir.path(), key, cmd, Duration::from_secs(10))
                .await;
            eprintln!("=== CMD: {cmd} ===\n{out:?}\n");
        }
        let jpeg = host
            .file_recv_bytes(
                dir.path(),
                key,
                "/data/local/tmp/xwx_probe.jpeg",
                12 * 1024 * 1024,
                Duration::from_secs(10),
            )
            .await;
        eprintln!(
            "RECV JPEG: {:?}",
            jpeg.as_ref().map(|b| (b.len(), &b[..b.len().min(8)]))
        );
        let png = host
            .file_recv_bytes(
                dir.path(),
                key,
                "/data/local/tmp/xwx_probe.png",
                12 * 1024 * 1024,
                Duration::from_secs(10),
            )
            .await;
        eprintln!(
            "RECV PNG: {:?}",
            png.as_ref().map(|b| (b.len(), &b[..b.len().min(8)]))
        );
        let layout = host
            .file_recv_bytes(
                dir.path(),
                key,
                "/data/local/tmp/xwx_layout.json",
                12 * 1024 * 1024,
                Duration::from_secs(10),
            )
            .await;
        eprintln!(
            "RECV LAYOUT: {:?}",
            layout.as_ref().map(|b| (
                b.len(),
                String::from_utf8_lossy(&b[..b.len().min(600)]).into_owned()
            ))
        );
        let _ = host
            .shell(
                dir.path(),
                key,
                "rm -f /data/local/tmp/xwx_probe.jpeg /data/local/tmp/xwx_probe.png /data/local/tmp/xwx_layout.json",
                Duration::from_secs(5),
            )
            .await;
    }

    #[test]
    fn native_rsa_3072_keygen_pem_and_signatures_verify() {
        let pkcs1_der = native_rsa::generate_rsa_3072_pkcs1().expect("generate 3072-bit RSA");
        let comp = RsaComponents::from_pkcs1_der(&pkcs1_der).expect("parse pkcs1");
        assert_eq!(comp.n.len(), 384, "modulus must be 3072 bits (384 bytes)");

        let pri_pem = encode_pem("RSA PRIVATE KEY", &pkcs1_der);
        assert_eq!(pkcs1_from_pem(&pri_pem).unwrap(), pkcs1_der);

        let spki_pem = encode_pem("PUBLIC KEY", &comp.to_spki_der());
        assert!(is_valid_spki_pem(&spki_pem));

        // 验证现代 HDC RSA-3072 PSS SHA-512 签名与 ring RFC 8017 验签完全互通。
        let challenge = b"0123456789abcdef0123456789abcdef";
        let pss_sig = native_rsa::sign(&pkcs1_der, challenge, AuthVerifyMode::Rsa3072Sha512)
            .expect("sign PSS SHA-512");
        assert_eq!(pss_sig.len(), 384);
        let pub_der = comp.to_pkcs1_pub_der();
        ring::signature::UnparsedPublicKey::new(
            &ring::signature::RSA_PSS_2048_8192_SHA512,
            &pub_der,
        )
        .verify(challenge, &pss_sig)
        .expect("ring must verify native PSS SHA-512 signature");

        // 验证旧版 HDC RSA_ENCRYPT (PKCS#1 v1.5 unprefixed) 签名。
        let legacy_sig = native_rsa::sign(&pkcs1_der, challenge, AuthVerifyMode::RsaEncrypt)
            .expect("sign legacy PKCS#1 v1.5");
        assert_eq!(legacy_sig.len(), 384);
        #[cfg(windows)]
        native_rsa::verify_legacy_pkcs1(&pkcs1_der, challenge, &legacy_sig)
            .expect("CNG must verify legacy PKCS#1 v1.5 signature");

        // 验证可兼容读取已存在的 ~/.harmony/hdckey（如 DevEco Studio 或 OpenSSL 生成的 PEM）。
        let keys = load_or_generate_keys().expect("load or generate host keys");
        assert!(is_valid_spki_pem(&keys.public_pem));
        let signed_existing = sign_challenge(
            "test-token-32-bytes-0123456789ab",
            AuthVerifyMode::Rsa3072Sha512,
        )
        .expect("sign with host key");
        assert!(!signed_existing.is_empty());
    }
}
