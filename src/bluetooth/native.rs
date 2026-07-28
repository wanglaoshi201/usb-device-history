use std::ffi::c_void;
use std::io;
use std::mem::size_of;

use windows::Win32::Devices::Bluetooth::{
    BLUETOOTH_DEVICE_INFO, BLUETOOTH_DEVICE_SEARCH_PARAMS, BLUETOOTH_FIND_RADIO_PARAMS,
    BLUETOOTH_RADIO_INFO,
};
use windows::Win32::Foundation::{
    BOOL, CloseHandle, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, FreeLibrary, HANDLE, HMODULE, TRUE,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::core::{PCWSTR, s, w};

use super::{BluetoothDevice, address_text, class_of_device_kind, system_time_to_local};

type RadioFindHandle = *mut c_void;
type DeviceFindHandle = *mut c_void;
type FindFirstRadio =
    unsafe extern "system" fn(*const BLUETOOTH_FIND_RADIO_PARAMS, *mut HANDLE) -> RadioFindHandle;
type FindNextRadio = unsafe extern "system" fn(RadioFindHandle, *mut HANDLE) -> BOOL;
type FindRadioClose = unsafe extern "system" fn(RadioFindHandle) -> BOOL;
type GetRadioInfo = unsafe extern "system" fn(HANDLE, *mut BLUETOOTH_RADIO_INFO) -> u32;
type FindFirstDevice = unsafe extern "system" fn(
    *const BLUETOOTH_DEVICE_SEARCH_PARAMS,
    *mut BLUETOOTH_DEVICE_INFO,
) -> DeviceFindHandle;
type FindNextDevice =
    unsafe extern "system" fn(DeviceFindHandle, *mut BLUETOOTH_DEVICE_INFO) -> BOOL;
type FindDeviceClose = unsafe extern "system" fn(DeviceFindHandle) -> BOOL;

/// 保持系统模块存活，保证保存的函数指针在整个枚举期间有效。
struct OwnedModule(HMODULE);

impl Drop for OwnedModule {
    fn drop(&mut self) {
        let _ = unsafe { FreeLibrary(self.0) };
    }
}

/// 一次性解析蓝牙枚举所需的完整函数集合，禁止使用不完整的 API 表。
struct BluetoothApi {
    _module: OwnedModule,
    find_first_radio: FindFirstRadio,
    find_next_radio: FindNextRadio,
    find_radio_close: FindRadioClose,
    get_radio_info: GetRadioInfo,
    find_first_device: FindFirstDevice,
    find_next_device: FindNextDevice,
    find_device_close: FindDeviceClose,
}

macro_rules! resolve {
    ($module:expr, $name:literal, $kind:ty) => {{
        let address = unsafe { GetProcAddress($module, s!($name)) }.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                concat!("蓝牙系统函数不可用：", $name),
            )
        })?;
        unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, $kind>(address) }
    }};
}

impl BluetoothApi {
    fn load() -> io::Result<Self> {
        let path = bluetooth_system_dll_path()?;
        let module = unsafe { LoadLibraryW(PCWSTR(path.as_ptr())) }.map_err(|error| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("系统未提供蓝牙实时接口：{error}"),
            )
        })?;
        let module = OwnedModule(module);
        Ok(Self {
            find_first_radio: resolve!(module.0, "BluetoothFindFirstRadio", FindFirstRadio),
            find_next_radio: resolve!(module.0, "BluetoothFindNextRadio", FindNextRadio),
            find_radio_close: resolve!(module.0, "BluetoothFindRadioClose", FindRadioClose),
            get_radio_info: resolve!(module.0, "BluetoothGetRadioInfo", GetRadioInfo),
            find_first_device: resolve!(module.0, "BluetoothFindFirstDevice", FindFirstDevice),
            find_next_device: resolve!(module.0, "BluetoothFindNextDevice", FindNextDevice),
            find_device_close: resolve!(module.0, "BluetoothFindDeviceClose", FindDeviceClose),
            _module: module,
        })
    }
}

/// 使用 Windows 返回的系统目录构造绝对路径，避免从程序目录误载同名 DLL。
fn bluetooth_system_dll_path() -> io::Result<Vec<u16>> {
    let mut path = vec![0u16; 32_768];
    let length = unsafe { GetSystemDirectoryW(Some(&mut path)) } as usize;
    if length == 0 {
        return Err(io::Error::last_os_error());
    }
    if length >= path.len() {
        return Err(io::Error::other("Windows 系统目录路径过长"));
    }
    path.truncate(length);
    if !path.ends_with(&[b'\\' as u16]) {
        path.push(b'\\' as u16);
    }
    let dll_name = w!("bluetoothapis.dll");
    path.extend_from_slice(unsafe { dll_name.as_wide() });
    path.push(0);
    Ok(path)
}

pub(super) fn collect_native_devices() -> io::Result<Vec<BluetoothDevice>> {
    let api = BluetoothApi::load()?;
    let params = BLUETOOTH_FIND_RADIO_PARAMS {
        dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32,
    };
    let mut radio = HANDLE::default();
    let handle = unsafe { (api.find_first_radio)(&params, &mut radio) };
    if handle.is_null() {
        let error = io::Error::last_os_error();
        return if is_no_more_items(&error) {
            Err(io::Error::new(io::ErrorKind::NotFound, "未发现蓝牙无线电"))
        } else {
            Err(error)
        };
    }
    let find = RadioFind { handle, api: &api };
    let mut devices = Vec::new();
    loop {
        let radio_handle = OwnedHandle(radio);
        collect_radio_devices(&api, radio_handle.0, &mut devices)?;
        radio = HANDLE::default();
        if !unsafe { (api.find_next_radio)(find.handle, &mut radio) }.as_bool() {
            let error = io::Error::last_os_error();
            if is_no_more_items(&error) {
                break;
            }
            return Err(error);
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

fn collect_radio_devices(
    api: &BluetoothApi,
    radio: HANDLE,
    devices: &mut Vec<BluetoothDevice>,
) -> io::Result<()> {
    let mut radio_info = BLUETOOTH_RADIO_INFO {
        dwSize: size_of::<BLUETOOTH_RADIO_INFO>() as u32,
        ..Default::default()
    };
    let status = unsafe { (api.get_radio_info)(radio, &mut radio_info) };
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
    let handle = unsafe { (api.find_first_device)(&params, &mut info) };
    if handle.is_null() {
        let error = io::Error::last_os_error();
        return if is_no_more_items(&error) {
            Ok(())
        } else {
            Err(error)
        };
    }
    let find = DeviceFind { handle, api };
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
        if !unsafe { (api.find_next_device)(find.handle, &mut info) }.as_bool() {
            let error = io::Error::last_os_error();
            if is_no_more_items(&error) {
                break;
            }
            return Err(error);
        }
    }
    Ok(())
}

fn is_no_more_items(error: &io::Error) -> bool {
    error.raw_os_error() == Some(ERROR_NO_MORE_ITEMS.0 as i32)
}

fn utf16_name(value: &[u16]) -> Option<String> {
    let end = value
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(value.len());
    let text = String::from_utf16_lossy(&value[..end]).trim().to_string();
    (!text.is_empty()).then_some(text)
}

struct RadioFind<'a> {
    handle: RadioFindHandle,
    api: &'a BluetoothApi,
}

impl Drop for RadioFind<'_> {
    fn drop(&mut self) {
        let _ = unsafe { (self.api.find_radio_close)(self.handle) };
    }
}

struct DeviceFind<'a> {
    handle: DeviceFindHandle,
    api: &'a BluetoothApi,
}

impl Drop for DeviceFind<'_> {
    fn drop(&mut self) {
        let _ = unsafe { (self.api.find_device_close)(self.handle) };
    }
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}
