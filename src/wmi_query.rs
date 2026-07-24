use std::io;

use serde::Deserialize;
use wmi::{COMLibrary, WMIConnection};

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
#[allow(non_camel_case_types)]
pub struct Win32_LogicalDisk {
    pub device_i_d: String,
    pub volume_name: Option<String>,
    pub description: Option<String>,
}

/// Query WMI for currently connected removable drives
pub fn get_removable_drives() -> io::Result<Vec<(String, Option<String>, Option<String>)>> {
    let com = COMLibrary::new().map_err(io::Error::other)?;
    let connection = WMIConnection::new(com).map_err(io::Error::other)?;
    let query =
        "SELECT DeviceID, VolumeName, Description FROM Win32_LogicalDisk WHERE DriveType = 2";
    let results = connection
        .raw_query::<Win32_LogicalDisk>(query)
        .map_err(io::Error::other)?;

    Ok(results
        .into_iter()
        .map(|disk| (disk.device_i_d, disk.volume_name, disk.description))
        .collect())
}
