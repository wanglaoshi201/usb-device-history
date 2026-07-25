use crate::device::UsbDevice;
use std::io;
use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;

const REGISTRY_PATHS: &[(&str, &str)] = &[
    ("USB Storage", r"SYSTEM\CurrentControlSet\Enum\USBSTOR"),
    ("USB Devices", r"SYSTEM\CurrentControlSet\Enum\USB"),
];

/// Collect USB devices from a specific registry path
fn collect_devices_from_path(category: &str, registry_path: &str) -> io::Result<Vec<UsbDevice>> {
    let mut devices = Vec::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let root_key = hklm.open_subkey(registry_path)?;

    for device_type in root_key.enum_keys() {
        let device_type = device_type?;
        let device_type_key = root_key.open_subkey(&device_type)?;

        for serial in device_type_key.enum_keys() {
            let serial = serial?;
            let serial_key = device_type_key.open_subkey(&serial)?;

            devices.push(UsbDevice::from_registry(
                category.to_owned(),
                device_type.clone(),
                serial,
                &serial_key,
            ));
        }
    }

    Ok(devices)
}

/// 顺序读取两个 USB 注册表分支。
///
/// 调用方在后台线程执行本函数，因此这里不再创建异步运行时。
pub fn collect_devices() -> io::Result<Vec<UsbDevice>> {
    let mut devices = Vec::new();
    for (category, path) in REGISTRY_PATHS {
        devices.extend(collect_devices_from_path(category, path)?);
    }
    Ok(devices)
}
