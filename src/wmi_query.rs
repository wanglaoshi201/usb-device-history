use std::io;

use serde::Deserialize;
use windows::Win32::System::Com::CoUninitialize;
use wmi::{COMLibrary, WMIConnection};

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
#[allow(non_camel_case_types)]
pub struct Win32_LogicalDisk {
    pub device_i_d: String,
    pub volume_name: Option<String>,
    pub description: Option<String>,
}

/// 在连接及其 COM 接口释放后，平衡 `wmi` crate 执行的 MTA 初始化。
///
/// `wmi 0.13.4` 的 `COMLibrary` 不会在 Drop 时调用 `CoUninitialize`。本程序只从
/// 闭包返回普通 Rust 数据，因此可在闭包结束后先释放连接，再恢复线程的 COM 状态。
pub(crate) fn with_connection<T>(
    query: impl FnOnce(&WMIConnection) -> io::Result<T>,
) -> io::Result<T> {
    let com = COMLibrary::new().map_err(io::Error::other)?;
    let _apartment = ComApartment;
    let connection = WMIConnection::new(com).map_err(io::Error::other)?;
    query(&connection)
}

/// Query WMI for currently connected removable drives
pub fn get_removable_drives() -> io::Result<Vec<(String, Option<String>, Option<String>)>> {
    with_connection(|connection| {
        let query =
            "SELECT DeviceID, VolumeName, Description FROM Win32_LogicalDisk WHERE DriveType = 2";
        let results = connection
            .raw_query::<Win32_LogicalDisk>(query)
            .map_err(io::Error::other)?;

        Ok(results
            .into_iter()
            .map(|disk| (disk.device_i_d, disk.volume_name, disk.description))
            .collect())
    })
}

struct ComApartment;

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}
