use chrono::{DateTime, NaiveDateTime, Utc};
use std::collections::HashMap;
use std::io;

use windows::Win32::System::EventLog::*;
use windows::core::PWSTR;

const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
const ERROR_NO_MORE_ITEMS: i32 = 259;
const MAX_EVENTS_PER_CHANNEL: usize = 5_000;

/// USB 安装事件读取结果；达到上限时保留已读数据并明确标记截断。
pub struct InstallTimestampReport {
    pub timestamps: HashMap<String, DateTime<Utc>>,
    pub truncated: bool,
}

struct ChannelTimestampReport {
    timestamps: HashMap<String, DateTime<Utc>>,
    truncated: bool,
}

/// Query Windows Event Logs natively for USB device installation timestamps
/// No PowerShell or wevtutil spawning - uses Windows API directly
pub fn get_install_timestamps() -> io::Result<InstallTimestampReport> {
    let mut timestamps = HashMap::new();
    let driver = query_driver_frameworks_log();
    let system = query_system_log();

    match (driver, system) {
        (Ok(driver_times), Ok(system_times)) => {
            timestamps.extend(driver_times.timestamps);
            for (key, time) in system_times.timestamps {
                timestamps.entry(key).or_insert(time);
            }
            Ok(InstallTimestampReport {
                timestamps,
                truncated: driver_times.truncated || system_times.truncated,
            })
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
fn query_driver_frameworks_log() -> io::Result<ChannelTimestampReport> {
    query_channel(
        "Microsoft-Windows-DriverFrameworks-UserMode/Operational",
        "*[System/EventID=2003]",
        "DriverFrameworks USB events",
    )
}

/// Query the System log for USB events.
fn query_system_log() -> io::Result<ChannelTimestampReport> {
    query_channel(
        "System",
        "*[System/Provider[@Name='Microsoft-Windows-Kernel-PnP'] and System/EventID=400]",
        "System USB events",
    )
}

fn query_channel(channel: &str, query: &str, context: &str) -> io::Result<ChannelTimestampReport> {
    let mut timestamps = HashMap::new();
    let mut channel_wide = channel
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let mut query_wide = query
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let results = unsafe {
        EvtQuery(
            None,
            PWSTR(channel_wide.as_mut_ptr()),
            PWSTR(query_wide.as_mut_ptr()),
            0x201, // EvtQueryChannelPath | EvtQueryReverseDirection
        )
    }
    .map_err(|error| windows_error(&format!("Failed to query {context}"), error))?;

    let mut processed = 0usize;
    let mut truncated = false;
    let result = loop {
        if processed >= MAX_EVENTS_PER_CHANNEL {
            truncated = true;
            break Ok(());
        }
        let mut handles = [0isize; 64];
        let mut returned = 0u32;
        match unsafe { EvtNext(results, &mut handles, 0, 0, &mut returned) } {
            Ok(()) => {
                let mut parse_error = None;
                for raw_handle in handles.into_iter().take(returned as usize) {
                    let event = EVT_HANDLE(raw_handle);
                    if processed < MAX_EVENTS_PER_CHANNEL {
                        processed += 1;
                        match parse_event(&event) {
                            Ok(Some((device_id, time))) => {
                                timestamps.entry(device_id).or_insert(time);
                            }
                            Ok(None) => {}
                            Err(error) => {
                                parse_error.get_or_insert(error);
                            }
                        }
                    } else {
                        truncated = true;
                    }
                    unsafe {
                        let _ = EvtClose(event);
                    }
                }
                if let Some(error) = parse_error {
                    break Err(error);
                }
            }
            Err(error) if win32_code(&error) == ERROR_NO_MORE_ITEMS => break Ok(()),
            Err(error) => {
                break Err(windows_error(&format!("Failed to read {context}"), error));
            }
        }
    };
    unsafe {
        let _ = EvtClose(results);
    }
    result?;
    Ok(ChannelTimestampReport {
        timestamps,
        truncated,
    })
}

/// 将事件 XML 转换成 USB 安装时间；通用 PnP 通道里的非 USB 事件正常跳过。
pub fn parse_install_event_xml(xml: &str) -> io::Result<Option<(String, DateTime<Utc>)>> {
    let normalized = xml.to_ascii_uppercase();
    let looks_like_usb = normalized.contains(r"USB\")
        || normalized.contains("USBSTOR")
        || normalized.contains("VID_");
    if !looks_like_usb {
        return Ok(None);
    }
    let device_id = extract_device_id_from_xml(xml).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "USB 事件缺少可识别的设备实例")
    })?;
    let timestamp = extract_timestamp_from_xml(xml)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "USB 事件缺少有效时间"))?;
    Ok(Some((device_id, timestamp)))
}

/// Parse an event to extract VID/PID and timestamp.
fn parse_event(h_event: &EVT_HANDLE) -> io::Result<Option<(String, DateTime<Utc>)>> {
    let xml = render_event_xml(h_event)?;
    parse_install_event_xml(&xml)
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
