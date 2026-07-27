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

/// 单个已打开注册表根下的增量结果；节点错误不清空已取得的兄弟记录。
#[derive(Debug)]
struct BranchScan<T> {
    records: Vec<T>,
    candidate_count: usize,
    truncated: bool,
    access_denied_count: usize,
    access_denied_detail: Option<String>,
    failed_count: usize,
    failed_detail: Option<String>,
}

impl<T> Default for BranchScan<T> {
    fn default() -> Self {
        Self {
            records: Vec::new(),
            candidate_count: 0,
            truncated: false,
            access_denied_count: 0,
            access_denied_detail: None,
            failed_count: 0,
            failed_detail: None,
        }
    }
}

impl<T> BranchScan<T> {
    fn record_error(&mut self, error: io::Error) {
        if error.kind() == io::ErrorKind::PermissionDenied {
            self.access_denied_count += 1;
            self.access_denied_detail
                .get_or_insert_with(|| error.to_string());
        } else {
            self.failed_count += 1;
            self.failed_detail.get_or_insert_with(|| error.to_string());
        }
    }

    fn source_status(&self, name: &'static str, path: &str) -> SourceStatus {
        let state = if self.failed_count > 0 {
            SourceState::Failed
        } else if self.access_denied_count > 0 {
            SourceState::AccessDenied
        } else if self.truncated {
            SourceState::Truncated
        } else if self.records.is_empty() {
            SourceState::Empty
        } else {
            SourceState::Available
        };
        let mut detail = format!(
            r"HKLM\{path}：检查 {} 个候选，已保留 {} 条",
            self.candidate_count,
            self.records.len()
        );
        let error_count = self.failed_count + self.access_denied_count;
        if error_count > 0 {
            let representative = self
                .failed_detail
                .as_deref()
                .or(self.access_denied_detail.as_deref())
                .unwrap_or("未知错误");
            detail.push_str(&format!(
                "；部分节点失败（{error_count} 处：读取失败 {}，权限不足 {}；代表错误：{representative}）",
                self.failed_count, self.access_denied_count
            ));
        }
        if self.truncated {
            detail.push_str("；达到 50000 项上限，结果未完整");
        }
        SourceStatus {
            name,
            state,
            detail: Some(detail),
        }
    }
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

/// 过滤 Windows 根据端口拓扑生成的实例片段和既有占位串，只保留稳定序列号。
pub(crate) fn stable_serial_from_instance(value: &str) -> Option<String> {
    let value = value.trim();
    let upper = value.to_ascii_uppercase();
    if upper.len() < 4 || upper == "000000000000" || upper == "FFFFFFFFFFFF" {
        return None;
    }

    let parts: Vec<&str> = upper.split('&').collect();
    let generated = parts.len() >= 4
        && !parts[0].is_empty()
        && parts[0].len() <= 2
        && parts[0]
            .chars()
            .all(|character| character.is_ascii_hexdigit())
        && parts[1].len() >= 4
        && parts[1]
            .chars()
            .all(|character| character.is_ascii_hexdigit())
        && parts[2..].iter().all(|part| {
            !part.is_empty() && part.chars().all(|character| character.is_ascii_digit())
        });
    (!generated).then(|| value.to_string())
}

/// 将旧版 USB/USBSTOR 库存设备转换为不带虚构时间的统一证据。
pub fn device_to_evidence(device: &UsbDevice) -> UsbEvidenceRecord {
    let upper_type = device.vendor_product.to_ascii_uppercase();
    let branch = if device.vid.is_some()
        && device.pid.is_some()
        && upper_type.contains("VID_")
        && upper_type.contains("PID_")
    {
        "USB"
    } else {
        "USBSTOR"
    };
    device_to_evidence_for_branch(device, branch)
}

fn device_to_evidence_for_branch(device: &UsbDevice, branch: &str) -> UsbEvidenceRecord {
    let upper_type = device.vendor_product.to_ascii_uppercase();
    let structured_usb = branch == "USB"
        && device.vid.is_some()
        && device.pid.is_some()
        && upper_type.contains("VID_")
        && upper_type.contains("PID_");
    let mut source_locator = format!(r"HKLM\SYSTEM\CurrentControlSet\Enum\{branch}");
    if !device.vendor_product.trim().is_empty() {
        source_locator.push('\\');
        source_locator.push_str(device.vendor_product.trim());
    }
    let mut evidence = UsbEvidenceRecord::new(
        EvidenceAction::Seen,
        None,
        "USB 设备注册表库存",
        source_locator,
    );
    evidence.vid = device.vid.clone();
    evidence.pid = device.pid.clone();
    evidence.container_id = device.container_id.clone();

    let raw_serial = device.serial_number.trim();
    evidence.serial = stable_serial_from_instance(raw_serial);
    if !raw_serial.is_empty() {
        evidence.source_locator.push('\\');
        evidence.source_locator.push_str(raw_serial);
    }
    if !device.vendor_product.trim().is_empty() && !raw_serial.is_empty() {
        let identity = format!(r"{branch}\{}\{}", device.vendor_product.trim(), raw_serial);
        if structured_usb {
            evidence.device_instance = Some(identity);
        } else if branch == "USBSTOR" {
            evidence.storage_id = Some(identity);
        }
    }

    evidence.raw_fields = vec![
        ("设备名称".to_string(), device.display_name().to_string()),
        (
            "设备类别".to_string(),
            device.device_category.as_str().to_string(),
        ),
        (
            "VID 注册厂商".to_string(),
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
) -> io::Result<BranchScan<UsbDevice>> {
    let mut scan = BranchScan::default();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let root_key = hklm.open_subkey_with_flags(registry_path, KEY_READ)?;
    let (device_types, device_types_truncated) =
        take_limited(root_key.enum_keys(), MAX_REGISTRY_CANDIDATES);
    scan.candidate_count = device_types.len();
    scan.truncated |= device_types_truncated;

    for device_type in device_types {
        let device_type = match device_type {
            Ok(device_type) => device_type,
            Err(error) => {
                scan.record_error(error);
                continue;
            }
        };
        let device_type_key = match root_key.open_subkey_with_flags(&device_type, KEY_READ) {
            Ok(key) => key,
            Err(error) => {
                scan.record_error(error);
                continue;
            }
        };
        let remaining = MAX_REGISTRY_CANDIDATES.saturating_sub(scan.candidate_count);
        let (serials, has_more) = take_limited(device_type_key.enum_keys(), remaining);
        scan.candidate_count += serials.len();

        for serial in serials {
            let serial = match serial {
                Ok(serial) => serial,
                Err(error) => {
                    scan.record_error(error);
                    continue;
                }
            };
            let serial_key = match device_type_key.open_subkey_with_flags(&serial, KEY_READ) {
                Ok(key) => key,
                Err(error) => {
                    scan.record_error(error);
                    continue;
                }
            };
            scan.records.push(UsbDevice::from_registry(
                category.to_owned(),
                device_type.clone(),
                serial,
                &serial_key,
            ));
        }
        if has_more {
            scan.truncated = true;
            break;
        }
    }

    Ok(scan)
}

/// 读取全部注册表 USB 分支并生成统一证据。
pub fn collect_registry_evidence() -> RegistryEvidenceReport {
    let mut report = RegistryEvidenceReport::default();

    for (source_name, category, path) in DEVICE_BRANCHES {
        match collect_devices_from_path(category, path) {
            Ok(scan) => {
                let branch = if path.ends_with("USBSTOR") {
                    "USBSTOR"
                } else {
                    "USB"
                };
                report.evidence.extend(
                    scan.records
                        .iter()
                        .map(|device| device_to_evidence_for_branch(device, branch)),
                );
                report.sources.push(scan.source_status(source_name, path));
                report.devices.extend(scan.records);
            }
            Err(error) => report.sources.push(error_status(source_name, path, &error)),
        }
    }

    for (source_name, path) in IDENTITY_BRANCHES {
        match collect_identity_branch(source_name, path) {
            Ok(scan) => {
                report.sources.push(scan.source_status(source_name, path));
                report.evidence.extend(scan.records);
            }
            Err(error) => report.sources.push(error_status(source_name, path, &error)),
        }
    }

    report
}

/// 汇总旧接口的设备分支结果：只要至少一个根读取成功，就保留成功分支的数据；
/// 所有根都失败时返回首个错误，避免把采集失败误报成“未发现设备”。
fn merge_device_branch_results(
    results: impl IntoIterator<Item = io::Result<BranchScan<UsbDevice>>>,
) -> io::Result<Vec<UsbDevice>> {
    let mut devices = Vec::new();
    let mut has_successful_root = false;
    let mut first_error = None;

    for result in results {
        match result {
            Ok(scan) => {
                has_successful_root = true;
                devices.extend(scan.records);
            }
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }

    if has_successful_root {
        Ok(devices)
    } else {
        Err(first_error.unwrap_or_else(|| io::Error::other("USB 注册表设备分支均读取失败")))
    }
}

/// 保留旧 Result 签名，仅采集 USB 与 USBSTOR 两个传统设备分支。
pub fn collect_devices() -> io::Result<Vec<UsbDevice>> {
    merge_device_branch_results(
        DEVICE_BRANCHES
            .iter()
            .map(|(_, category, path)| collect_devices_from_path(category, path)),
    )
}

/// 深度优先枚举键名、完整相对路径和字符串值，候选总数达到上限后立即停止。
fn collect_identity_branch(
    source_name: &'static str,
    registry_path: &'static str,
) -> io::Result<BranchScan<UsbEvidenceRecord>> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let root = hklm.open_subkey_with_flags(registry_path, KEY_READ)?;
    let mut stack = vec![String::new()];
    let mut scan = BranchScan::default();

    while let Some(relative_path) = stack.pop() {
        let opened = if relative_path.is_empty() {
            None
        } else {
            match root.open_subkey_with_flags(&relative_path, KEY_READ) {
                Ok(key) => Some(key),
                Err(error) => {
                    scan.record_error(error);
                    continue;
                }
            }
        };
        let key = opened.as_ref().unwrap_or(&root);

        let remaining = MAX_REGISTRY_CANDIDATES.saturating_sub(scan.candidate_count);
        let (values, values_truncated) = take_limited(key.enum_values(), remaining);
        scan.candidate_count += values.len();
        for value in values {
            let (value_name, data) = match value {
                Ok(value) => value,
                Err(error) => {
                    scan.record_error(error);
                    continue;
                }
            };
            if matches!(data.vtype, REG_SZ | REG_EXPAND_SZ | REG_MULTI_SZ) {
                let identity = match String::from_reg_value(&data) {
                    Ok(identity) => identity,
                    Err(error) => {
                        scan.record_error(error);
                        continue;
                    }
                };
                if is_usb_registry_identity(&identity) {
                    let locator = registry_locator(registry_path, &relative_path);
                    scan.records.push(identity_to_evidence(
                        &identity,
                        source_name,
                        &locator,
                        Some((&value_name, &relative_path)),
                    ));
                }
            }
        }
        if values_truncated {
            scan.truncated = true;
            break;
        }

        let remaining = MAX_REGISTRY_CANDIDATES.saturating_sub(scan.candidate_count);
        let (children, children_truncated) = take_limited(key.enum_keys(), remaining);
        scan.candidate_count += children.len();
        for child in children {
            let child = match child {
                Ok(child) => child,
                Err(error) => {
                    scan.record_error(error);
                    continue;
                }
            };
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
                scan.records.push(identity_to_evidence(
                    identity,
                    source_name,
                    &locator,
                    Some(("", &child_path)),
                ));
            }
            stack.push(child_path);
        }
        if children_truncated {
            scan.truncated = true;
            break;
        }
    }

    Ok(scan)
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
    evidence.serial = extract_serial_from_identity(identity)
        .and_then(|serial| stable_serial_from_instance(&serial));
    if identity.to_ascii_uppercase().contains("USBSTOR") {
        evidence.storage_id = Some(identity.to_string());
    } else {
        evidence.device_instance = Some(identity.to_string());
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

fn error_status(name: &'static str, path: &str, error: &io::Error) -> SourceStatus {
    let mut status = SourceStatus::from_io_error(name, error);
    status.detail = Some(format!(r"HKLM\{path}：{error}"));
    status
}

#[cfg(test)]
mod tests {
    use super::{
        BranchScan, device_to_evidence_for_branch, extract_serial_from_identity,
        identity_to_evidence, merge_device_branch_results, stable_serial_from_instance,
        take_limited,
    };
    use crate::app::SourceState;
    use crate::device::UsbDevice;
    use crate::usb::model::{EvidenceAction, UsbEvidenceRecord};
    use std::io;

    fn evidence() -> UsbEvidenceRecord {
        UsbEvidenceRecord::new(EvidenceAction::Seen, None, "测试", "测试")
    }

    fn device() -> UsbDevice {
        UsbDevice::from_parts_for_evidence(
            "VID_0781&PID_5591".to_string(),
            "SERIAL-A".to_string(),
            None,
        )
    }

    #[test]
    fn legacy_merge_errors_when_both_device_roots_fail() {
        let results: Vec<io::Result<BranchScan<UsbDevice>>> = vec![
            Err(io::Error::from(io::ErrorKind::NotFound)),
            Err(io::Error::from(io::ErrorKind::PermissionDenied)),
        ];

        let error = merge_device_branch_results(results)
            .expect_err("all failed device roots must remain an error");

        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn legacy_merge_keeps_successful_branch_when_other_root_fails() {
        let mut successful_scan = BranchScan::default();
        successful_scan.records.push(device());
        let results = vec![
            Ok(successful_scan),
            Err(io::Error::from(io::ErrorKind::PermissionDenied)),
        ];

        let devices =
            merge_device_branch_results(results).expect("one successful root should be sufficient");

        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].serial_number, "SERIAL-A");
    }

    #[test]
    fn known_usb_branch_keeps_an_accurate_locator_without_faking_identity() {
        let device = UsbDevice::from_parts_for_evidence(
            "ROOT_HUB30".to_string(),
            "ROOT".to_string(),
            Some("USB Root Hub".to_string()),
        );

        let evidence = device_to_evidence_for_branch(&device, "USB");

        assert_eq!(
            evidence.source_locator,
            r"HKLM\SYSTEM\CurrentControlSet\Enum\USB\ROOT_HUB30\ROOT"
        );
        assert_eq!(evidence.device_instance, None);
        assert_eq!(evidence.storage_id, None);
    }

    #[test]
    fn classifies_usbstor_and_usb_registry_identities_exclusively() {
        let storage_identity = r"USBSTOR\Disk&Ven_SanDisk&Prod_Ultra&Rev_1.00\SERIAL-A";
        let storage = identity_to_evidence(storage_identity, "测试", r"HKLM\SYSTEM\Test", None);
        assert_eq!(storage.device_instance, None);
        assert_eq!(storage.storage_id.as_deref(), Some(storage_identity));

        let usb_identity = r"USB\VID_0781&PID_5591\SERIAL-A";
        let usb = identity_to_evidence(usb_identity, "测试", r"HKLM\SYSTEM\Test", None);
        assert_eq!(usb.device_instance.as_deref(), Some(usb_identity));
        assert_eq!(usb.storage_id, None);
    }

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

    #[test]
    fn rejects_generated_and_placeholder_serials_without_rejecting_real_values() {
        assert_eq!(stable_serial_from_instance("6&2B123ABC&0&3"), None);
        assert_eq!(stable_serial_from_instance("FFFFFFFFFFFF"), None);
        assert_eq!(stable_serial_from_instance("000"), None);
        assert_eq!(
            stable_serial_from_instance("SERIAL-A").as_deref(),
            Some("SERIAL-A")
        );
        assert_eq!(
            stable_serial_from_instance("SERIAL-A&0").as_deref(),
            Some("SERIAL-A&0")
        );
    }

    #[test]
    fn generated_instance_keeps_raw_identity_but_not_a_strong_serial() {
        let device = UsbDevice::from_parts_for_evidence(
            "VID_0781&PID_5591".to_string(),
            "6&2B123ABC&0&3".to_string(),
            None,
        );

        let evidence = device_to_evidence_for_branch(&device, "USB");

        assert_eq!(evidence.serial, None);
        assert_eq!(
            evidence.device_instance.as_deref(),
            Some(r"USB\VID_0781&PID_5591\6&2B123ABC&0&3")
        );
    }

    #[test]
    fn partial_permission_error_keeps_records_and_reports_access_denied() {
        let mut scan = BranchScan::default();
        scan.records.extend([evidence(), evidence()]);
        scan.record_error(io::Error::from(io::ErrorKind::PermissionDenied));

        let status = scan.source_status("测试分支", r"SYSTEM\Test");

        assert_eq!(scan.records.len(), 2);
        assert_eq!(status.state, SourceState::AccessDenied);
        assert!(status.detail.as_deref().is_some_and(|detail| {
            detail.contains("已保留 2 条") && detail.contains("部分节点失败")
        }));
    }

    #[test]
    fn failed_error_takes_precedence_and_still_reports_truncation() {
        let mut scan = BranchScan::<UsbEvidenceRecord>::default();
        scan.truncated = true;
        scan.record_error(io::Error::from(io::ErrorKind::PermissionDenied));
        scan.record_error(io::Error::other("损坏节点"));

        let status = scan.source_status("测试分支", r"SYSTEM\Test");

        assert_eq!(status.state, SourceState::Failed);
        assert!(status.detail.as_deref().is_some_and(|detail| {
            detail.contains("已保留 0 条")
                && detail.contains("2 处")
                && detail.contains("结果未完整")
        }));
    }
}
