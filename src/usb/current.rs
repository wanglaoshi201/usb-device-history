//! 使用 Windows SetupAPI 枚举本次扫描时当前存在的 USB PnP 设备。
//!
//! 本模块只产生“当前在线”快照，绝不把扫描时间解释成插入或连接时间。

use std::collections::BTreeMap;
use std::io;

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_IDW, CM_Get_Parent, CR_SUCCESS, DIGCF_ALLCLASSES, DIGCF_PRESENT, HDEVINFO,
    SETUP_DI_REGISTRY_PROPERTY, SP_DEVINFO_DATA, SPDRP_CAPABILITIES, SPDRP_CLASS, SPDRP_CLASSGUID,
    SPDRP_COMPATIBLEIDS, SPDRP_DEVICEDESC, SPDRP_FRIENDLYNAME, SPDRP_HARDWAREID,
    SPDRP_LOCATION_INFORMATION, SPDRP_MFG, SPDRP_REMOVAL_POLICY, SPDRP_SERVICE,
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
    SetupDiGetDeviceInstanceIdW, SetupDiGetDevicePropertyW, SetupDiGetDeviceRegistryPropertyW,
};
use windows::Win32::Devices::Properties::{
    DEVPKEY_Device_BusReportedDeviceDesc, DEVPKEY_Device_ContainerId, DEVPKEY_Device_DriverDate,
    DEVPKEY_Device_DriverDesc, DEVPKEY_Device_DriverProvider, DEVPKEY_Device_DriverVersion,
    DEVPROP_TYPE_FILETIME, DEVPROP_TYPE_GUID, DEVPROP_TYPE_STRING, DEVPROP_TYPE_STRING_INDIRECT,
    DEVPROPKEY, DEVPROPTYPE,
};
use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, HWND};
use windows::core::{GUID, HRESULT, PCWSTR};

use crate::app::{SourceState, SourceStatus};
use crate::registry::stable_serial_from_instance;
use crate::usb::model::{ConnectionState, EvidenceAction, UsbDeepReport, UsbEvidenceRecord};
use crate::vendors::parse_vid_pid;

const SOURCE_NAME: &str = "SetupAPI 当前 USB 设备";
const SOURCE_LOCATOR: &str = "SetupAPI：DIGCF_PRESENT | DIGCF_ALLCLASSES";

/// 当前在线 USB 节点的稳定显示字段。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CurrentUsbProperties {
    pub friendly_name: Option<String>,
    pub description: Option<String>,
    pub manufacturer: Option<String>,
    pub class_name: Option<String>,
    pub class_guid: Option<String>,
    pub service: Option<String>,
    pub hardware_ids: Vec<String>,
    pub compatible_ids: Vec<String>,
    pub parent_id: Option<String>,
    pub location: Option<String>,
    pub removal_policy: Option<String>,
    pub capabilities: Option<String>,
    pub model: Option<String>,
    pub driver_provider: Option<String>,
    pub driver_description: Option<String>,
    pub driver_version: Option<String>,
    pub driver_date: Option<String>,
    pub container_id: Option<String>,
}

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
    pub properties: CurrentUsbProperties,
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
    record_from_property_set(
        device_instance,
        CurrentUsbProperties {
            friendly_name: cleaned(friendly_name),
            description: cleaned(description),
            manufacturer: cleaned(manufacturer),
            class_name: cleaned(class_name),
            ..CurrentUsbProperties::default()
        },
    )
}

/// 从完整 SetupAPI 属性构造当前设备；同时保留 Win7 的 WPD 包装节点。
pub fn record_from_property_set(
    device_instance: &str,
    properties: CurrentUsbProperties,
) -> Option<CurrentUsbDevice> {
    let instance = device_instance.trim();
    let upper = instance.to_ascii_uppercase();
    if !upper.starts_with(r"USB\")
        && !upper.starts_with(r"USBSTOR\")
        && !upper.starts_with(r"SWD\WPDBUSENUM\")
    {
        return None;
    }

    let (vid, pid) = parse_vid_pid(instance);
    let serial = instance
        .split('\\')
        .next_back()
        .and_then(stable_serial_from_instance);
    let display_name = properties
        .friendly_name
        .clone()
        .or_else(|| properties.description.clone())
        .unwrap_or_else(|| instance.to_string());

    Some(CurrentUsbDevice {
        device_instance: instance.to_string(),
        display_name,
        description: properties.description.clone(),
        manufacturer: properties.manufacturer.clone(),
        class_name: properties.class_name.clone(),
        vid,
        pid,
        serial,
        properties,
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
            "设备制造商".to_string(),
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
    if let Some(model) = device
        .properties
        .model
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        evidence
            .raw_fields
            .push(("设备型号".to_string(), model.to_string()));
    }
    for (name, value) in [
        ("Class", device.properties.class_name.as_deref()),
        ("Class GUID", device.properties.class_guid.as_deref()),
        ("Service", device.properties.service.as_deref()),
        ("父设备", device.properties.parent_id.as_deref()),
        ("位置", device.properties.location.as_deref()),
        ("移除策略", device.properties.removal_policy.as_deref()),
        ("设备能力", device.properties.capabilities.as_deref()),
        ("设备制造商", device.properties.manufacturer.as_deref()),
        ("驱动提供商", device.properties.driver_provider.as_deref()),
        ("驱动描述", device.properties.driver_description.as_deref()),
        ("驱动版本", device.properties.driver_version.as_deref()),
        ("驱动日期", device.properties.driver_date.as_deref()),
    ] {
        if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
            evidence
                .raw_fields
                .push((name.to_string(), value.to_string()));
        }
    }
    if !device.properties.hardware_ids.is_empty() {
        evidence.raw_fields.push((
            "硬件 ID".to_string(),
            device.properties.hardware_ids.join("；"),
        ));
    }
    if !device.properties.compatible_ids.is_empty() {
        evidence.raw_fields.push((
            "兼容 ID".to_string(),
            device.properties.compatible_ids.join("；"),
        ));
    }
    evidence.container_id = device.properties.container_id.clone();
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
        let properties = CurrentUsbProperties {
            friendly_name: registry_string(set.0, &info, SPDRP_FRIENDLYNAME),
            description: registry_string(set.0, &info, SPDRP_DEVICEDESC),
            manufacturer: registry_string(set.0, &info, SPDRP_MFG),
            class_name: registry_string(set.0, &info, SPDRP_CLASS),
            class_guid: registry_string(set.0, &info, SPDRP_CLASSGUID),
            service: registry_string(set.0, &info, SPDRP_SERVICE),
            hardware_ids: registry_strings(set.0, &info, SPDRP_HARDWAREID),
            compatible_ids: registry_strings(set.0, &info, SPDRP_COMPATIBLEIDS),
            parent_id: parent_device_id(&info),
            location: registry_string(set.0, &info, SPDRP_LOCATION_INFORMATION),
            removal_policy: registry_u32(set.0, &info, SPDRP_REMOVAL_POLICY)
                .and_then(removal_policy_name),
            capabilities: registry_u32(set.0, &info, SPDRP_CAPABILITIES).map(capabilities_name),
            model: device_property_string(set.0, &info, &DEVPKEY_Device_BusReportedDeviceDesc),
            driver_provider: device_property_string(set.0, &info, &DEVPKEY_Device_DriverProvider),
            driver_description: device_property_string(set.0, &info, &DEVPKEY_Device_DriverDesc),
            driver_version: device_property_string(set.0, &info, &DEVPKEY_Device_DriverVersion),
            driver_date: device_property_filetime(set.0, &info, &DEVPKEY_Device_DriverDate),
            container_id: device_property_guid(set.0, &info, &DEVPKEY_Device_ContainerId),
        };
        if let Some(device) = record_from_property_set(&instance, properties) {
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
    registry_strings(set, info, property).into_iter().next()
}

fn registry_strings(
    set: HDEVINFO,
    info: &SP_DEVINFO_DATA,
    property: SETUP_DI_REGISTRY_PROPERTY,
) -> Vec<String> {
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
        .ok();
    }
    if required == 0 {
        return Vec::new();
    }
    let units: Vec<u16> = buffer[..(required as usize).min(buffer.len())]
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    units
        .split(|unit| *unit == 0)
        .filter(|part| !part.is_empty())
        .filter_map(|part| cleaned(Some(&String::from_utf16_lossy(part))))
        .collect()
}

fn registry_u32(
    set: HDEVINFO,
    info: &SP_DEVINFO_DATA,
    property: SETUP_DI_REGISTRY_PROPERTY,
) -> Option<u32> {
    let mut buffer = [0u8; 4];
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
    (required >= 4).then(|| u32::from_le_bytes(buffer))
}

fn device_property(
    set: HDEVINFO,
    info: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
) -> Option<(DEVPROPTYPE, Vec<u8>)> {
    let mut property_type = DEVPROPTYPE(0);
    let mut buffer = [0u8; 8192];
    let mut required = 0;
    unsafe {
        SetupDiGetDevicePropertyW(
            set,
            info,
            key,
            &mut property_type,
            Some(&mut buffer),
            Some(&mut required),
            0,
        )
        .ok()?;
    }
    Some((
        property_type,
        buffer[..(required as usize).min(buffer.len())].to_vec(),
    ))
}

fn device_property_string(
    set: HDEVINFO,
    info: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
) -> Option<String> {
    let (property_type, bytes) = device_property(set, info, key)?;
    if property_type != DEVPROP_TYPE_STRING && property_type != DEVPROP_TYPE_STRING_INDIRECT {
        return None;
    }
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    cleaned(Some(&String::from_utf16_lossy(&units)))
}

fn device_property_guid(set: HDEVINFO, info: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<String> {
    let (property_type, bytes) = device_property(set, info, key)?;
    if property_type != DEVPROP_TYPE_GUID || bytes.len() < size_of::<GUID>() {
        return None;
    }
    let guid = unsafe { (bytes.as_ptr().cast::<GUID>()).read_unaligned() };
    Some(format!("{guid:?}"))
}

fn device_property_filetime(
    set: HDEVINFO,
    info: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
) -> Option<String> {
    let (property_type, bytes) = device_property(set, info, key)?;
    if property_type != DEVPROP_TYPE_FILETIME || bytes.len() < size_of::<u64>() {
        return None;
    }
    let ticks = u64::from_le_bytes(bytes[..8].try_into().ok()?);
    crate::browser::ie::filetime_ticks_to_utc(ticks).map(|time| time.format("%Y-%m-%d").to_string())
}

fn parent_device_id(info: &SP_DEVINFO_DATA) -> Option<String> {
    let mut parent = 0;
    if unsafe { CM_Get_Parent(&mut parent, info.DevInst, 0) } != CR_SUCCESS {
        return None;
    }
    let mut buffer = [0u16; 4096];
    if unsafe { CM_Get_Device_IDW(parent, &mut buffer, 0) } != CR_SUCCESS {
        return None;
    }
    let length = buffer
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(buffer.len());
    cleaned(Some(&String::from_utf16_lossy(&buffer[..length])))
}

fn removal_policy_name(value: u32) -> Option<String> {
    match value {
        1 => Some("ExpectNoRemoval".to_string()),
        2 => Some("ExpectOrderlyRemoval".to_string()),
        3 => Some("ExpectSurpriseRemoval".to_string()),
        _ => None,
    }
}

fn capabilities_name(value: u32) -> String {
    let mut names = Vec::new();
    for (flag, name) in [
        (0x0000_0002, "EJECTSUPPORTED"),
        (0x0000_0004, "REMOVABLE"),
        (0x0000_0008, "DOCKDEVICE"),
        (0x0000_0010, "UNIQUEID"),
        (0x0000_0020, "SILENTINSTALL"),
        (0x0000_0040, "RAWDEVICEOK"),
        (0x0000_0080, "SURPRISEREMOVALOK"),
        (0x0000_0100, "HARDWAREDISABLED"),
        (0x0000_0200, "NONDYNAMIC"),
    ] {
        if value & flag != 0 {
            names.push(name);
        }
    }
    if names.is_empty() {
        format!("0x{value:08X}")
    } else {
        format!("{} (0x{value:08X})", names.join("|"))
    }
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
    merge_optional(&mut existing.description, candidate.description);
    merge_optional(&mut existing.manufacturer, candidate.manufacturer);
    merge_optional(&mut existing.class_name, candidate.class_name);
    merge_optional(&mut existing.vid, candidate.vid);
    merge_optional(&mut existing.pid, candidate.pid);
    merge_optional(&mut existing.serial, candidate.serial);
    merge_optional(
        &mut existing.properties.friendly_name,
        candidate.properties.friendly_name,
    );
    merge_optional(
        &mut existing.properties.description,
        candidate.properties.description,
    );
    merge_optional(
        &mut existing.properties.manufacturer,
        candidate.properties.manufacturer,
    );
    merge_optional(
        &mut existing.properties.class_name,
        candidate.properties.class_name,
    );
    merge_optional(
        &mut existing.properties.class_guid,
        candidate.properties.class_guid,
    );
    merge_optional(
        &mut existing.properties.service,
        candidate.properties.service,
    );
    merge_values(
        &mut existing.properties.hardware_ids,
        candidate.properties.hardware_ids,
    );
    merge_values(
        &mut existing.properties.compatible_ids,
        candidate.properties.compatible_ids,
    );
    merge_optional(
        &mut existing.properties.parent_id,
        candidate.properties.parent_id,
    );
    merge_optional(
        &mut existing.properties.location,
        candidate.properties.location,
    );
    merge_optional(
        &mut existing.properties.removal_policy,
        candidate.properties.removal_policy,
    );
    merge_optional(
        &mut existing.properties.capabilities,
        candidate.properties.capabilities,
    );
    merge_optional(&mut existing.properties.model, candidate.properties.model);
    merge_optional(
        &mut existing.properties.driver_provider,
        candidate.properties.driver_provider,
    );
    merge_optional(
        &mut existing.properties.driver_description,
        candidate.properties.driver_description,
    );
    merge_optional(
        &mut existing.properties.driver_version,
        candidate.properties.driver_version,
    );
    merge_optional(
        &mut existing.properties.driver_date,
        candidate.properties.driver_date,
    );
    merge_optional(
        &mut existing.properties.container_id,
        candidate.properties.container_id,
    );
}

fn merge_optional(target: &mut Option<String>, candidate: Option<String>) {
    if target.is_none() {
        *target = candidate;
    }
}

fn merge_values(target: &mut Vec<String>, candidate: Vec<String>) {
    target.extend(candidate);
    target.sort_by_key(|value| value.to_ascii_uppercase());
    target.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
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
