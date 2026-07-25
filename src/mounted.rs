use crate::app::{SourceState, SourceStatus};
use crate::registry::{
    extract_serial_from_identity, is_usb_registry_identity, stable_serial_from_instance,
    take_limited,
};
use crate::usb::model::{EvidenceAction, UsbEvidenceRecord};
use crate::vendors::parse_vid_pid;
use std::io;
use winreg::RegKey;
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, REG_BINARY};

const MAX_MOUNTED_VALUES: usize = 50_000;

/// MountedDevices 中一条可确认属于 USB 的盘符映射。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountedDeviceRecord {
    pub raw_value: Vec<u8>,
    pub device_path: String,
    pub drive_letter: String,
    pub warning: Option<String>,
}

/// MountedDevices 扫描结果，显式标记是否因读取上限截断。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MountedScanReport {
    pub records: Vec<MountedDeviceRecord>,
    pub truncated: bool,
    access_denied_count: usize,
    access_denied_detail: Option<String>,
    failed_count: usize,
    failed_detail: Option<String>,
}

impl MountedScanReport {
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

    /// 返回主扫描直接展示的状态，避免部分结果被重新按数量标记为完整。
    pub fn source_status(&self) -> SourceStatus {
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
            r"HKLM\SYSTEM\MountedDevices：已保留 {} 条",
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
                "；部分注册表值失败（{error_count} 处：读取失败 {}，权限不足 {}；代表错误：{representative}）",
                self.failed_count, self.access_denied_count
            ));
        }
        if self.truncated {
            detail.push_str("；达到 50000 项上限，结果未完整");
        }
        SourceStatus {
            name: r"MountedDevices（HKLM\SYSTEM\MountedDevices）",
            state,
            detail: Some(detail),
        }
    }
}

/// 解码 MountedDevices 的 REG_BINARY UTF-16LE 路径。
pub fn decode_mounted_device_path(raw: &[u8]) -> String {
    decode_mounted_device_path_with_warning(raw).0
}

/// 解码完整 UTF-16LE 字节对；奇数尾和坏代理项只产生警告，不丢弃其余路径。
pub fn decode_mounted_device_path_with_warning(raw: &[u8]) -> (String, Option<String>) {
    let mut units: Vec<u16> = raw
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    while units.last() == Some(&0) {
        units.pop();
    }

    let odd_tail = !raw.len().is_multiple_of(2);
    let invalid_surrogate = String::from_utf16(&units).is_err();
    let warning = match (odd_tail, invalid_surrogate) {
        (true, true) => Some("UTF-16LE 含奇数尾字节和无效代理项，已损失解码".to_string()),
        (true, false) => Some("UTF-16LE 含奇数尾字节，已丢弃末尾单字节".to_string()),
        (false, true) => Some("UTF-16LE 含无效代理项，已使用替换字符".to_string()),
        (false, false) => None,
    };
    (String::from_utf16_lossy(&units), warning)
}

/// 只读 MountedDevices，并仅保留规范盘符值和结构明确的 USB 身份。
pub fn get_mounted_devices() -> io::Result<MountedScanReport> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = hklm.open_subkey_with_flags(r"SYSTEM\MountedDevices", KEY_READ)?;
    let (values, truncated) = take_limited(key.enum_values(), MAX_MOUNTED_VALUES);
    let mut report = MountedScanReport {
        truncated,
        ..MountedScanReport::default()
    };

    for value in values {
        let (name, data) = match value {
            Ok(value) => value,
            Err(error) => {
                report.record_error(error);
                continue;
            }
        };
        let Some(drive_letter) = drive_letter_from_value_name(&name) else {
            continue;
        };
        if data.vtype != REG_BINARY {
            continue;
        }

        let raw_value = data.bytes.into_owned();
        let (device_path, warning) = decode_mounted_device_path_with_warning(&raw_value);
        if is_usb_registry_identity(&device_path) {
            report.records.push(MountedDeviceRecord {
                raw_value,
                device_path,
                drive_letter,
                warning,
            });
        }
    }

    Ok(report)
}

/// 将 USB 盘符映射转换为“挂载”证据；非 USB 路径不生成记录。
pub fn mounted_record_to_evidence(record: &MountedDeviceRecord) -> Option<UsbEvidenceRecord> {
    if !is_usb_registry_identity(&record.device_path) {
        return None;
    }

    let mut evidence = UsbEvidenceRecord::new(
        EvidenceAction::Mounted,
        None,
        "MountedDevices",
        r"HKLM\SYSTEM\MountedDevices",
    );
    let (vid, pid) = parse_vid_pid(&record.device_path);
    evidence.vid = vid;
    evidence.pid = pid;
    let storage_id = normalized_usbstor_storage_id(&record.device_path);
    let device_instance = if storage_id.is_none() {
        normalized_usb_device_instance(&record.device_path)
    } else {
        None
    };
    evidence.serial = storage_id
        .as_deref()
        .or(device_instance.as_deref())
        .and_then(extract_serial_from_identity)
        .and_then(|serial| stable_serial_from_instance(&serial));
    evidence.storage_id = storage_id;
    evidence.device_instance = device_instance;
    evidence.warning = record.warning.clone();
    if evidence.storage_id.is_none() && evidence.device_instance.is_none() {
        evidence.warning.get_or_insert_with(|| {
            "路径含 USB 标记，但未解析出稳定的 USB/USBSTOR 身份".to_string()
        });
    }
    evidence.drive_letter = Some(record.drive_letter.to_ascii_uppercase());
    evidence.raw_fields = vec![
        (
            "值名".to_string(),
            format!(r"\DosDevices\{}", record.drive_letter.to_ascii_uppercase()),
        ),
        ("解码路径".to_string(), record.device_path.clone()),
        ("原始字节数".to_string(), record.raw_value.len().to_string()),
    ];
    Some(evidence)
}

fn normalized_usbstor_storage_id(path: &str) -> Option<String> {
    let canonical = path.replace('#', r"\");
    let parts: Vec<&str> = canonical
        .split('\\')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    let index = parts
        .iter()
        .position(|part| part.to_ascii_uppercase().contains("USBSTOR"))?;
    let device_type = *parts.get(index + 1)?;
    let serial = *parts.get(index + 2)?;
    (!device_type.starts_with('{') && !serial.starts_with('{'))
        .then(|| format!(r"USBSTOR\{device_type}\{serial}"))
}

fn normalized_usb_device_instance(path: &str) -> Option<String> {
    let canonical = path.replace('#', r"\");
    let parts: Vec<&str> = canonical
        .split('\\')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    parts.windows(3).find_map(|window| {
        let device_type = window[1].to_ascii_uppercase();
        (window[0].eq_ignore_ascii_case("USB")
            && device_type.contains("VID_")
            && device_type.contains("PID_"))
        .then(|| format!(r"USB\{}\{}", window[1], window[2]))
    })
}

fn drive_letter_from_value_name(name: &str) -> Option<String> {
    let suffix = name.strip_prefix(r"\DosDevices\")?;
    let bytes = suffix.as_bytes();
    (bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        .then(|| suffix.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::{MountedDeviceRecord, MountedScanReport};
    use crate::app::SourceState;
    use std::io;

    fn record() -> MountedDeviceRecord {
        MountedDeviceRecord {
            raw_value: Vec::new(),
            device_path: r"USB\VID_0781&PID_5591\SERIAL-A".to_string(),
            drive_letter: "E:".to_string(),
            warning: None,
        }
    }

    #[test]
    fn permission_error_keeps_prior_mounted_records() {
        let mut report = MountedScanReport::default();
        report.records.push(record());
        report.record_error(io::Error::from(io::ErrorKind::PermissionDenied));

        let status = report.source_status();

        assert_eq!(report.records.len(), 1);
        assert_eq!(status.state, SourceState::AccessDenied);
        assert!(status.detail.as_deref().is_some_and(|detail| {
            detail.contains("已保留 1 条") && detail.contains("权限不足 1")
        }));
    }

    #[test]
    fn mounted_failure_takes_precedence_and_reports_truncation() {
        let mut report = MountedScanReport::default();
        report.truncated = true;
        report.record_error(io::Error::from(io::ErrorKind::PermissionDenied));
        report.record_error(io::Error::other("坏注册表值"));

        let status = report.source_status();

        assert_eq!(status.state, SourceState::Failed);
        assert!(status.detail.as_deref().is_some_and(|detail| {
            detail.contains("读取失败 1")
                && detail.contains("权限不足 1")
                && detail.contains("结果未完整")
        }));
    }
}
