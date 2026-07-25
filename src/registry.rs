use crate::app::{SourceState, SourceStatus};
use crate::device::UsbDevice;
use crate::usb::model::{EvidenceAction, UsbEvidenceRecord};
use crate::vendors::parse_vid_pid;
use std::io;
use winreg::RegKey;
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, REG_EXPAND_SZ, REG_MULTI_SZ, REG_SZ};
use winreg::types::FromRegValue;

const MAX_REGISTRY_CANDIDATES: usize = 50_000;
const DEVICE_BRANCHES: &[(&str, &str, &str)] = &[
    (
        "USB 注册表设备",
        "USB Devices",
        r"SYSTEM\CurrentControlSet\Enum\USB",
    ),
    (
        "USBSTOR 注册表设备",
        "USB Storage",
        r"SYSTEM\CurrentControlSet\Enum\USBSTOR",
    ),
];
const IDENTITY_BRANCHES: &[(&str, &str)] = &[
    (
        "USB DeviceClasses",
        r"SYSTEM\CurrentControlSet\Control\DeviceClasses",
    ),
    (
        "Windows Portable Devices",
        r"SOFTWARE\Microsoft\Windows Portable Devices\Devices",
    ),
    (
        "SWD WPDBUSENUM",
        r"SYSTEM\CurrentControlSet\Enum\SWD\WPDBUSENUM",
    ),
];

/// 注册表 USB 采集结果；每个分支失败时仍保留其他分支已取得的证据。
#[derive(Debug, Clone, Default)]
pub struct RegistryEvidenceReport {
    pub devices: Vec<UsbDevice>,
    pub evidence: Vec<UsbEvidenceRecord>,
    pub sources: Vec<SourceStatus>,
}

#[derive(Debug)]
struct DeviceBranchReport {
    devices: Vec<UsbDevice>,
    truncated: bool,
}

#[derive(Debug)]
struct IdentityBranchReport {
    evidence: Vec<UsbEvidenceRecord>,
    truncated: bool,
    candidate_count: usize,
}

/// 从迭代器保留至多 `limit` 项，并只多读取一项判断是否真正超限。
pub(crate) fn take_limited<I>(mut iterator: I, limit: usize) -> (Vec<I::Item>, bool)
where
    I: Iterator,
{
    let items = iterator.by_ref().take(limit).collect();
    let truncated = iterator.next().is_some();
    (items, truncated)
}

/// 将旧版 USB/USBSTOR 库存设备转换为不带虚构时间的统一证据。
pub fn device_to_evidence(device: &UsbDevice) -> UsbEvidenceRecord {
    let mut evidence = UsbEvidenceRecord::new(
        EvidenceAction::Seen,
        None,
        "USB 设备注册表库存",
        r"HKLM\SYSTEM\CurrentControlSet\Enum\USB、USBSTOR",
    );
    evidence.vid = device.vid.clone();
    evidence.pid = device.pid.clone();
    evidence.container_id = device.container_id.clone();

    let serial = device.serial_number.trim();
    if !serial.is_empty() {
        evidence.serial = Some(serial.to_string());
    }
    if !device.vendor_product.trim().is_empty() && !serial.is_empty() {
        evidence.device_instance =
            Some(format!(r"USB\{}\{}", device.vendor_product.trim(), serial));
    }

    evidence.raw_fields = vec![
        ("设备名称".to_string(), device.display_name().to_string()),
        (
            "设备类别".to_string(),
            device.device_category.as_str().to_string(),
        ),
        (
            "厂商".to_string(),
            device
                .vendor_name
                .clone()
                .unwrap_or_else(|| "未知".to_string()),
        ),
        ("注册表设备类型".to_string(), device.vendor_product.clone()),
    ];
    if let Some(parent_id) = &device.parent_id {
        evidence
            .raw_fields
            .push(("ParentId".to_string(), parent_id.clone()));
    }
    if let Some(class_guid) = &device.class_guid {
        evidence
            .raw_fields
            .push(("ClassGUID".to_string(), class_guid.clone()));
    }
    evidence
}

/// 只接受 Windows USB 注册表身份的结构标记，不接受普通文本中的 `usb` 单词。
pub fn is_usb_registry_identity(identity: &str) -> bool {
    let upper = identity.replace('#', r"\").to_ascii_uppercase();
    upper.contains(r"USB\VID_") || upper.contains("USBSTOR") || upper.contains(r"SWD\WPDBUSENUM")
}

/// 从结构化设备身份中保守提取序列号；不确定时返回空值。
pub(crate) fn extract_serial_from_identity(identity: &str) -> Option<String> {
    let canonical = identity.replace('#', r"\");
    let parts: Vec<&str> = canonical
        .split('\\')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();

    if let Some(index) = parts
        .iter()
        .position(|part| part.to_ascii_uppercase().contains("VID_"))
    {
        if let Some(serial) = parts
            .get(index + 1)
            .copied()
            .filter(|part| is_serial_part(part))
        {
            return Some(serial.to_string());
        }
    }

    parts
        .iter()
        .rev()
        .copied()
        .find_map(|part| is_serial_part(part).then(|| part.to_string()))
}

fn is_serial_part(part: &str) -> bool {
    let upper = part.to_ascii_uppercase();
    !upper.is_empty()
        && upper
            .chars()
            .any(|character| character.is_ascii_alphanumeric())
        && upper != "USB"
        && upper != "USBSTOR"
        && upper != "SWD"
        && upper != "WPDBUSENUM"
        && !upper.contains("VID_")
        && !upper.starts_with("DISK&VEN_")
        && !upper.starts_with("_??_USBSTOR")
        && !upper.starts_with("??")
        && !(upper.starts_with('{') && upper.ends_with('}'))
}

/// 读取 USB/USBSTOR 下的设备实例；所有句柄仅申请 KEY_READ。
fn collect_devices_from_path(
    category: &str,
    registry_path: &str,
) -> io::Result<DeviceBranchReport> {
    let mut devices = Vec::new();
    let mut truncated = false;
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let root_key = hklm.open_subkey_with_flags(registry_path, KEY_READ)?;
    let (device_types, device_types_truncated) =
        take_limited(root_key.enum_keys(), MAX_REGISTRY_CANDIDATES);
    let mut candidate_count = device_types.len();
    truncated |= device_types_truncated;

    for device_type in device_types {
        let device_type = device_type?;
        let device_type_key = root_key.open_subkey_with_flags(&device_type, KEY_READ)?;
        let remaining = MAX_REGISTRY_CANDIDATES.saturating_sub(candidate_count);
        let (serials, has_more) = take_limited(device_type_key.enum_keys(), remaining);
        candidate_count += serials.len();

        for serial in serials {
            let serial = serial?;
            let serial_key = device_type_key.open_subkey_with_flags(&serial, KEY_READ)?;
            devices.push(UsbDevice::from_registry(
                category.to_owned(),
                device_type.clone(),
                serial,
                &serial_key,
            ));
        }
        if has_more {
            truncated = true;
            break;
        }
    }

    Ok(DeviceBranchReport { devices, truncated })
}

/// 读取全部注册表 USB 分支并生成统一证据。
pub fn collect_registry_evidence() -> RegistryEvidenceReport {
    let mut report = RegistryEvidenceReport::default();

    for (source_name, category, path) in DEVICE_BRANCHES {
        match collect_devices_from_path(category, path) {
            Ok(branch) => {
                report
                    .evidence
                    .extend(branch.devices.iter().map(device_to_evidence));
                report.sources.push(success_status(
                    source_name,
                    path,
                    branch.devices.len(),
                    branch.truncated,
                ));
                report.devices.extend(branch.devices);
            }
            Err(error) => report.sources.push(error_status(source_name, path, &error)),
        }
    }

    for (source_name, path) in IDENTITY_BRANCHES {
        match collect_identity_branch(source_name, path) {
            Ok(branch) => {
                report.sources.push(success_status(
                    source_name,
                    path,
                    branch.evidence.len(),
                    branch.truncated,
                ));
                if let Some(status) = report.sources.last_mut() {
                    status.detail = Some(format!(
                        r"HKLM\{path}：检查 {} 个候选，生成 {} 条证据{}",
                        branch.candidate_count,
                        branch.evidence.len(),
                        if branch.truncated {
                            "（达到 50000 项上限）"
                        } else {
                            ""
                        }
                    ));
                }
                report.evidence.extend(branch.evidence);
            }
            Err(error) => report.sources.push(error_status(source_name, path, &error)),
        }
    }

    report
}

/// 保留旧调用方的合并语义；任一 USB/USBSTOR 分支失败仍返回错误。
pub fn collect_devices() -> io::Result<Vec<UsbDevice>> {
    let mut devices = Vec::new();
    for (_, category, path) in DEVICE_BRANCHES {
        devices.extend(collect_devices_from_path(category, path)?.devices);
    }
    Ok(devices)
}

/// 深度优先枚举键名、完整相对路径和字符串值，候选总数达到上限后立即停止。
fn collect_identity_branch(
    source_name: &'static str,
    registry_path: &'static str,
) -> io::Result<IdentityBranchReport> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let root = hklm.open_subkey_with_flags(registry_path, KEY_READ)?;
    let mut stack = vec![String::new()];
    let mut evidence = Vec::new();
    let mut candidate_count = 0usize;
    let mut truncated = false;

    while let Some(relative_path) = stack.pop() {
        let opened = if relative_path.is_empty() {
            None
        } else {
            Some(root.open_subkey_with_flags(&relative_path, KEY_READ)?)
        };
        let key = opened.as_ref().unwrap_or(&root);

        let remaining = MAX_REGISTRY_CANDIDATES.saturating_sub(candidate_count);
        let (values, values_truncated) = take_limited(key.enum_values(), remaining);
        candidate_count += values.len();
        for value in values {
            let (value_name, data) = value?;
            if matches!(data.vtype, REG_SZ | REG_EXPAND_SZ | REG_MULTI_SZ) {
                let identity = String::from_reg_value(&data)?;
                if is_usb_registry_identity(&identity) {
                    let locator = registry_locator(registry_path, &relative_path);
                    evidence.push(identity_to_evidence(
                        &identity,
                        source_name,
                        &locator,
                        Some((&value_name, &relative_path)),
                    ));
                }
            }
        }
        if values_truncated {
            truncated = true;
            break;
        }

        let remaining = MAX_REGISTRY_CANDIDATES.saturating_sub(candidate_count);
        let (children, children_truncated) = take_limited(key.enum_keys(), remaining);
        candidate_count += children.len();
        for child in children {
            let child = child?;
            let child_path = if relative_path.is_empty() {
                child.clone()
            } else {
                format!(r"{relative_path}\{child}")
            };
            let child_identity = is_usb_registry_identity(&child);
            let path_first_becomes_usb =
                !is_usb_registry_identity(&relative_path) && is_usb_registry_identity(&child_path);
            if child_identity || path_first_becomes_usb {
                let locator = registry_locator(registry_path, &child_path);
                let identity = if child_identity { &child } else { &child_path };
                evidence.push(identity_to_evidence(
                    identity,
                    source_name,
                    &locator,
                    Some(("", &child_path)),
                ));
            }
            stack.push(child_path);
        }
        if children_truncated {
            truncated = true;
            break;
        }
    }

    Ok(IdentityBranchReport {
        evidence,
        truncated,
        candidate_count,
    })
}

fn identity_to_evidence(
    identity: &str,
    source_name: &str,
    source_locator: &str,
    registry_context: Option<(&str, &str)>,
) -> UsbEvidenceRecord {
    let mut evidence =
        UsbEvidenceRecord::new(EvidenceAction::Seen, None, source_name, source_locator);
    let (vid, pid) = parse_vid_pid(identity);
    evidence.vid = vid;
    evidence.pid = pid;
    evidence.serial = extract_serial_from_identity(identity);
    evidence.device_instance = Some(identity.to_string());
    if identity.to_ascii_uppercase().contains("USBSTOR") {
        evidence.storage_id = Some(identity.to_string());
    }
    evidence
        .raw_fields
        .push(("原始身份".to_string(), identity.to_string()));
    if let Some((value_name, relative_path)) = registry_context {
        if !value_name.is_empty() {
            evidence
                .raw_fields
                .push(("注册表值名".to_string(), value_name.to_string()));
        }
        if !relative_path.is_empty() {
            evidence
                .raw_fields
                .push(("注册表相对路径".to_string(), relative_path.to_string()));
        }
    }
    evidence
}

fn registry_locator(registry_path: &str, relative_path: &str) -> String {
    if relative_path.is_empty() {
        format!(r"HKLM\{registry_path}")
    } else {
        format!(r"HKLM\{registry_path}\{relative_path}")
    }
}

fn success_status(name: &'static str, path: &str, count: usize, truncated: bool) -> SourceStatus {
    SourceStatus {
        name,
        state: if truncated {
            SourceState::Truncated
        } else if count == 0 {
            SourceState::Empty
        } else {
            SourceState::Available
        },
        detail: Some(format!(
            r"HKLM\{path}：{} 条{}",
            count,
            if truncated {
                "（达到 50000 项上限）"
            } else {
                ""
            }
        )),
    }
}

fn error_status(name: &'static str, path: &str, error: &io::Error) -> SourceStatus {
    let mut status = SourceStatus::from_io_error(name, error);
    status.detail = Some(format!(r"HKLM\{path}：{error}"));
    status
}

#[cfg(test)]
mod tests {
    use super::{extract_serial_from_identity, take_limited};

    #[test]
    fn exact_limit_is_not_truncated() {
        let (items, truncated) = take_limited(0..3, 3);

        assert_eq!(items, vec![0, 1, 2]);
        assert!(!truncated);
    }

    #[test]
    fn limit_plus_one_is_truncated_and_keeps_the_prefix() {
        let (items, truncated) = take_limited(0..4, 3);

        assert_eq!(items, vec![0, 1, 2]);
        assert!(truncated);
    }

    #[test]
    fn punctuation_is_not_treated_as_a_serial_number() {
        assert_eq!(
            extract_serial_from_identity(
                r"##?#USBSTOR#Disk&Ven_SanDisk&Prod_Ultra#{53f56307-b6bf-11d0-94f2-00a0c91efb8b}"
            ),
            None
        );
    }
}
