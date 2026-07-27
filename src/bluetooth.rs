use chrono::{DateTime, Local, TimeZone};
use windows::Win32::Foundation::SYSTEMTIME;

use crate::app::SourceStatus;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BluetoothDeviceKind {
    Computer,
    Phone,
    Network,
    AudioVideo,
    Peripheral,
    Imaging,
    Wearable,
    Toy,
    Health,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BluetoothDevice {
    pub address: String,
    pub name: String,
    pub kind: BluetoothDeviceKind,
    pub class_of_device: u32,
    pub connected: bool,
    pub remembered: bool,
    pub authenticated: bool,
    pub last_seen: Option<DateTime<Local>>,
    pub last_used: Option<DateTime<Local>>,
    pub radio_name: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, Default)]
pub struct BluetoothScanReport {
    pub devices: Vec<BluetoothDevice>,
    pub sources: Vec<SourceStatus>,
}

pub fn address_text(value: u64) -> String {
    let bytes = value.to_be_bytes();
    bytes[2..]
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// 只按蓝牙标准 Major Device Class 分类，低位服务位不参与设备类型判断。
pub fn class_of_device_kind(value: u32) -> BluetoothDeviceKind {
    match (value >> 8) & 0x1f {
        1 => BluetoothDeviceKind::Computer,
        2 => BluetoothDeviceKind::Phone,
        3 => BluetoothDeviceKind::Network,
        4 => BluetoothDeviceKind::AudioVideo,
        5 => BluetoothDeviceKind::Peripheral,
        6 => BluetoothDeviceKind::Imaging,
        7 => BluetoothDeviceKind::Wearable,
        8 => BluetoothDeviceKind::Toy,
        9 => BluetoothDeviceKind::Health,
        _ => BluetoothDeviceKind::Unknown,
    }
}

/// 将蓝牙 API 的本地 SYSTEMTIME 转换为 chrono 时间；零年份表示未记录。
pub fn system_time_to_local(value: &SYSTEMTIME) -> Option<DateTime<Local>> {
    if value.wYear == 0 {
        return None;
    }
    Local
        .with_ymd_and_hms(
            i32::from(value.wYear),
            u32::from(value.wMonth),
            u32::from(value.wDay),
            u32::from(value.wHour),
            u32::from(value.wMinute),
            u32::from(value.wSecond),
        )
        .earliest()
}
