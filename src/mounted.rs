use crate::registry::{extract_serial_from_identity, is_usb_registry_identity, take_limited};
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
}

/// MountedDevices 扫描结果，显式标记是否因读取上限截断。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MountedScanReport {
    pub records: Vec<MountedDeviceRecord>,
    pub truncated: bool,
}

/// 解码 MountedDevices 的 REG_BINARY UTF-16LE 路径。
///
/// 奇数字节或非法 UTF-16 数据退回到损失 UTF-8，仅用于保守结构判定，不猜测字符。
pub fn decode_mounted_device_path(raw: &[u8]) -> String {
    if raw.len().is_multiple_of(2) {
        let mut units: Vec<u16> = raw
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        while units.last() == Some(&0) {
            units.pop();
        }
        if let Ok(decoded) = String::from_utf16(&units) {
            return decoded;
        }
    }

    String::from_utf8_lossy(raw)
        .trim_end_matches('\0')
        .to_string()
}

/// 只读 MountedDevices，并仅保留规范盘符值和结构明确的 USB 身份。
pub fn get_mounted_devices() -> io::Result<MountedScanReport> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = hklm.open_subkey_with_flags(r"SYSTEM\MountedDevices", KEY_READ)?;
    let (values, truncated) = take_limited(key.enum_values(), MAX_MOUNTED_VALUES);
    let mut records = Vec::new();

    for value in values {
        let (name, data) = value?;
        let Some(drive_letter) = drive_letter_from_value_name(&name) else {
            continue;
        };
        if data.vtype != REG_BINARY {
            continue;
        }

        let raw_value = data.bytes.into_owned();
        let device_path = decode_mounted_device_path(&raw_value);
        if is_usb_registry_identity(&device_path) {
            records.push(MountedDeviceRecord {
                raw_value,
                device_path,
                drive_letter,
            });
        }
    }

    Ok(MountedScanReport { records, truncated })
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
    evidence.serial = extract_serial_from_identity(&record.device_path);
    evidence.device_instance = Some(record.device_path.clone());
    if record.device_path.to_ascii_uppercase().contains("USBSTOR") {
        evidence.storage_id = Some(record.device_path.clone());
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

fn drive_letter_from_value_name(name: &str) -> Option<String> {
    let suffix = name.strip_prefix(r"\DosDevices\")?;
    let bytes = suffix.as_bytes();
    (bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        .then(|| suffix.to_ascii_uppercase())
}
