use crate::app::{SourceState, SourceStatus};
use crate::registry::stable_serial_from_instance;
use crate::usb::model::{EvidenceAction, UsbEvidenceRecord};
use crate::vendors::parse_vid_pid;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::io;

use windows::Win32::System::EventLog::*;
use windows::core::PWSTR;

const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
const ERROR_NO_MORE_ITEMS: i32 = 259;
const ERROR_EVT_CHANNEL_NOT_FOUND: i32 = 15_007;
const MAX_EVENTS_PER_CHANNEL: usize = 5_000;
const DRIVER_CHANNEL: &str = "Microsoft-Windows-DriverFrameworks-UserMode/Operational";
const SYSTEM_CHANNEL: &str = "System";
const DRIVER_SOURCE: &str = "DriverFrameworks-UserMode USB 事件";
const SYSTEM_SOURCE: &str = "System/Kernel-PnP USB 事件";

/// USB 安装事件读取结果；达到上限时保留已读数据并明确标记截断。
pub struct InstallTimestampReport {
    pub timestamps: HashMap<String, DateTime<Utc>>,
    pub truncated: bool,
}

/// 两个 Windows 事件通道的独立扫描结果。
#[derive(Debug, Clone)]
pub struct UsbEventScanReport {
    pub evidence: Vec<UsbEvidenceRecord>,
    pub sources: Vec<SourceStatus>,
}

#[derive(Default)]
struct ChannelEvidenceReport {
    evidence: Vec<UsbEvidenceRecord>,
    candidates: usize,
    rejected: usize,
    truncated: bool,
    error: Option<io::Error>,
}

impl ChannelEvidenceReport {
    /// 单条事件失败只计入拒绝数，不能丢弃同通道内已经保留或随后成功的证据。
    fn retain(&mut self, result: io::Result<Option<UsbEvidenceRecord>>) {
        match result {
            Ok(Some(record)) => self.evidence.push(record),
            Ok(None) => {}
            Err(error) => {
                self.rejected += 1;
                self.error.get_or_insert(error);
            }
        }
    }

    fn status(&self, name: &'static str, channel: &str) -> SourceStatus {
        let state = if self.rejected > 0 {
            SourceState::Failed
        } else if let Some(error) = &self.error {
            match error.kind() {
                io::ErrorKind::PermissionDenied => SourceState::AccessDenied,
                io::ErrorKind::NotFound => SourceState::Unavailable,
                _ => SourceState::Failed,
            }
        } else if self.truncated {
            SourceState::Truncated
        } else if self.evidence.is_empty() {
            SourceState::Empty
        } else {
            SourceState::Available
        };
        let error = self
            .error
            .as_ref()
            .map(|value| value.to_string())
            .unwrap_or_else(|| "无".to_string());
        SourceStatus {
            name,
            state,
            detail: Some(format!(
                "通道：{channel}；候选：{}；保留：{}；拒绝：{}；截断：{}；错误：{error}",
                self.candidates,
                self.evidence.len(),
                self.rejected,
                if self.truncated { "是" } else { "否" }
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CandidateDisposition {
    Parse,
    Lookahead,
    Ignore,
}

/// 第 `limit + 1` 条仅用于确认确实超限，避免恰好达到上限时误报截断。
fn candidate_disposition(position: usize, limit: usize) -> CandidateDisposition {
    match position.cmp(&limit) {
        std::cmp::Ordering::Less => CandidateDisposition::Parse,
        std::cmp::Ordering::Equal => CandidateDisposition::Lookahead,
        std::cmp::Ordering::Greater => CandidateDisposition::Ignore,
    }
}

/// Query Windows Event Logs natively for USB device installation timestamps
/// No PowerShell or wevtutil spawning - uses Windows API directly
pub fn get_install_timestamps() -> io::Result<InstallTimestampReport> {
    let report = collect_usb_event_evidence();
    let mut timestamps = HashMap::new();
    for record in &report.evidence {
        let key = legacy_key(record);
        if let (Some(key), Some(time)) = (key, record.time) {
            timestamps.entry(key).or_insert(time);
        }
    }
    let truncated = report
        .sources
        .iter()
        .any(|status| status.state == SourceState::Truncated);
    let unavailable = |status: &SourceStatus| {
        matches!(
            status.state,
            SourceState::Unavailable | SourceState::AccessDenied | SourceState::Failed
        )
    };
    if timestamps.is_empty() && report.sources.iter().all(unavailable) {
        let kind = if report
            .sources
            .iter()
            .any(|status| status.state == SourceState::AccessDenied)
        {
            io::ErrorKind::PermissionDenied
        } else {
            io::ErrorKind::Other
        };
        return Err(io::Error::new(
            kind,
            report
                .sources
                .iter()
                .filter_map(|status| status.detail.as_deref())
                .collect::<Vec<_>>()
                .join("; "),
        ));
    }
    Ok(InstallTimestampReport {
        timestamps,
        truncated,
    })
}

fn legacy_key(record: &UsbEvidenceRecord) -> Option<String> {
    record
        .device_instance
        .as_deref()
        .and_then(|value| {
            value
                .strip_prefix(r"USB\")
                .or_else(|| value.strip_prefix(r"usb\"))
        })
        .map(str::to_ascii_uppercase)
        .or_else(|| record.storage_id.as_ref().map(|_| "USBSTOR".to_string()))
}

/// 独立扫描 DriverFrameworks 与 System 通道；任一失败不阻断另一通道。
pub fn collect_usb_event_evidence() -> UsbEventScanReport {
    let driver = query_channel_evidence(DRIVER_CHANNEL, "*[System/EventID=2003]", DRIVER_SOURCE);
    let system = query_channel_evidence(
        SYSTEM_CHANNEL,
        "*[System[Provider[@Name='Microsoft-Windows-Kernel-PnP'] and (EventID=400 or EventID=219)]]",
        SYSTEM_SOURCE,
    );
    let sources = vec![
        driver.status(DRIVER_SOURCE, DRIVER_CHANNEL),
        system.status(SYSTEM_SOURCE, SYSTEM_CHANNEL),
    ];
    let mut evidence = Vec::with_capacity(driver.evidence.len() + system.evidence.len());
    evidence.extend(driver.evidence);
    evidence.extend(system.evidence);
    UsbEventScanReport { evidence, sources }
}

fn windows_error(context: &str, error: windows::core::Error) -> io::Error {
    let win32_code = win32_code(&error);
    let kind = match win32_code {
        2 | 3 | ERROR_EVT_CHANNEL_NOT_FOUND => io::ErrorKind::NotFound,
        5 => io::ErrorKind::PermissionDenied,
        _ => io::Error::from_raw_os_error(win32_code).kind(),
    };
    io::Error::new(kind, format!("{context}: {error}"))
}

fn query_channel_evidence(channel: &str, query: &str, context: &str) -> ChannelEvidenceReport {
    let mut report = ChannelEvidenceReport::default();
    let mut channel_wide = channel
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let mut query_wide = query
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let results = match unsafe {
        EvtQuery(
            None,
            PWSTR(channel_wide.as_mut_ptr()),
            PWSTR(query_wide.as_mut_ptr()),
            0x201, // EvtQueryChannelPath | EvtQueryReverseDirection
        )
    } {
        Ok(results) => results,
        Err(error) => {
            report.error = Some(windows_error(&format!("无法查询 {context}"), error));
            return report;
        }
    };

    loop {
        let mut handles = [0isize; 64];
        let mut returned = 0u32;
        match unsafe { EvtNext(results, &mut handles, 0, 0, &mut returned) } {
            Ok(()) => {
                let batch_start = report.candidates;
                report.candidates += returned as usize;
                for (index, raw_handle) in handles.into_iter().take(returned as usize).enumerate() {
                    let event = EVT_HANDLE(raw_handle);
                    match candidate_disposition(batch_start + index, MAX_EVENTS_PER_CHANNEL) {
                        CandidateDisposition::Parse => {
                            report.retain(parse_evidence_event(channel, &event));
                        }
                        CandidateDisposition::Lookahead => report.truncated = true,
                        CandidateDisposition::Ignore => {}
                    }
                    // 即使本批超过上限，EvtNext 已交付的每个句柄也必须逐一关闭。
                    unsafe {
                        let _ = EvtClose(event);
                    }
                }
                if report.truncated || returned == 0 {
                    break;
                }
            }
            Err(error) if win32_code(&error) == ERROR_NO_MORE_ITEMS => break,
            Err(error) => {
                report.error = Some(windows_error(&format!("无法读取 {context}"), error));
                break;
            }
        }
    }
    unsafe {
        let _ = EvtClose(results);
    }
    report
}

/// 将事件 XML 转换成 USB 安装时间；通用 PnP 通道里的非 USB 事件正常跳过。
pub fn parse_install_event_xml(xml: &str) -> io::Result<Option<(String, DateTime<Utc>)>> {
    let Some(record) = parse_usb_event_xml("USB 事件日志", xml)? else {
        return Ok(None);
    };
    let key = legacy_key(&record)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "USB 事件身份无效"))?;
    Ok(Some((
        key,
        record.time.expect("解析成功的事件始终包含时间"),
    )))
}

/// 将 Windows `EvtRender` 的标准事件 XML 转为可追溯的 USB 证据。
pub fn parse_usb_event_xml(channel: &str, xml: &str) -> io::Result<Option<UsbEvidenceRecord>> {
    let provider = extract_start_tag(xml, "Provider")
        .and_then(|tag| extract_attribute(tag, "Name"))
        .map(xml_unescape);
    let event_id = extract_element_text(xml, "EventID").map(xml_unescape);
    let record_id = extract_element_text(xml, "EventRecordID").map(xml_unescape);
    let original_time = extract_start_tag(xml, "TimeCreated")
        .and_then(|tag| extract_attribute(tag, "SystemTime"))
        .map(xml_unescape);
    let data = extract_named_data(xml);

    const IDENTITY_FIELDS: [&str; 6] = [
        "DeviceInstanceId",
        "DeviceInstancePath",
        "DeviceId",
        "InstanceId",
        "InstancePath",
        "DevicePath",
    ];
    let raw_identity = IDENTITY_FIELDS.iter().find_map(|wanted| {
        data.iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
            .map(|(_, value)| value.trim())
            .filter(|value| !value.is_empty())
    });
    let identity = raw_identity.filter(|value| is_structured_usb_identity(value));

    if identity.is_none() {
        // 明确的 PCI 等实例优先判为非 USB，不能被消息文本里的 “USB” 误导。
        if let Some(raw_identity) = raw_identity {
            return if contains_usb_marker(raw_identity) {
                Err(invalid_data("USB 事件缺少可识别的设备实例"))
            } else {
                Ok(None)
            };
        }
        let usb_hint = is_candidate_usb_event(channel, provider.as_deref(), event_id.as_deref())
            || data.iter().any(|(_, value)| contains_usb_marker(value))
            || contains_usb_marker(xml);
        return if usb_hint {
            Err(invalid_data("USB 事件缺少可识别的设备实例"))
        } else {
            Ok(None)
        };
    }
    let identity = identity.expect("上方已检查设备身份");
    let original_time = original_time.ok_or_else(|| invalid_data("USB 事件缺少有效 SystemTime"))?;
    let time = DateTime::parse_from_rfc3339(&original_time)
        .map(|value| value.with_timezone(&Utc))
        .map_err(|_| invalid_data("USB 事件缺少有效 SystemTime"))?;
    let action = data
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("Action"))
        .map(|(_, value)| classify_action(value))
        .unwrap_or(EvidenceAction::Seen);
    let source_name = provider
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("USB事件日志");
    let mut record = UsbEvidenceRecord::new(action, Some(time), source_name, channel)
        .with_original_time(original_time);
    record.source_record_id = record_id;
    let (vid, pid) = parse_vid_pid(identity);
    record.vid = vid;
    record.pid = pid;

    if identity.to_ascii_uppercase().starts_with(r"USBSTOR\") {
        record.storage_id = Some(format!(
            r"USBSTOR\{}",
            identity
                .split_once('\\')
                .map(|(_, suffix)| suffix)
                .unwrap_or_default()
        ));
    } else {
        record.device_instance = Some(identity.to_string());
        record.serial = identity
            .rsplit_once('\\')
            .and_then(|(_, serial)| stable_serial_from_instance(serial));
    }

    if let Some(provider) = provider {
        record.raw_fields.push(("Provider".to_string(), provider));
    }
    if let Some(event_id) = event_id {
        record.raw_fields.push(("EventID".to_string(), event_id));
    }
    record.raw_fields.extend(data);
    Ok(Some(record))
}

/// 单条句柄独立渲染并解析，调用方负责关闭句柄。
fn parse_evidence_event(
    channel: &str,
    h_event: &EVT_HANDLE,
) -> io::Result<Option<UsbEvidenceRecord>> {
    let xml = render_event_xml(h_event)?;
    parse_usb_event_xml(channel, &xml)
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

fn win32_code(error: &windows::core::Error) -> i32 {
    (error.code().0 as u32 & 0xffff) as i32
}

fn invalid_data(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn contains_usb_marker(value: &str) -> bool {
    let upper = value.to_ascii_uppercase();
    upper.contains("USB")
}

fn is_structured_usb_identity(value: &str) -> bool {
    let upper = value.trim().to_ascii_uppercase();
    upper.starts_with(r"USB\") || upper.starts_with(r"USBSTOR\") || upper.contains("VID_")
}

fn is_candidate_usb_event(channel: &str, provider: Option<&str>, event_id: Option<&str>) -> bool {
    let provider = provider.unwrap_or_default();
    let event_id = event_id.unwrap_or_default().trim();
    (event_id == "2003"
        && (channel.eq_ignore_ascii_case(DRIVER_CHANNEL)
            || provider.eq_ignore_ascii_case("Microsoft-Windows-DriverFrameworks-UserMode")))
        || (matches!(event_id, "400" | "219")
            && (channel.eq_ignore_ascii_case(SYSTEM_CHANNEL)
                || provider.eq_ignore_ascii_case("Microsoft-Windows-Kernel-PnP")))
}

fn classify_action(value: &str) -> EvidenceAction {
    match value.trim().to_ascii_uppercase().as_str() {
        "CONNECTED" | "ARRIVAL" => EvidenceAction::Connected,
        "DISCONNECTED" | "REMOVAL" => EvidenceAction::Disconnected,
        _ => EvidenceAction::Seen,
    }
}

/// 仅提取 Windows 事件 XML 的开始标签，不承担通用 XML 解析职责。
fn extract_start_tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let upper = xml.to_ascii_uppercase();
    let needle = format!("<{}", name.to_ascii_uppercase());
    let mut offset = 0;
    while let Some(relative) = upper[offset..].find(&needle) {
        let start = offset + relative;
        let boundary = upper.as_bytes().get(start + needle.len()).copied();
        if matches!(boundary, Some(b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/')) {
            let end = upper[start..].find('>')? + start + 1;
            return Some(&xml[start..end]);
        }
        offset = start + needle.len();
    }
    None
}

/// 从开始标签读取单引号或双引号属性。
fn extract_attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let upper = tag.to_ascii_uppercase();
    let wanted = name.to_ascii_uppercase();
    let mut offset = 0;
    while let Some(relative) = upper[offset..].find(&wanted) {
        let start = offset + relative;
        let before_ok = start == 0
            || bytes
                .get(start.wrapping_sub(1))
                .is_some_and(u8::is_ascii_whitespace);
        let mut cursor = start + wanted.len();
        let after_ok = bytes
            .get(cursor)
            .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b'=');
        if before_ok && after_ok {
            while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
                cursor += 1;
            }
            if bytes.get(cursor) != Some(&b'=') {
                offset = cursor;
                continue;
            }
            cursor += 1;
            while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
                cursor += 1;
            }
            let quote = *bytes.get(cursor)?;
            if quote != b'\'' && quote != b'"' {
                return None;
            }
            cursor += 1;
            let end = bytes[cursor..].iter().position(|byte| *byte == quote)? + cursor;
            return Some(&tag[cursor..end]);
        }
        offset = cursor;
    }
    None
}

fn extract_element_text<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let start_tag = extract_start_tag(xml, name)?;
    let start = xml.as_ptr() as usize;
    let content_start = start_tag.as_ptr() as usize - start + start_tag.len();
    let upper = xml.to_ascii_uppercase();
    let closing = format!("</{}>", name.to_ascii_uppercase());
    let end = upper[content_start..].find(&closing)? + content_start;
    Some(xml[content_start..end].trim())
}

fn extract_named_data(xml: &str) -> Vec<(String, String)> {
    let upper = xml.to_ascii_uppercase();
    let mut fields = Vec::new();
    let mut offset = 0;
    while let Some(relative) = upper[offset..].find("<DATA") {
        let start = offset + relative;
        let boundary = upper.as_bytes().get(start + 5).copied();
        if !matches!(boundary, Some(b' ' | b'\t' | b'\r' | b'\n' | b'>')) {
            offset = start + 5;
            continue;
        }
        let Some(tag_end) = upper[start..].find('>').map(|value| start + value + 1) else {
            break;
        };
        let Some(close) = upper[tag_end..]
            .find("</DATA>")
            .map(|value| tag_end + value)
        else {
            break;
        };
        if let Some(name) = extract_attribute(&xml[start..tag_end], "Name") {
            fields.push((xml_unescape(name), xml_unescape(xml[tag_end..close].trim())));
        }
        offset = close + "</DATA>".len();
    }
    fields
}

fn xml_unescape(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::{CandidateDisposition, ChannelEvidenceReport, candidate_disposition};
    use crate::app::SourceState;
    use crate::usb::model::{EvidenceAction, UsbEvidenceRecord};
    use std::io;

    #[test]
    fn accumulator_keeps_success_after_rejected_event() {
        let mut report = ChannelEvidenceReport::default();
        report.retain(Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "broken event",
        )));
        report.retain(Ok(Some(UsbEvidenceRecord::new(
            EvidenceAction::Seen,
            None,
            "测试",
            "System",
        ))));

        assert_eq!(report.rejected, 1);
        assert_eq!(report.evidence.len(), 1);
    }

    #[test]
    fn rejected_event_is_more_severe_than_truncation() {
        let mut report = ChannelEvidenceReport {
            truncated: true,
            ..Default::default()
        };
        report.retain(Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "broken event",
        )));

        assert_eq!(
            report.status("测试事件日志", "System").state,
            SourceState::Failed
        );
    }

    #[test]
    fn lookahead_only_marks_limit_plus_one_as_truncated() {
        let limit = 3;
        assert_eq!(
            (0..limit)
                .map(|position| candidate_disposition(position, limit))
                .collect::<Vec<_>>(),
            vec![CandidateDisposition::Parse; limit]
        );
        assert_eq!(
            candidate_disposition(limit, limit),
            CandidateDisposition::Lookahead
        );
        assert_eq!(
            candidate_disposition(limit + 1, limit),
            CandidateDisposition::Ignore
        );
    }
}
