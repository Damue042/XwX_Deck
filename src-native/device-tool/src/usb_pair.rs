//! Request the standard iOS trust dialog for one wired device through macOS.
//! Called in a short-lived subprocess because Apple's synchronous calls can block.
use crate::Result;
use core_foundation::{
    array::{CFArray, CFArrayRef},
    base::{CFType, CFTypeRef, TCFType},
    boolean::CFBoolean,
    string::{CFString, CFStringRef},
};
use libloading::{Library, Symbol};
use std::ffi::c_void;

type Device = *const c_void;
type Operation = unsafe extern "C" fn(Device) -> u32;

pub fn request(udid: &str) -> Result<&'static str> {
    with_wired_device(udid, |md, device, connected| unsafe {
        if connected != 0 {
            return pairing_result(connected);
        }
        let pair: Symbol<Operation> = md.get(b"AMDevicePair")?;
        pairing_result(pair(device))
    })
}

pub fn product_version(udid: &str) -> Result<String> {
    with_wired_device(udid, |md, device, connected| unsafe {
        if connected != 0 {
            return Err(format!("无法连接 USB 设备（0x{connected:08X}）").into());
        }
        let start: Symbol<Operation> = md.get(b"AMDeviceStartSession")?;
        let stop: Symbol<Operation> = md.get(b"AMDeviceStopSession")?;
        let read: Symbol<unsafe extern "C" fn(Device, CFStringRef, CFStringRef) -> CFTypeRef> =
            md.get(b"AMDeviceCopyValue")?;
        let status = start(device);
        if status != 0 {
            return Err(format!("无法读取已信任设备的 iOS 版本（0x{status:08X}）").into());
        }
        let key = CFString::new("ProductVersion");
        let value = read(device, std::ptr::null(), key.as_concrete_TypeRef());
        stop(device);
        if value.is_null() {
            return Err("手机未返回 iOS 版本".into());
        }
        CFType::wrap_under_create_rule(value)
            .downcast::<CFString>()
            .map(|version| version.to_string())
            .ok_or_else(|| "手机返回的 iOS 版本无效".into())
    })
}

pub fn enable_wireless(udid: &str) -> Result<&'static str> {
    with_wired_device(udid, |md, device, connected| unsafe {
        if connected != 0 {
            return Err(format!("无法连接 USB 设备（0x{connected:08X}）").into());
        }
        let start: Symbol<Operation> = md.get(b"AMDeviceStartSession")?;
        let stop: Symbol<Operation> = md.get(b"AMDeviceStopSession")?;
        let read: Symbol<unsafe extern "C" fn(Device, CFStringRef, CFStringRef) -> CFTypeRef> =
            md.get(b"AMDeviceCopyValue")?;
        let set: Symbol<unsafe extern "C" fn(Device, CFStringRef, CFStringRef, CFTypeRef) -> u32> =
            md.get(b"AMDeviceSetValue")?;
        let status = start(device);
        if status != 0 {
            return Err(
                format!("无法打开已配对设备的会话（0x{status:08X}）。请解锁后重试。").into(),
            );
        }
        let domain = CFString::new("com.apple.mobile.wireless_lockdown");
        let key = CFString::new("EnableWifiConnections");
        let enabled = || -> Result<bool> {
            let value = read(
                device,
                domain.as_concrete_TypeRef(),
                key.as_concrete_TypeRef(),
            );
            if value.is_null() {
                return Err("手机未返回无线连接设置，请解锁后重试。".into());
            }
            CFType::wrap_under_create_rule(value)
                .downcast::<CFBoolean>()
                .map(bool::from)
                .ok_or_else(|| "手机返回了无效的无线连接设置".into())
        };
        let result = enable_if_needed(enabled, || {
            let status = set(
                device,
                domain.as_concrete_TypeRef(),
                key.as_concrete_TypeRef(),
                CFBoolean::true_value().as_CFTypeRef(),
            );
            if status != 0 {
                return Err(format!("开启无线连接失败（0x{status:08X}）").into());
            }
            Ok(())
        });
        stop(device);
        result
    })
}

fn enable_if_needed(
    read: impl Fn() -> Result<bool>,
    enable: impl FnOnce() -> Result<()>,
) -> Result<&'static str> {
    if read()? {
        return Ok("alreadyEnabled");
    }
    enable()?;
    if read()? {
        Ok("enabled")
    } else {
        Err("手机尚未启用无线连接".into())
    }
}

fn with_wired_device<T>(
    udid: &str,
    operation: impl FnOnce(&Library, Device, u32) -> Result<T>,
) -> Result<T> {
    crate::identifier(udid)?;
    // Load only Apple's system framework, and handle missing symbols as ordinary errors.
    unsafe {
        let md =
            Library::new("/System/Library/PrivateFrameworks/MobileDevice.framework/MobileDevice")?;
        let list: Symbol<unsafe extern "C" fn() -> CFArrayRef> = md.get(b"AMDCreateDeviceList")?;
        let interface: Symbol<Operation> = md.get(b"AMDeviceGetInterfaceType")?;
        let identifier: Symbol<unsafe extern "C" fn(Device) -> CFStringRef> =
            md.get(b"AMDeviceCopyDeviceIdentifier")?;
        let connect: Symbol<Operation> = md.get(b"AMDeviceConnect")?;
        let disconnect: Symbol<Operation> = md.get(b"AMDeviceDisconnect")?;
        let devices = list();
        if devices.is_null() {
            return Err("Mac 尚未发现 USB 设备。请解锁手机并重新插线。".into());
        }
        // The array owns its device references until after disconnect.
        let devices = CFArray::<Device>::wrap_under_create_rule(devices);
        for value in devices.iter() {
            let device = *value;
            if interface(device) != 1 {
                continue;
            }
            let id = identifier(device);
            if id.is_null()
                || !CFString::wrap_under_create_rule(id)
                    .to_string()
                    .eq_ignore_ascii_case(udid)
            {
                continue;
            }
            let connected = connect(device);
            let result = operation(&md, device, connected);
            if connected == 0 {
                disconnect(device);
            }
            return result;
        }
    }
    Err("没有找到所选的 USB 设备。请解锁手机并重新插线。".into())
}

fn pairing_result(status: u32) -> Result<&'static str> {
    match status {
        0 => Ok("paired"),
        0xe8000096 => Ok("pending"),
        0xe800001a => Ok("locked"),
        0xe8000095 => Err("手机拒绝了配对。需要连接时，请重新插线后点「重试连接」。".into()),
        _ => Err(format!("Mac 无法完成 USB 配对（0x{status:08X}）。请解锁手机后重试。").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn only_enable_when_off_and_check_the_result_on_the_phone() {
        let setting = Cell::new(false);
        assert_eq!(
            enable_if_needed(
                || Ok(setting.get()),
                || {
                    setting.set(true);
                    Ok(())
                }
            )
            .unwrap(),
            "enabled"
        );
        assert_eq!(
            enable_if_needed(|| Ok(setting.get()), || panic!("already enabled")).unwrap(),
            "alreadyEnabled"
        );
        assert!(enable_if_needed(|| Ok(false), || Ok(())).is_err());
    }
}
