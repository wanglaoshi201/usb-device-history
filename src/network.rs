//! 从 Windows 已有事件日志读取无线、有线及系统网络历史。

use std::io;
use std::mem::size_of;

use chrono::{DateTime, Utc};
use windows::Win32::System::EventLog::*;
use windows::core::PWSTR;

use crate::app::{SourceState, SourceStatus};

pub const WLAN_CHANNEL: &str = "Microsoft-Windows-WLAN-AutoConfig/Operational";
pub const NETWORK_PROFILE_CHANNEL: &str = "Microsoft-Windows-NetworkProfile/Operational";
pub const NLA_CHANNEL: &str = "Microsoft-Windows-NlaSvc/Operational";

const MAX_EVENTS_PER_CHANNEL: usize = 5_000;
const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
const ERROR_NO_MORE_ITEMS: i32 = 259;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkKind {
    Wireless,
    /// NetworkProfile 通道本身不提供可靠介质类型，因此不能把 VPN 或无线记录误报为有线。
    WiredOrSystem,
    System,
}

impl NetworkKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Wireless => "无线",
            Self::WiredOrSystem => "有线/系统网络",
            Self::System => "系统网络",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkAction {
    Connected,
    Disconnected,
    Failed,
}

impl NetworkAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Connected => "已连接",
            Self::Disconnected => "已断开",
            Self::Failed => "连接失败",
        }
    }
}

#[derive(Debug, Clone)]
pub struct NetworkEvent {
    pub time: DateTime<Utc>,
    pub kind: NetworkKind,
    pub action: NetworkAction,
    pub network_name: Option<String>,
    pub adapter_name: Option<String>,
    pub interface_guid: Option<String>,
    pub reason: Option<String>,
    pub reason_code: Option<String>,
    pub channel: &'static str,
    pub event_id: u32,
}

#[derive(Debug, Clone)]
pub struct NetworkScanReport {
    pub events: Vec<NetworkEvent>,
    pub sources: Vec<SourceStatus>,
}

struct ChannelEvents {
    events: Vec<NetworkEvent>,
    rejected: usize,
}

impl NetworkScanReport {
    pub fn is_partial(&self) -> bool {
        self.sources.iter().any(SourceStatus::is_partial)
    }
}

/// 顺序读取三个独立通道；单个通道不可用时仍返回其他通道的记录。
pub fn collect_network_report() -> NetworkScanReport {
    let specifications = [
        (
            "WLAN-AutoConfig（Microsoft-Windows-WLAN-AutoConfig/Operational）",
            WLAN_CHANNEL,
            "*[System[(EventID=8001 or EventID=8002 or EventID=8003)]]",
        ),
        (
            "NetworkProfile（Microsoft-Windows-NetworkProfile/Operational）",
            NETWORK_PROFILE_CHANNEL,
            "*[System[(EventID=10000 or EventID=10001)]]",
        ),
        (
            "NlaSvc（Microsoft-Windows-NlaSvc/Operational）",
            NLA_CHANNEL,
            "*[System[(EventID=4205)]]",
        ),
    ];
    let mut events = Vec::new();
    let mut sources = Vec::new();

    for (name, channel, query) in specifications {
        match query_channel(channel, query) {
            Ok(channel_events) => {
                sources.push(if channel_events.rejected > 0 {
                    SourceStatus {
                        name,
                        state: SourceState::Failed,
                        detail: Some(format!(
                            "{} 条事件无法呈现或解析，已显示其余可读记录",
                            channel_events.rejected
                        )),
                    }
                } else {
                    SourceStatus::new(
                        name,
                        if channel_events.events.is_empty() {
                            SourceState::Empty
                        } else {
                            SourceState::Available
                        },
                    )
                });
                events.extend(channel_events.events);
            }
            Err(error) => sources.push(SourceStatus::from_io_error(name, &error)),
        }
    }

    events.sort_by(|left, right| right.time.cmp(&left.time));
    NetworkScanReport { events, sources }
}

/// 将单条事件 XML 转换为统一网络时间线记录。
pub fn parse_network_event_xml(channel: &'static str, xml: &str) -> Option<NetworkEvent> {
    let event_id = element_text(xml, "EventID")?.parse().ok()?;
    let time = time_created(xml)?;
    let (kind, action) = match (channel, event_id) {
        (WLAN_CHANNEL, 8001) => (NetworkKind::Wireless, NetworkAction::Connected),
        (WLAN_CHANNEL, 8002) => (NetworkKind::Wireless, NetworkAction::Failed),
        (WLAN_CHANNEL, 8003) => (NetworkKind::Wireless, NetworkAction::Disconnected),
        (NETWORK_PROFILE_CHANNEL, 10000) => (NetworkKind::WiredOrSystem, NetworkAction::Connected),
        (NETWORK_PROFILE_CHANNEL, 10001) => {
            (NetworkKind::WiredOrSystem, NetworkAction::Disconnected)
        }
        (NLA_CHANNEL, 4205) => (NetworkKind::System, NetworkAction::Failed),
        _ => return None,
    };

    let (network_name, adapter_name, interface_guid, reason, reason_code) = match channel {
        WLAN_CHANNEL => (
            first_data(xml, &["SSID", "ProfileName"]),
            first_data(xml, &["InterfaceDescription", "Adapter"]),
            first_data(xml, &["InterfaceGuid", "DeviceGuid"]),
            first_data(xml, &["FailureReason", "Reason"]),
            data_value(xml, "ReasonCode"),
        ),
        NETWORK_PROFILE_CHANNEL => (
            data_value(xml, "Name"),
            data_value(xml, "Description"),
            data_value(xml, "Guid"),
            None,
            None,
        ),
        NLA_CHANNEL => (
            data_value(xml, "GatewayIpAddress"),
            None,
            data_value(xml, "InterfaceGuid"),
            Some("NLA 网络识别失败".to_string()),
            data_value(xml, "ErrorCode"),
        ),
        _ => return None,
    };

    Some(NetworkEvent {
        time,
        kind,
        action,
        network_name,
        adapter_name,
        interface_guid,
        reason,
        reason_code,
        channel,
        event_id,
    })
}

fn query_channel(channel: &'static str, query: &str) -> io::Result<ChannelEvents> {
    let mut channel_wide = wide(channel);
    let mut query_wide = wide(query);
    let results = unsafe {
        EvtQuery(
            None,
            PWSTR(channel_wide.as_mut_ptr()),
            PWSTR(query_wide.as_mut_ptr()),
            0x201, // EvtQueryChannelPath | EvtQueryReverseDirection
        )
    }
    .map_err(|error| windows_error("无法查询网络事件日志", error))?;

    let result = read_query_results(results, channel);
    unsafe {
        let _ = EvtClose(results);
    }
    result
}

fn read_query_results(results: EVT_HANDLE, channel: &'static str) -> io::Result<ChannelEvents> {
    let mut events = Vec::new();
    let mut rejected = 0;
    while events.len() < MAX_EVENTS_PER_CHANNEL {
        let mut handles = [0isize; 64];
        let mut returned = 0u32;
        match unsafe { EvtNext(results, &mut handles, 0, 0, &mut returned) } {
            Ok(()) => {}
            Err(error) if win32_code(&error) == ERROR_NO_MORE_ITEMS => break,
            Err(error) => return Err(windows_error("无法读取网络事件", error)),
        }

        for raw_handle in handles.into_iter().take(returned as usize) {
            let event_handle = EVT_HANDLE(raw_handle);
            match render_event_xml(event_handle) {
                Ok(xml) => match parse_network_event_xml(channel, &xml) {
                    Some(event) => events.push(event),
                    None => rejected += 1,
                },
                Err(_) => rejected += 1,
            }
            unsafe {
                let _ = EvtClose(event_handle);
            }
            if events.len() == MAX_EVENTS_PER_CHANNEL {
                break;
            }
        }
    }
    Ok(ChannelEvents { events, rejected })
}

fn render_event_xml(event: EVT_HANDLE) -> io::Result<String> {
    let mut buffer = vec![0u16; 8_192];
    let mut used = 0u32;
    let mut property_count = 0u32;
    let first = unsafe {
        EvtRender(
            None,
            event,
            1, // EvtRenderEventXml
            (buffer.len() * size_of::<u16>()) as u32,
            Some(buffer.as_mut_ptr().cast()),
            &mut used,
            &mut property_count,
        )
    };
    if let Err(error) = first {
        if win32_code(&error) != ERROR_INSUFFICIENT_BUFFER {
            return Err(windows_error("无法呈现网络事件", error));
        }
        buffer.resize(used as usize / size_of::<u16>() + 1, 0);
        unsafe {
            EvtRender(
                None,
                event,
                1,
                (buffer.len() * size_of::<u16>()) as u32,
                Some(buffer.as_mut_ptr().cast()),
                &mut used,
                &mut property_count,
            )
        }
        .map_err(|error| windows_error("无法呈现网络事件", error))?;
    }

    let length = used as usize / size_of::<u16>();
    Ok(String::from_utf16_lossy(&buffer[..length])
        .trim_end_matches('\0')
        .to_string())
}

fn time_created(xml: &str) -> Option<DateTime<Utc>> {
    let start = xml.find("<TimeCreated")?;
    let fragment = &xml[start..xml[start..].find('>')? + start];
    let value = attribute_value(fragment, "SystemTime")?;
    DateTime::parse_from_rfc3339(&value)
        .ok()
        .map(|time| time.with_timezone(&Utc))
}

fn element_text(xml: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(decode_xml(&xml[start..end]))
}

fn data_value(xml: &str, name: &str) -> Option<String> {
    for quote in ['\'', '"'] {
        let marker = format!("Name={quote}{name}{quote}");
        let Some(marker_start) = xml.find(&marker) else {
            continue;
        };
        let Some(relative_start) = xml[marker_start..].find('>') else {
            continue;
        };
        let value_start = relative_start + marker_start + 1;
        let Some(relative_end) = xml[value_start..].find("</Data>") else {
            continue;
        };
        let value_end = relative_end + value_start;
        let value = decode_xml(&xml[value_start..value_end]);
        if !value.trim().is_empty() {
            return Some(value);
        }
    }
    None
}

fn first_data(xml: &str, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| data_value(xml, name))
}

fn attribute_value(fragment: &str, name: &str) -> Option<String> {
    for quote in ['\'', '"'] {
        let marker = format!("{name}={quote}");
        if let Some(start) = fragment.find(&marker) {
            let start = start + marker.len();
            let end = fragment[start..].find(quote)? + start;
            return Some(decode_xml(&fragment[start..end]));
        }
    }
    None
}

fn decode_xml(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn win32_code(error: &windows::core::Error) -> i32 {
    (error.code().0 as u32 & 0xffff) as i32
}

fn windows_error(context: &str, error: windows::core::Error) -> io::Error {
    let code = win32_code(&error);
    let kind = io::Error::from_raw_os_error(code).kind();
    io::Error::new(kind, format!("{context}: {error}"))
}
