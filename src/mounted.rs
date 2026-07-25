use std::collections::HashMap;
use std::io;

use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;

/// Query MountedDevices from registry
pub fn get_mounted_devices() -> io::Result<HashMap<String, String>> {
    let mut mounted = HashMap::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = hklm.open_subkey(r"SYSTEM\MountedDevices")?;

    for value in key.enum_values() {
        let (name, data) = value?;
        if name.starts_with("\\DosDevices\\") {
            if let Some(drive_letter) = name.strip_prefix("\\DosDevices\\") {
                let device_path = String::from_utf8_lossy(&data.bytes).to_string();
                if device_path.contains("USBSTOR") || device_path.contains("USB") {
                    mounted.insert(device_path, drive_letter.to_string());
                }
            }
        }
    }

    Ok(mounted)
}
