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

use crate::app::{SourceState, SourceStatus};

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

/// 按需读取扫描时蓝牙状态；没有无线电时返回“系统未提供”，不影响其他数据源。
pub fn collect_bluetooth_report() -> BluetoothScanReport {
    match collect_native_devices() {
        Ok(devices) => BluetoothScanReport {
            sources: vec![SourceStatus::new(
                "Windows 蓝牙 API（扫描时状态）",
                if devices.is_empty() {
                    SourceState::Empty
                } else {
                    SourceState::Available
                },
            )],
            devices,
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => BluetoothScanReport {
            devices: Vec::new(),
            sources: vec![SourceStatus::new(
                "Windows 蓝牙 API（扫描时状态）",
                SourceState::Unavailable,
            )],
        },
        Err(error) => BluetoothScanReport {
            devices: Vec::new(),
            sources: vec![SourceStatus::from_io_error(
                "Windows 蓝牙 API（扫描时状态）",
                &error,
            )],
        },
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
