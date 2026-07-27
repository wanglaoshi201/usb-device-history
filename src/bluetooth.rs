use std::collections::BTreeMap;
use std::io;
use std::mem::size_of;

use chrono::{DateTime, Local, TimeZone};
use windows::Win32::Devices::Bluetooth::{
    BLUETOOTH_DEVICE_INFO, BLUETOOTH_DEVICE_SEARCH_PARAMS, BLUETOOTH_FIND_RADIO_PARAMS,
    BLUETOOTH_RADIO_INFO, BluetoothFindDeviceClose, BluetoothFindFirstDevice,
    BluetoothFindFirstRadio, BluetoothFindNextDevice, BluetoothFindNextRadio,
    BluetoothFindRadioClose, BluetoothGetRadioInfo, HBLUETOOTH_DEVICE_FIND, HBLUETOOTH_RADIO_FIND,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, HANDLE, SYSTEMTIME, TRUE,
};
use windows::core::HRESULT;
use winreg::RegKey;
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};

use crate::app::{SourceState, SourceStatus};
use crate::registry::take_limited;

const BTHPORT_PATH: &str = r"SYSTEM\CurrentControlSet\Services\BTHPORT\Parameters\Devices";
const BTHPORT_SOURCE: &str = "BTHPORT 已记忆设备历史";
const MAX_BTHPORT_DEVICES: usize = 4_096;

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

/// 解码 BTHPORT Name 的 NUL 结尾字节串；编码不明确时不猜测。
pub fn decode_bthport_name(bytes: &[u8]) -> Option<String> {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    String::from_utf8(bytes[..end].to_vec())
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// 按蓝牙地址合并实时状态与历史痕迹，实时连接标志不会被历史记录覆盖。
pub fn merge_bluetooth_devices(
    current: Vec<BluetoothDevice>,
    historical: Vec<BluetoothDevice>,
) -> Vec<BluetoothDevice> {
    let mut merged = BTreeMap::<String, BluetoothDevice>::new();
    for candidate in current.into_iter().chain(historical) {
        let Some(existing) = merged.get_mut(&candidate.address) else {
            merged.insert(candidate.address.clone(), candidate);
            continue;
        };
        existing.connected |= candidate.connected;
        existing.remembered |= candidate.remembered;
        existing.authenticated |= candidate.authenticated;
        existing.last_seen = existing.last_seen.max(candidate.last_seen);
        existing.last_used = existing.last_used.max(candidate.last_used);
        if existing.name == "未知蓝牙设备" && candidate.name != "未知蓝牙设备" {
            existing.name = candidate.name;
        }
        if existing.kind == BluetoothDeviceKind::Unknown
            && candidate.kind != BluetoothDeviceKind::Unknown
        {
            existing.kind = candidate.kind;
            existing.class_of_device = candidate.class_of_device;
        }
        if existing.radio_name.is_none() {
            existing.radio_name = candidate.radio_name;
        }
        if !existing
            .source
            .split('、')
            .any(|item| item == candidate.source)
        {
            existing.source.push('、');
            existing.source.push_str(&candidate.source);
        }
    }
    merged.into_values().collect()
}

/// 按需读取扫描时状态与 BTHPORT 历史；任一数据源失败都不影响另一数据源。
pub fn collect_bluetooth_report() -> BluetoothScanReport {
    let (current, native_source) = match collect_native_devices() {
        Ok(devices) => {
            let source = SourceStatus::new(
                "Windows 蓝牙 API（扫描时状态）",
                if devices.is_empty() {
                    SourceState::Empty
                } else {
                    SourceState::Available
                },
            );
            (devices, source)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => (
            Vec::new(),
            SourceStatus::new("Windows 蓝牙 API（扫描时状态）", SourceState::Unavailable),
        ),
        Err(error) => (
            Vec::new(),
            SourceStatus::from_io_error("Windows 蓝牙 API（扫描时状态）", &error),
        ),
    };
    let (historical, history_source) = match collect_bthport_inventory() {
        Ok(inventory) => {
            let state = if inventory.failed.is_some() {
                SourceState::Failed
            } else if inventory.access_denied.is_some() {
                SourceState::AccessDenied
            } else if inventory.truncated {
                SourceState::Truncated
            } else if inventory.devices.is_empty() {
                SourceState::Empty
            } else {
                SourceState::Available
            };
            let mut detail = format!(
                r"HKLM\{BTHPORT_PATH}：已保留 {} 条",
                inventory.devices.len()
            );
            if inventory.truncated {
                detail.push_str("；达到 4096 项上限，结果未完整");
            }
            if let Some(error) = inventory.failed.or(inventory.access_denied) {
                detail.push_str(&format!("；部分节点失败：{error}"));
            }
            (
                inventory.devices,
                SourceStatus {
                    name: BTHPORT_SOURCE,
                    state,
                    detail: Some(detail),
                },
            )
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => (
            Vec::new(),
            SourceStatus::new(BTHPORT_SOURCE, SourceState::Unavailable),
        ),
        Err(error) => (
            Vec::new(),
            SourceStatus::from_io_error(BTHPORT_SOURCE, &error),
        ),
    };
    BluetoothScanReport {
        devices: merge_bluetooth_devices(current, historical),
        sources: vec![native_source, history_source],
    }
}

#[derive(Default)]
struct BthportInventory {
    devices: Vec<BluetoothDevice>,
    truncated: bool,
    access_denied: Option<io::Error>,
    failed: Option<io::Error>,
}

/// BTHPORT 只证明设备曾被系统记忆，不把该痕迹解释为某次连接事件。
fn collect_bthport_inventory() -> io::Result<BthportInventory> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let root = hklm.open_subkey_with_flags(BTHPORT_PATH, KEY_READ)?;
    let (keys, truncated) = take_limited(root.enum_keys(), MAX_BTHPORT_DEVICES);
    let mut inventory = BthportInventory {
        truncated,
        ..BthportInventory::default()
    };
    for key in keys {
        let key_name = match key {
            Ok(value) => value,
            Err(error) => {
                record_inventory_error(&mut inventory, error);
                continue;
            }
        };
        let Some(address) = bthport_address(&key_name) else {
            continue;
        };
        let mut name = None;
        let mut class_of_device = 0;
        match root.open_subkey_with_flags(&key_name, KEY_READ) {
            Ok(device_key) => {
                if let Ok(value) = device_key.get_raw_value("Name") {
                    name = decode_bthport_name(value.bytes.as_ref());
                }
                if let Ok(value) = device_key.get_raw_value("COD") {
                    class_of_device = value
                        .bytes
                        .get(..4)
                        .and_then(|bytes| bytes.try_into().ok())
                        .map(u32::from_le_bytes)
                        .unwrap_or(0);
                }
            }
            Err(error) => record_inventory_error(&mut inventory, error),
        }
        inventory.devices.push(BluetoothDevice {
            address,
            name: name.unwrap_or_else(|| "未知蓝牙设备".to_string()),
            kind: class_of_device_kind(class_of_device),
            class_of_device,
            connected: false,
            remembered: true,
            authenticated: false,
            last_seen: None,
            last_used: None,
            radio_name: None,
            source: "BTHPORT 注册表历史".to_string(),
        });
    }
    Ok(inventory)
}

fn bthport_address(value: &str) -> Option<String> {
    (value.len() == 12 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| u64::from_str_radix(value, 16).ok())
        .flatten()
        .map(address_text)
}

fn record_inventory_error(inventory: &mut BthportInventory, error: io::Error) {
    if error.kind() == io::ErrorKind::PermissionDenied {
        inventory.access_denied.get_or_insert(error);
    } else {
        inventory.failed.get_or_insert(error);
    }
}

fn collect_native_devices() -> io::Result<Vec<BluetoothDevice>> {
    let params = BLUETOOTH_FIND_RADIO_PARAMS {
        dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32,
    };
    let mut radio = HANDLE::default();
    let find = match unsafe { BluetoothFindFirstRadio(&params, &mut radio) } {
        Ok(find) => RadioFind(find),
        Err(error) if error.code() == HRESULT::from_win32(ERROR_NO_MORE_ITEMS.0) => {
            return Err(io::Error::new(io::ErrorKind::NotFound, "未发现蓝牙无线电"));
        }
        Err(error) => return Err(io::Error::other(error)),
    };
    let mut devices = Vec::new();
    loop {
        let radio_handle = OwnedHandle(radio);
        collect_radio_devices(radio_handle.0, &mut devices)?;
        radio = HANDLE::default();
        match unsafe { BluetoothFindNextRadio(find.0, &mut radio) } {
            Ok(()) => {}
            Err(error) if error.code() == HRESULT::from_win32(ERROR_NO_MORE_ITEMS.0) => break,
            Err(error) => return Err(io::Error::other(error)),
        }
    }
    devices.sort_by(|left, right| left.address.cmp(&right.address));
    devices.dedup_by(|candidate, existing| {
        if existing.address != candidate.address {
            return false;
        }
        existing.connected |= candidate.connected;
        existing.remembered |= candidate.remembered;
        existing.authenticated |= candidate.authenticated;
        existing.last_seen = existing.last_seen.max(candidate.last_seen);
        existing.last_used = existing.last_used.max(candidate.last_used);
        true
    });
    Ok(devices)
}

fn collect_radio_devices(radio: HANDLE, devices: &mut Vec<BluetoothDevice>) -> io::Result<()> {
    let mut radio_info = BLUETOOTH_RADIO_INFO {
        dwSize: size_of::<BLUETOOTH_RADIO_INFO>() as u32,
        ..Default::default()
    };
    let status = unsafe { BluetoothGetRadioInfo(radio, &mut radio_info) };
    if status != ERROR_SUCCESS.0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let radio_name = utf16_name(&radio_info.szName);
    let params = BLUETOOTH_DEVICE_SEARCH_PARAMS {
        dwSize: size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
        fReturnAuthenticated: TRUE,
        fReturnRemembered: TRUE,
        fReturnUnknown: TRUE,
        fReturnConnected: TRUE,
        fIssueInquiry: false.into(),
        cTimeoutMultiplier: 0,
        hRadio: radio,
    };
    let mut info = BLUETOOTH_DEVICE_INFO {
        dwSize: size_of::<BLUETOOTH_DEVICE_INFO>() as u32,
        ..Default::default()
    };
    let find = match unsafe { BluetoothFindFirstDevice(&params, &mut info) } {
        Ok(find) => DeviceFind(find),
        Err(error) if error.code() == HRESULT::from_win32(ERROR_NO_MORE_ITEMS.0) => return Ok(()),
        Err(error) => return Err(io::Error::other(error)),
    };
    loop {
        let address = unsafe { info.Address.Anonymous.ullLong };
        devices.push(BluetoothDevice {
            address: address_text(address),
            name: utf16_name(&info.szName).unwrap_or_else(|| "未知蓝牙设备".to_string()),
            kind: class_of_device_kind(info.ulClassofDevice),
            class_of_device: info.ulClassofDevice,
            connected: info.fConnected.as_bool(),
            remembered: info.fRemembered.as_bool(),
            authenticated: info.fAuthenticated.as_bool(),
            last_seen: system_time_to_local(&info.stLastSeen),
            last_used: system_time_to_local(&info.stLastUsed),
            radio_name: radio_name.clone(),
            source: "Windows 蓝牙 API".to_string(),
        });
        info = BLUETOOTH_DEVICE_INFO {
            dwSize: size_of::<BLUETOOTH_DEVICE_INFO>() as u32,
            ..Default::default()
        };
        match unsafe { BluetoothFindNextDevice(find.0, &mut info) } {
            Ok(()) => {}
            Err(error) if error.code() == HRESULT::from_win32(ERROR_NO_MORE_ITEMS.0) => break,
            Err(error) => return Err(io::Error::other(error)),
        }
    }
    Ok(())
}

fn utf16_name(value: &[u16]) -> Option<String> {
    let end = value
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(value.len());
    let text = String::from_utf16_lossy(&value[..end]).trim().to_string();
    (!text.is_empty()).then_some(text)
}

struct RadioFind(HBLUETOOTH_RADIO_FIND);

impl Drop for RadioFind {
    fn drop(&mut self) {
        let _ = unsafe { BluetoothFindRadioClose(self.0) };
    }
}

struct DeviceFind(HBLUETOOTH_DEVICE_FIND);

impl Drop for DeviceFind {
    fn drop(&mut self) {
        let _ = unsafe { BluetoothFindDeviceClose(self.0) };
    }
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}
