use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader};

/// Parse setupapi.dev.log for USB device installation timestamps
pub fn parse_setupapi_log() -> io::Result<HashMap<String, DateTime<Utc>>> {
    let log_path = r"C:\Windows\INF\setupapi.dev.log";
    let file = File::open(log_path)?;
    parse_setupapi_reader(BufReader::new(file))
}

/// 解析一个已经打开的 setupapi 日志流。
///
/// 读取器由调用方提供，生产环境传入系统日志文件，测试传入固定样本。
/// 这个函数只解析内容，不修改日志或设备状态。
pub fn parse_setupapi_reader(reader: impl BufRead) -> io::Result<HashMap<String, DateTime<Utc>>> {
    let mut timestamps = HashMap::new();
    let mut current_device: Option<String> = None;

    for line in reader.lines() {
        let line = line?;
        let line = line.trim();
        let normalized = line.to_ascii_uppercase();

        // Look for device install section headers
        // Format: >>>  [Device Install (Hardware initiated) - USB\VID_XXXX&PID_XXXX\...]
        if normalized.starts_with(">>>") && normalized.contains("DEVICE INSTALL") {
            if normalized.contains("USB\\VID_") {
                current_device = extract_device_id(&normalized);
            } else if normalized.contains("USBSTOR") {
                current_device = Some("USBSTOR".to_string());
            }
        }

        // Look for timestamp lines
        // Format: >>>  Section start 2026/01/31 23:41:31.538
        if normalized.contains("SECTION START") {
            if let Some(timestamp) = parse_timestamp(&line) {
                // If we have a device, store its timestamp
                if let Some(device) = &current_device {
                    timestamps.insert(device.clone(), timestamp);
                    current_device = None; // Reset for next device
                }
            }
        }
    }

    Ok(timestamps)
}

fn extract_device_id(line: &str) -> Option<String> {
    let start = line.find(r"USB\VID_")? + r"USB\".len();
    let instance = line[start..].split(']').next()?.trim();
    let mut parts = instance.split('\\');
    let hardware_id = parts.next()?;
    let serial = parts.next().filter(|value| !value.is_empty());
    let vid_start = hardware_id.find("VID_")? + 4;
    let pid_start = hardware_id.find("PID_")? + 4;
    let vid = hardware_id.get(vid_start..vid_start + 4)?;
    let pid = hardware_id.get(pid_start..pid_start + 4)?;
    let vid_pid = format!("VID_{vid}&PID_{pid}");
    Some(match serial {
        Some(serial) => format!(r"{vid_pid}\{serial}"),
        None => vid_pid,
    })
}

fn parse_timestamp(line: &str) -> Option<DateTime<Utc>> {
    // Format: ">>>  Section start 2026/01/31 23:41:31.538"
    if let Some(start_idx) = line.find("Section start") {
        let after_start = &line[start_idx + 13..].trim();

        // Parse format: YYYY/MM/DD HH:MM:SS.mmm
        // We'll ignore milliseconds for simplicity
        let parts: Vec<&str> = after_start.split_whitespace().collect();
        if parts.len() >= 2 {
            let date = parts[0];
            let time = parts[1].split('.').next()?;

            let datetime_str = format!("{} {}", date.replace('/', "-"), time);

            if let Ok(naive_dt) = NaiveDateTime::parse_from_str(&datetime_str, "%Y-%m-%d %H:%M:%S")
            {
                // SetupAPI 文本日志明确使用本地时间；先按本机时区解释，再统一存为 UTC。
                return Local
                    .from_local_datetime(&naive_dt)
                    .earliest()
                    .map(|value| value.with_timezone(&Utc));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_device_id() {
        let line = ">>>  [Device Install (Hardware initiated) - USB\\VID_0781&PID_5591\\123456]";
        assert_eq!(
            extract_device_id(line),
            Some(r"VID_0781&PID_5591\123456".to_string())
        );
    }

    #[test]
    fn test_parse_timestamp() {
        let line = ">>>  Section start 2026/01/31 23:41:31.538";
        let result = parse_timestamp(line);
        assert!(result.is_some());
    }
}
