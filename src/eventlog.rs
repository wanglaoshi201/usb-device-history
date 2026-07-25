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
const CONFIG_CHANNEL: &str = "Microsoft-Windows-Kernel-PnP/Configuration";
const CHANNEL_QUERIES: [(&str, &str, &str); 3] = [
    (
        "DriverFrameworks-UserMode USB 事件",
        DRIVER_CHANNEL,
        "*[System/EventID=2003]",
    ),
    (
        "System/Kernel-PnP 219 USB 事件",
        SYSTEM_CHANNEL,
        "*[System[Provider[@Name='Microsoft-Windows-Kernel-PnP'] and EventID=219]]",
    ),
    (
        "Kernel-PnP Configuration 400 USB 事件",
        CONFIG_CHANNEL,
        "*[System/EventID=400]",
    ),
];

/// USB 安装事件读取结果；达到上限时保留已读数据并明确标记截断。
pub struct InstallTimestampReport {
    pub timestamps: HashMap<String, DateTime<Utc>>,
    pub truncated: bool,
}

/// 三个 Windows 事件通道的独立扫描结果。
#[derive(Debug, Clone)]
pub struct UsbEventScanReport {
    pub evidence: Vec<UsbEvidenceRecord>,
    pub sources: Vec<SourceStatus>,
    pub truncated: bool,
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

/// 计算本批实际解析数，并把候选计数封顶在 `limit + 1`。
fn apply_batch_limit(current: usize, returned: usize, limit: usize) -> (usize, bool, usize) {
    let parse_count = returned.min(limit.saturating_sub(current));
    let lookahead = returned > parse_count;
    let candidate_count = current
        .saturating_add(parse_count)
        .min(limit)
        .saturating_add(usize::from(lookahead));
    (parse_count, lookahead, candidate_count)
}

/// Query Windows Event Logs natively for USB device installation timestamps
/// No PowerShell or wevtutil spawning - uses Windows API directly
pub fn get_install_timestamps() -> io::Result<InstallTimestampReport> {
    legacy_report_from_scan(collect_usb_event_evidence())
}

fn legacy_report_from_scan(report: UsbEventScanReport) -> io::Result<InstallTimestampReport> {
    let timestamps = legacy_timestamps_from_evidence(&report.evidence);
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
        truncated: report.truncated,
    })
}

/// 旧接口只把 2003 与 400 当安装时间，并保持 DriverFrameworks 优先语义。
fn legacy_timestamps_from_evidence(
    evidence: &[UsbEvidenceRecord],
) -> HashMap<String, DateTime<Utc>> {
    let mut driver: HashMap<String, DateTime<Utc>> = HashMap::new();
    let mut configuration: HashMap<String, DateTime<Utc>> = HashMap::new();
    for record in evidence {
        let event_id = record
            .raw_fields
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("EventID"))
            .map(|(_, value)| value.trim());
        let target = if record.source_locator.eq_ignore_ascii_case(DRIVER_CHANNEL)
            && event_id == Some("2003")
        {
            &mut driver
        } else if record.source_locator.eq_ignore_ascii_case(CONFIG_CHANNEL)
            && event_id == Some("400")
        {
            &mut configuration
        } else {
            continue;
        };
        if let (Some(key), Some(time)) = (legacy_key(record), record.time) {
            target
                .entry(key)
                .and_modify(|existing| *existing = (*existing).max(time))
                .or_insert(time);
        }
    }
    configuration.extend(driver);
    configuration
}

fn legacy_key(record: &UsbEvidenceRecord) -> Option<String> {
    if let Some(device_instance) = record.device_instance.as_deref() {
        let normalized = device_instance.trim().to_ascii_uppercase();
        normalized.strip_prefix(r"USB\").map(str::to_string)
    } else {
        record.storage_id.as_ref().map(|_| "USBSTOR".to_string())
    }
}

/// 独立扫描三个事件通道；任一失败不阻断其他通道。
pub fn collect_usb_event_evidence() -> UsbEventScanReport {
    let reports = CHANNEL_QUERIES
        .map(|(source, channel, query)| query_channel_evidence(channel, query, source));
    let sources = reports
        .iter()
        .zip(CHANNEL_QUERIES)
        .map(|(report, (source, channel, _))| report.status(source, channel))
        .collect();
    let truncated = reports.iter().any(|report| report.truncated);
    let evidence = reports
        .into_iter()
        .flat_map(|report| report.evidence)
        .collect();
    UsbEventScanReport {
        evidence,
        sources,
        truncated,
    }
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
                let (parse_count, lookahead, candidate_count) =
                    apply_batch_limit(report.candidates, returned as usize, MAX_EVENTS_PER_CHANNEL);
                report.candidates = candidate_count;
                for (index, raw_handle) in handles.into_iter().take(returned as usize).enumerate() {
                    let event = EVT_HANDLE(raw_handle);
                    if index < parse_count {
                        report.retain(parse_evidence_event(channel, &event));
                    }
                    // 即使本批超过上限，EvtNext 已交付的每个句柄也必须逐一关闭。
                    unsafe {
                        let _ = EvtClose(event);
                    }
                }
                report.truncated |= lookahead;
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
    let record = match parse_usb_event_xml("USB 事件日志", xml)? {
        Some(record) => record,
        None if contains_structured_usb_marker(xml) => {
            return Err(invalid_data("USB 事件缺少可识别的设备实例"));
        }
        None => return Ok(None),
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
    let system = extract_unique_element_content(xml, "System").unwrap_or_default();
    let event_data = extract_unique_element_content(xml, "EventData").unwrap_or_default();
    let provider = extract_start_tag(system, "Provider")
        .and_then(|tag| extract_attribute(tag, "Name"))
        .map(xml_unescape);
    let event_id = extract_element_text(system, "EventID").map(xml_unescape);
    let record_id = extract_element_text(system, "EventRecordID").map(xml_unescape);
    let original_time = extract_start_tag(system, "TimeCreated")
        .and_then(|tag| extract_attribute(tag, "SystemTime"))
        .map(xml_unescape);
    let data = extract_named_data(event_data);

    const IDENTITY_FIELDS: [&str; 6] = [
        "DeviceInstanceId",
        "DeviceInstancePath",
        "DeviceId",
        "InstanceId",
        "InstancePath",
        "DevicePath",
    ];
    let driver_name_is_identity = provider
        .as_deref()
        .is_some_and(|value| value.eq_ignore_ascii_case("Microsoft-Windows-Kernel-PnP"))
        && event_id
            .as_deref()
            .is_some_and(|value| value.trim() == "219");
    let identity_values = data
        .iter()
        .filter_map(|(name, value)| {
            (IDENTITY_FIELDS
                .iter()
                .any(|wanted| name.eq_ignore_ascii_case(wanted))
                || (driver_name_is_identity && name.eq_ignore_ascii_case("DriverName")))
            .then(|| value.trim())
            .filter(|value| !value.is_empty())
        })
        .collect::<Vec<_>>();
    let mut identity = None;
    let mut normalized_identity: Option<String> = None;
    for &value in &identity_values {
        let normalized = value.to_ascii_uppercase();
        if normalized_identity
            .as_ref()
            .is_some_and(|existing| existing != &normalized)
        {
            return Err(invalid_data("USB 事件包含冲突的设备实例"));
        }
        normalized_identity.get_or_insert(normalized);
        identity.get_or_insert(value);
    }

    let raw_identity = identity;
    let identity = raw_identity.filter(|value| is_structured_usb_identity(value));
    if identity.is_none() {
        let usb_hint = if let Some(value) = raw_identity {
            contains_usb_marker(value)
        } else {
            requires_usb_identity(channel, provider.as_deref(), event_id.as_deref())
                || data
                    .iter()
                    .any(|(_, value)| contains_structured_usb_marker(value))
        };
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
    let action = classify_actions(&data);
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

fn contains_structured_usb_marker(value: &str) -> bool {
    let upper = value.to_ascii_uppercase();
    upper.contains(r"USB\") || upper.contains(r"USBSTOR\")
}

fn is_structured_usb_identity(value: &str) -> bool {
    let upper = value.trim().to_ascii_uppercase();
    upper.starts_with(r"USB\") || upper.starts_with(r"USBSTOR\")
}

fn requires_usb_identity(channel: &str, provider: Option<&str>, event_id: Option<&str>) -> bool {
    let provider = provider.unwrap_or_default();
    let event_id = event_id.unwrap_or_default().trim();
    event_id == "2003"
        && (channel.eq_ignore_ascii_case(DRIVER_CHANNEL)
            || provider.eq_ignore_ascii_case("Microsoft-Windows-DriverFrameworks-UserMode"))
}

fn classify_action_value(value: &str) -> EvidenceAction {
    match value.trim().to_ascii_uppercase().as_str() {
        "CONNECTED" | "ARRIVAL" => EvidenceAction::Connected,
        "DISCONNECTED" | "REMOVAL" => EvidenceAction::Disconnected,
        _ => EvidenceAction::Seen,
    }
}

/// 只有全部非空 Action 都明确且一致时才提升为连接或断开。
fn classify_actions(data: &[(String, String)]) -> EvidenceAction {
    let mut action = None;
    for value in data
        .iter()
        .filter(|(name, value)| name.eq_ignore_ascii_case("Action") && !value.trim().is_empty())
        .map(|(_, value)| classify_action_value(value))
    {
        if value == EvidenceAction::Seen || action.is_some_and(|existing| existing != value) {
            return EvidenceAction::Seen;
        }
        action.get_or_insert(value);
    }
    action.unwrap_or(EvidenceAction::Seen)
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

/// 逐个读取属性；属性值中的伪 `Name=` 文本不会被当成属性。
fn extract_attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let mut cursor = 1;
    while bytes
        .get(cursor)
        .is_some_and(|byte| !byte.is_ascii_whitespace() && !matches!(byte, b'>' | b'/'))
    {
        cursor += 1;
    }
    loop {
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        if !bytes
            .get(cursor)
            .is_some_and(|byte| !matches!(byte, b'>' | b'/'))
        {
            return None;
        }
        let attribute_start = cursor;
        while bytes
            .get(cursor)
            .is_some_and(|byte| !byte.is_ascii_whitespace() && !matches!(byte, b'=' | b'>' | b'/'))
        {
            cursor += 1;
        }
        let attribute_name = &tag[attribute_start..cursor];
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'=') {
            return None;
        }
        cursor += 1;
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        let quote = *bytes.get(cursor)?;
        if !matches!(quote, b'\'' | b'"') {
            return None;
        }
        cursor += 1;
        let value_start = cursor;
        let value_end = bytes[cursor..].iter().position(|byte| *byte == quote)? + cursor;
        if attribute_name.eq_ignore_ascii_case(name) {
            return Some(&tag[value_start..value_end]);
        }
        cursor = value_end + 1;
    }
}

fn extract_element_text<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    extract_unique_element_content(xml, name).map(str::trim)
}

/// 提取唯一同名元素内容，避免作用域被第二个伪节点覆盖。
fn extract_unique_element_content<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let start_tag = extract_start_tag(xml, name)?;
    let start = xml.as_ptr() as usize;
    let content_start = start_tag.as_ptr() as usize - start + start_tag.len();
    let upper = xml.to_ascii_uppercase();
    let closing = format!("</{}>", name.to_ascii_uppercase());
    let end = upper[content_start..].find(&closing)? + content_start;
    let after = end + closing.len();
    if extract_start_tag(&xml[content_start..end], name).is_some()
        || extract_start_tag(&xml[after..], name).is_some()
    {
        return None;
    }
    Some(&xml[content_start..end])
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
    use super::{
        CHANNEL_QUERIES, CONFIG_CHANNEL, ChannelEvidenceReport, DRIVER_CHANNEL, SYSTEM_CHANNEL,
        UsbEventScanReport, apply_batch_limit, legacy_report_from_scan,
        legacy_timestamps_from_evidence,
    };
    use crate::app::{SourceState, SourceStatus};
    use crate::usb::model::{EvidenceAction, UsbEvidenceRecord};
    use chrono::{TimeZone, Utc};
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
    fn channel_queries_match_real_windows_event_locations() {
        assert_eq!(
            CHANNEL_QUERIES,
            [
                (
                    "DriverFrameworks-UserMode USB 事件",
                    "Microsoft-Windows-DriverFrameworks-UserMode/Operational",
                    "*[System/EventID=2003]",
                ),
                (
                    "System/Kernel-PnP 219 USB 事件",
                    "System",
                    "*[System[Provider[@Name='Microsoft-Windows-Kernel-PnP'] and EventID=219]]",
                ),
                (
                    "Kernel-PnP Configuration 400 USB 事件",
                    "Microsoft-Windows-Kernel-PnP/Configuration",
                    "*[System/EventID=400]",
                ),
            ]
        );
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
    fn batch_limit_counts_only_parsed_items_and_one_lookahead() {
        assert_eq!(apply_batch_limit(4_992, 64, 5_000), (8, true, 5_001));
        assert_eq!(apply_batch_limit(4_992, 8, 5_000), (8, false, 5_000));
    }

    #[test]
    fn legacy_truncation_is_independent_from_failed_source_state() {
        let mut channel = ChannelEvidenceReport {
            truncated: true,
            ..Default::default()
        };
        channel.retain(Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "broken event",
        )));
        let status = channel.status("测试事件日志", "System");
        assert_eq!(status.state, SourceState::Failed);

        let legacy = legacy_report_from_scan(UsbEventScanReport {
            evidence: Vec::new(),
            sources: vec![
                status,
                SourceStatus::new("第二事件日志", SourceState::Empty),
                SourceStatus::new("第三事件日志", SourceState::Empty),
            ],
            truncated: true,
        })
        .unwrap();
        assert!(legacy.truncated);
    }

    #[test]
    fn legacy_timestamps_keep_latest_supported_event_with_driver_priority() {
        fn evidence(
            channel: &str,
            event_id: &str,
            hour: u32,
            device_instance: &str,
        ) -> UsbEvidenceRecord {
            let mut record = UsbEvidenceRecord::new(
                EvidenceAction::Seen,
                Some(Utc.with_ymd_and_hms(2026, 7, 25, hour, 0, 0).unwrap()),
                "测试",
                channel,
            )
            .with_device_instance(device_instance);
            record
                .raw_fields
                .push(("EventID".to_string(), event_id.to_string()));
            record
        }

        let timestamps = legacy_timestamps_from_evidence(&[
            evidence(DRIVER_CHANNEL, "2003", 1, r"USB\VID_1000&PID_0001\DRIVER"),
            evidence(DRIVER_CHANNEL, "2003", 3, r"USB\VID_1000&PID_0001\DRIVER"),
            evidence(CONFIG_CHANNEL, "400", 2, r"USB\VID_2000&PID_0002\CONFIG"),
            evidence(CONFIG_CHANNEL, "400", 4, r"USB\VID_2000&PID_0002\CONFIG"),
            evidence(CONFIG_CHANNEL, "400", 9, r"USB\VID_3000&PID_0003\BOTH"),
            evidence(DRIVER_CHANNEL, "2003", 2, r"USB\VID_3000&PID_0003\BOTH"),
            evidence(SYSTEM_CHANNEL, "219", 10, r"USB\VID_4000&PID_0004\SEEN"),
            evidence(
                SYSTEM_CHANNEL,
                "2003",
                10,
                r"USB\VID_5000&PID_0005\WRONG-CHANNEL",
            ),
        ]);

        assert_eq!(timestamps.len(), 3);
        assert_eq!(
            timestamps[r"VID_1000&PID_0001\DRIVER"],
            Utc.with_ymd_and_hms(2026, 7, 25, 3, 0, 0).unwrap()
        );
        assert_eq!(
            timestamps[r"VID_2000&PID_0002\CONFIG"],
            Utc.with_ymd_and_hms(2026, 7, 25, 4, 0, 0).unwrap()
        );
        assert_eq!(
            timestamps[r"VID_3000&PID_0003\BOTH"],
            Utc.with_ymd_and_hms(2026, 7, 25, 2, 0, 0).unwrap()
        );
        assert!(!timestamps.contains_key(r"VID_4000&PID_0004\SEEN"));
        assert!(!timestamps.contains_key(r"VID_5000&PID_0005\WRONG-CHANNEL"));
    }
}
