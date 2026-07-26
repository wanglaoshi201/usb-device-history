//! 使用 Windows SetupAPI 枚举本次扫描时当前存在的 USB PnP 设备。
//!
//! 本模块只产生“当前在线”快照，绝不把扫描时间解释成插入或连接时间。

use std::collections::BTreeMap;
use std::io;

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_ALLCLASSES, DIGCF_PRESENT, HDEVINFO, SETUP_DI_REGISTRY_PROPERTY, SP_DEVINFO_DATA,
    SPDRP_CLASS, SPDRP_DEVICEDESC, SPDRP_FRIENDLYNAME, SPDRP_MFG, SetupDiDestroyDeviceInfoList,
    SetupDiEnumDeviceInfo, SetupDiGetClassDevsW, SetupDiGetDeviceInstanceIdW,
    SetupDiGetDeviceRegistryPropertyW,
};
use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, HWND};
use windows::core::{HRESULT, PCWSTR};

use crate::app::{SourceState, SourceStatus};
use crate::registry::stable_serial_from_instance;
use crate::usb::model::{ConnectionState, EvidenceAction, UsbDeepReport, UsbEvidenceRecord};
use crate::vendors::parse_vid_pid;

const SOURCE_NAME: &str = "SetupAPI 当前 USB 设备";
const SOURCE_LOCATOR: &str = "SetupAPI：DIGCF_PRESENT | DIGCF_ALLCLASSES";

/// 当前在线 USB 节点的稳定显示字段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentUsbDevice {
    pub device_instance: String,
    pub display_name: String,
    pub description: Option<String>,
    pub manufacturer: Option<String>,
    pub class_name: Option<String>,
    pub vid: Option<String>,
    pub pid: Option<String>,
    pub serial: Option<String>,
}

/// 当前快照采集器的输出；设备列表只用于确定性去重，证据进入统一关联器。
pub struct CurrentUsbReport {
    pub source: SourceStatus,
    pub evidence: Vec<UsbEvidenceRecord>,
}

/// 从 SetupAPI 属性构造当前设备；非 USB/USBSTOR 实例直接跳过。
pub fn record_from_properties(
    device_instance: &str,
    friendly_name: Option<&str>,
    description: Option<&str>,
    manufacturer: Option<&str>,
    class_name: Option<&str>,
) -> Option<CurrentUsbDevice> {
    let instance = device_instance.trim();
    let upper = instance.to_ascii_uppercase();
    if !upper.starts_with(r"USB\") && !upper.starts_with(r"USBSTOR\") {
        return None;
    }

    let parts: Vec<_> = instance.split('\\').collect();
    let vendor_product = parts.get(1).copied().unwrap_or_default();
    let (vid, pid) = parse_vid_pid(vendor_product);
    let serial = parts
        .last()
        .copied()
        .filter(|_| parts.len() >= 3)
        .and_then(stable_serial_from_instance);
    let description = cleaned(description);
    let friendly_name = cleaned(friendly_name);
    let display_name = friendly_name
        .clone()
        .or_else(|| description.clone())
        .unwrap_or_else(|| instance.to_string());

    Some(CurrentUsbDevice {
        device_instance: instance.to_string(),
        display_name,
        description,
        manufacturer: cleaned(manufacturer),
        class_name: cleaned(class_name),
        vid,
        pid,
        serial,
    })
}

/// 把当前设备转换为无历史时间的统一证据。
pub fn evidence_from_current(device: &CurrentUsbDevice) -> UsbEvidenceRecord {
    let mut evidence =
        UsbEvidenceRecord::new(EvidenceAction::Present, None, SOURCE_NAME, SOURCE_LOCATOR)
            .with_device_instance(device.device_instance.clone());
    evidence.vid = device.vid.clone();
    evidence.pid = device.pid.clone();
    evidence.serial = device.serial.clone();
    evidence.raw_fields = vec![
        ("设备名称".to_string(), device.display_name.clone()),
        (
            "设备描述".to_string(),
            device
                .description
                .clone()
                .unwrap_or_else(|| "未提供".to_string()),
        ),
        (
            "厂商".to_string(),
            device
                .manufacturer
                .clone()
                .unwrap_or_else(|| "未提供".to_string()),
        ),
        (
            "设备类别".to_string(),
            device
                .class_name
                .clone()
                .unwrap_or_else(|| "未提供".to_string()),
        ),
        (
            "判读说明".to_string(),
            "设备在本次扫描时当前在线；扫描时间不是插入时间或连接时间。".to_string(),
        ),
    ];
    evidence
}

/// 按不区分大小写的设备实例去重，并保留信息更完整的记录。
pub fn deduplicate_devices(devices: Vec<CurrentUsbDevice>) -> Vec<CurrentUsbDevice> {
    let mut unique = BTreeMap::<String, CurrentUsbDevice>::new();
    for device in devices {
        let key = device.device_instance.to_ascii_uppercase();
        match unique.get_mut(&key) {
            Some(existing) => merge_device(existing, device),
            None => {
                unique.insert(key, device);
            }
        }
    }
    unique.into_values().collect()
}

/// 当前来源成功时明确投影在线/未检测到；来源失败时不作状态猜测。
pub fn project_profile_states(report: &mut UsbDeepReport, source: &SourceStatus) {
    let source_available = matches!(source.state, SourceState::Available | SourceState::Empty);
    for profile in &mut report.profiles {
        if !source_available {
            profile.state = ConnectionState::Unknown;
            continue;
        }
        let present = profile.evidence_ids.iter().any(|id| {
            report.evidence.iter().any(|record| {
                record.id == *id
                    && record.action == EvidenceAction::Present
                    && record.source_name == SOURCE_NAME
            })
        });
        profile.state = if present {
            ConnectionState::Present
        } else {
            ConnectionState::NotPresent
        };
    }
}

/// 执行当前设备快照；单个属性缺失不会丢弃该设备。
pub fn collect_current_usb_evidence() -> CurrentUsbReport {
    match collect_devices() {
        Ok(devices) => {
            let devices = deduplicate_devices(devices);
            let source = SourceStatus::new(
                SOURCE_NAME,
                if devices.is_empty() {
                    SourceState::Empty
                } else {
                    SourceState::Available
                },
            );
            let evidence = devices.iter().map(evidence_from_current).collect();
            CurrentUsbReport { source, evidence }
        }
        Err(error) => CurrentUsbReport {
            source: SourceStatus::from_io_error(SOURCE_NAME, &error),
            evidence: Vec::new(),
        },
    }
}

fn collect_devices() -> io::Result<Vec<CurrentUsbDevice>> {
    let handle = unsafe {
        SetupDiGetClassDevsW(
            None,
            PCWSTR::null(),
            HWND::default(),
            DIGCF_PRESENT | DIGCF_ALLCLASSES,
        )
        .map_err(io::Error::other)?
    };
    let set = DeviceInfoSet(handle);
    let mut devices = Vec::new();
    let mut index = 0;

    loop {
        let mut info = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        match unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut info) } {
            Ok(()) => {}
            Err(error) if error.code() == HRESULT::from_win32(ERROR_NO_MORE_ITEMS.0) => break,
            Err(error) => return Err(io::Error::other(error)),
        }
        index += 1;

        let Some(instance) = device_instance_id(set.0, &info) else {
            continue;
        };
        if let Some(device) = record_from_properties(
            &instance,
            registry_string(set.0, &info, SPDRP_FRIENDLYNAME).as_deref(),
            registry_string(set.0, &info, SPDRP_DEVICEDESC).as_deref(),
            registry_string(set.0, &info, SPDRP_MFG).as_deref(),
            registry_string(set.0, &info, SPDRP_CLASS).as_deref(),
        ) {
            devices.push(device);
        }
    }
    Ok(devices)
}

fn device_instance_id(set: HDEVINFO, info: &SP_DEVINFO_DATA) -> Option<String> {
    let mut buffer = [0u16; 4096];
    let mut required = 0;
    unsafe {
        SetupDiGetDeviceInstanceIdW(set, info, Some(&mut buffer), Some(&mut required)).ok()?;
    }
    let length = buffer
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..length]))
}

fn registry_string(
    set: HDEVINFO,
    info: &SP_DEVINFO_DATA,
    property: SETUP_DI_REGISTRY_PROPERTY,
) -> Option<String> {
    let mut buffer = [0u8; 8192];
    let mut required = 0;
    unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            set,
            info,
            property,
            None,
            Some(&mut buffer),
            Some(&mut required),
        )
        .ok()?;
    }
    let units: Vec<u16> = buffer[..(required as usize).min(buffer.len())]
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    cleaned(Some(&String::from_utf16_lossy(&units)))
}

fn cleaned(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn merge_device(existing: &mut CurrentUsbDevice, candidate: CurrentUsbDevice) {
    if name_quality(&candidate.display_name) > name_quality(&existing.display_name) {
        existing.display_name = candidate.display_name;
    }
    if existing.description.is_none() {
        existing.description = candidate.description;
    }
    if existing.manufacturer.is_none() {
        existing.manufacturer = candidate.manufacturer;
    }
    if existing.class_name.is_none() {
        existing.class_name = candidate.class_name;
    }
    if existing.vid.is_none() {
        existing.vid = candidate.vid;
    }
    if existing.pid.is_none() {
        existing.pid = candidate.pid;
    }
    if existing.serial.is_none() {
        existing.serial = candidate.serial;
    }
}

fn name_quality(value: &str) -> usize {
    let lower = value.to_ascii_lowercase();
    if lower == "usb device" || lower == "unknown usb device" {
        0
    } else {
        value.chars().count()
    }
}

struct DeviceInfoSet(HDEVINFO);

impl Drop for DeviceInfoSet {
    fn drop(&mut self) {
        let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}
