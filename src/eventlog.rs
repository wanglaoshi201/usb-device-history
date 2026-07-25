use chrono::{DateTime, NaiveDateTime, Utc};
use std::collections::HashMap;
use std::io;

use windows::Win32::System::EventLog::*;
use windows::core::PWSTR;

const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
const ERROR_NO_MORE_ITEMS: i32 = 259;

/// Query Windows Event Logs natively for USB device installation timestamps
/// No PowerShell or wevtutil spawning - uses Windows API directly
pub fn get_install_timestamps() -> io::Result<HashMap<String, DateTime<Utc>>> {
    let mut timestamps = HashMap::new();
    let driver = query_driver_frameworks_log();
    let system = query_system_log();

    match (driver, system) {
        (Ok(driver_times), Ok(system_times)) => {
            timestamps.extend(driver_times);
            for (key, time) in system_times {
                timestamps.entry(key).or_insert(time);
            }
            Ok(timestamps)
        }
        (Err(driver_error), Err(system_error)) => Err(io::Error::new(
            choose_error_kind(&driver_error, &system_error),
            format!("{driver_error}; {system_error}"),
        )),
        (Err(error), Ok(_)) | (Ok(_), Err(error)) => Err(error),
    }
}

fn choose_error_kind(first: &io::Error, second: &io::Error) -> io::ErrorKind {
    if first.kind() == io::ErrorKind::PermissionDenied
        || second.kind() == io::ErrorKind::PermissionDenied
    {
        io::ErrorKind::PermissionDenied
    } else {
        io::ErrorKind::Other
    }
}

fn windows_error(context: &str, error: windows::core::Error) -> io::Error {
    let win32_code = (error.code().0 as u32 & 0xffff) as i32;
    let kind = io::Error::from_raw_os_error(win32_code).kind();
    io::Error::new(kind, format!("{context}: {error}"))
}

/// Query the DriverFrameworks-UserMode operational log.
fn query_driver_frameworks_log() -> io::Result<HashMap<String, DateTime<Utc>>> {
    let mut timestamps = HashMap::new();

    let channel = "Microsoft-Windows-DriverFrameworks-UserMode/Operational";

    // Open event log channel
    let channel_wide: Vec<u16> = channel.encode_utf16().chain(std::iter::once(0)).collect();
    let h_log = unsafe {
        EvtOpenLog(
            None,
            PWSTR(channel_wide.as_ptr() as *mut u16),
            0x1, // EvtOpenChannelPath
        )
    }
    .map_err(|error| windows_error("Failed to open DriverFrameworks log", error))?;

    // Query for recent events
    let query = "*[System/EventID=2003]"; // Device installation events
    let query_wide: Vec<u16> = query.encode_utf16().chain(std::iter::once(0)).collect();

    let h_results = unsafe {
        EvtQuery(
            None,
            PWSTR(channel_wide.as_ptr() as *mut u16),
            PWSTR(query_wide.as_ptr() as *mut u16),
            0x200, // EvtQueryReverseDirection (newest first)
        )
    }
    .map_err(|e| {
        unsafe {
            let _ = EvtClose(h_log);
        }
        windows_error("Failed to query DriverFrameworks events", e)
    })?;

    // Read events
    let mut event_handles: Vec<isize> = vec![0; 100];
    let mut returned = 0u32;

    unsafe {
        match EvtNext(
            h_results,
            event_handles.as_mut_slice(),
            3000, // 3 second timeout
            0,
            &mut returned,
        ) {
            Ok(()) => {
                let mut parse_error = None;
                for raw_handle in event_handles.into_iter().take(returned as usize) {
                    let h_event = EVT_HANDLE(raw_handle);
                    match parse_event(&h_event) {
                        Ok((device_id, time)) => {
                            timestamps.insert(device_id, time);
                        }
                        Err(error) => {
                            parse_error.get_or_insert(error);
                        }
                    }
                    let _ = EvtClose(h_event);
                }
                if let Some(error) = parse_error {
                    let _ = EvtClose(h_results);
                    let _ = EvtClose(h_log);
                    return Err(error);
                }
            }
            Err(error) if win32_code(&error) == ERROR_NO_MORE_ITEMS => {}
            Err(error) => {
                let _ = EvtClose(h_results);
                let _ = EvtClose(h_log);
                return Err(windows_error(
                    "Failed to read DriverFrameworks events",
                    error,
                ));
            }
        }

        let _ = EvtClose(h_results);
        let _ = EvtClose(h_log);
    }

    Ok(timestamps)
}

/// Query the System log for USB events.
fn query_system_log() -> io::Result<HashMap<String, DateTime<Utc>>> {
    let mut timestamps = HashMap::new();

    let channel = "System";

    // Open event log channel
    let channel_wide: Vec<u16> = channel.encode_utf16().chain(std::iter::once(0)).collect();
    let h_log = unsafe { EvtOpenLog(None, PWSTR(channel_wide.as_ptr() as *mut u16), 0x1) }
        .map_err(|error| windows_error("Failed to open System log", error))?;

    // Query for USB-related events
    let query = "*[System/Provider[@Name='Microsoft-Windows-Kernel-PnP'] and System/EventID=400]";
    let query_wide: Vec<u16> = query.encode_utf16().chain(std::iter::once(0)).collect();

    let h_results = unsafe {
        EvtQuery(
            None,
            PWSTR(channel_wide.as_ptr() as *mut u16),
            PWSTR(query_wide.as_ptr() as *mut u16),
            0x200,
        )
    }
    .map_err(|e| {
        unsafe {
            let _ = EvtClose(h_log);
        }
        windows_error("Failed to query System events", e)
    })?;

    // Read events
    let mut event_handles: Vec<isize> = vec![0; 200];
    let mut returned = 0u32;

    unsafe {
        match EvtNext(
            h_results,
            event_handles.as_mut_slice(),
            3000,
            0,
            &mut returned,
        ) {
            Ok(()) => {
                let mut parse_error = None;
                for raw_handle in event_handles.into_iter().take(returned as usize) {
                    let h_event = EVT_HANDLE(raw_handle);
                    match parse_event(&h_event) {
                        Ok((device_id, time)) => {
                            timestamps.entry(device_id).or_insert(time);
                        }
                        Err(error) => {
                            parse_error.get_or_insert(error);
                        }
                    }
                    let _ = EvtClose(h_event);
                }
                if let Some(error) = parse_error {
                    let _ = EvtClose(h_results);
                    let _ = EvtClose(h_log);
                    return Err(error);
                }
            }
            Err(error) if win32_code(&error) == ERROR_NO_MORE_ITEMS => {}
            Err(error) => {
                let _ = EvtClose(h_results);
                let _ = EvtClose(h_log);
                return Err(windows_error("Failed to read System USB events", error));
            }
        }

        let _ = EvtClose(h_results);
        let _ = EvtClose(h_log);
    }

    Ok(timestamps)
}

/// Parse an event to extract VID/PID and timestamp
fn parse_event(h_event: &EVT_HANDLE) -> io::Result<(String, DateTime<Utc>)> {
    let xml = render_event_xml(h_event)?;
    let device_id = extract_device_id_from_xml(&xml).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "USB 事件缺少可识别的设备实例")
    })?;
    let timestamp = extract_timestamp_from_xml(&xml)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "USB 事件缺少有效时间"))?;
    Ok((device_id, timestamp))
}

fn render_event_xml(h_event: &EVT_HANDLE) -> io::Result<String> {
    unsafe {
        let mut buffer = vec![0u16; 4096];
        let mut used = 0u32;
        let mut property_count = 0u32;
        let first = EvtRender(
            None,
            *h_event,
            1, // EvtRenderEventXml
            (buffer.len() * std::mem::size_of::<u16>()) as u32,
            Some(buffer.as_mut_ptr().cast()),
            &mut used,
            &mut property_count,
        );
        if let Err(error) = first {
            if win32_code(&error) != ERROR_INSUFFICIENT_BUFFER {
                return Err(windows_error("Failed to render USB event", error));
            }
            buffer.resize(used as usize / std::mem::size_of::<u16>() + 1, 0);
            EvtRender(
                None,
                *h_event,
                1,
                (buffer.len() * std::mem::size_of::<u16>()) as u32,
                Some(buffer.as_mut_ptr().cast()),
                &mut used,
                &mut property_count,
            )
            .map_err(|error| windows_error("Failed to render USB event", error))?;
        }
        let length = used as usize / std::mem::size_of::<u16>();
        Ok(String::from_utf16_lossy(&buffer[..length])
            .trim_end_matches('\0')
            .to_string())
    }
}

/// 尽可能保留设备实例序列号；没有序列号时由上层仅在 VID/PID 唯一时回退。
fn extract_device_id_from_xml(xml: &str) -> Option<String> {
    let normalized = xml.to_ascii_uppercase();
    // Look for VID_ pattern
    if let Some(start) = normalized.find("VID_") {
        let after_vid = &normalized[start..];

        // Find PID_ after VID_
        if let Some(pid_pos) = after_vid.find("PID_") {
            if after_vid.len() >= 8 {
                let vid = &after_vid[4..8]; // 4 chars after "VID_"

                if after_vid.len() >= pid_pos + 8 {
                    let after_pid = &after_vid[pid_pos..];
                    let pid = &after_pid[4..8]; // 4 chars after "PID_"
                    let vid_pid = format!("VID_{}&PID_{}", vid, pid);
                    let serial = after_vid
                        .find('\\')
                        .map(|separator| &after_vid[separator + 1..])
                        .and_then(|value| {
                            value
                                .split(['<', '"', '\'', '\r', '\n'])
                                .next()
                                .map(str::trim)
                        })
                        .filter(|value| !value.is_empty());
                    return Some(match serial {
                        Some(serial) => format!(r"{vid_pid}\{serial}"),
                        None => vid_pid,
                    });
                }
            }
        }
    }

    // Also check for USBSTOR references
    if normalized.contains("USBSTOR") {
        return Some("USBSTOR".to_string());
    }

    None
}

fn win32_code(error: &windows::core::Error) -> i32 {
    (error.code().0 as u32 & 0xffff) as i32
}

/// Extract timestamp from event XML
fn extract_timestamp_from_xml(xml: &str) -> Option<DateTime<Utc>> {
    // Look for SystemTime attribute
    if let Some(start) = xml.find("SystemTime='") {
        let after = &xml[start + 12..];
        if let Some(end) = after.find('\'') {
            let time_str = &after[..end];

            // Parse ISO 8601 format: 2026-01-31T23:41:31.538Z
            if let Ok(dt) = DateTime::parse_from_rfc3339(time_str) {
                return Some(dt.with_timezone(&Utc));
            }

            // Try without Z
            let time_with_z = format!("{}Z", time_str.trim_end_matches('Z'));
            if let Ok(dt) = DateTime::parse_from_rfc3339(&time_with_z) {
                return Some(dt.with_timezone(&Utc));
            }

            // Try parsing as naive datetime then convert to UTC
            if let Ok(naive) = NaiveDateTime::parse_from_str(
                &time_str.replace('T', " ").split('.').next().unwrap_or(""),
                "%Y-%m-%d %H:%M:%S",
            ) {
                return Some(DateTime::from_naive_utc_and_offset(naive, Utc));
            }
        }
    }

    None
}
