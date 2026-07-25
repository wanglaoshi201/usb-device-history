//! 将采集层数据转换为界面可直接显示的中文文本。

use chrono::Local;

use crate::app::{SourceState, SourceStatus, UsbScanReport};
use crate::browser::{BrowserScanReport, BrowserVisit};
use crate::device::UsbDevice;
use crate::network::{
    NETWORK_PROFILE_CHANNEL, NLA_CHANNEL, NetworkEvent, NetworkKind, NetworkScanReport,
    WLAN_CHANNEL,
};

/// 生成 USB 列表的七个固定列，避免 Win32 控件层重复判断缺失字段。
pub fn usb_row_values(device: &UsbDevice) -> [String; 7] {
    let vid_pid = match (&device.vid, &device.pid) {
        (Some(vid), Some(pid)) => format!("{vid}:{pid}"),
        _ => "—".to_string(),
    };
    let install_time = device
        .install_time
        .map(|time| {
            time.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| "未记录".to_string());

    [
        device.device_category.as_str().to_string(),
        device.display_name().to_string(),
        vid_pid,
        missing_as_dash(&device.serial_number),
        device
            .vendor_name
            .clone()
            .unwrap_or_else(|| "—".to_string()),
        install_time,
        device.install_time_source.unwrap_or("未记录").to_string(),
    ]
}

/// 生成单个数据源的用户可理解状态；底层错误保留在括号中便于排查。
pub fn source_status_text(status: &SourceStatus) -> String {
    let state = match status.state {
        SourceState::Available => "可用",
        SourceState::Empty => "未发现记录",
        SourceState::Unavailable => "系统未提供",
        SourceState::AccessDenied => "权限不足",
        SourceState::Corrupt => "内容损坏",
        SourceState::ClearedOrRotated => "可能已清理或轮转",
        SourceState::Truncated => "达到读取上限",
        SourceState::Failed => "读取失败",
    };
    match status.detail.as_deref() {
        Some(detail) if !detail.trim().is_empty() => {
            format!("{}：{}（{}）", status.name, state, detail)
        }
        _ => format!("{}：{}", status.name, state),
    }
}

/// 生成 USB 页底部扫描摘要。
pub fn usb_scan_summary(report: &UsbScanReport) -> String {
    let completeness = if report.is_partial() {
        "部分数据源读取失败或未完整读取，无法确认完整总数"
    } else {
        "数据源读取完成"
    };
    format!(
        "扫描完成：当前已读取 {} 个 USB 设备，当前可移动盘 {} 个；{}。扫描时间 {}",
        report.devices.len(),
        report.current_removable_drives.len(),
        completeness,
        report.scanned_at.format("%Y-%m-%d %H:%M:%S")
    )
}

/// 生成网络时间线的七个固定列。
pub fn network_row_values(event: &NetworkEvent) -> [String; 7] {
    let reason = match (&event.reason, &event.reason_code) {
        (Some(reason), Some(code)) => format!("{reason}（代码 {code}）"),
        (Some(reason), None) => reason.clone(),
        (None, Some(code)) => format!("代码 {code}"),
        (None, None) => "—".to_string(),
    };
    let source = match event.channel {
        WLAN_CHANNEL => "WLAN-AutoConfig",
        NETWORK_PROFILE_CHANNEL => "NetworkProfile",
        NLA_CHANNEL => "NlaSvc",
        _ => event.channel,
    };

    [
        event
            .time
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string(),
        event.kind.as_str().to_string(),
        event.action.as_str().to_string(),
        event
            .network_name
            .clone()
            .unwrap_or_else(|| "—".to_string()),
        event
            .adapter_name
            .clone()
            .unwrap_or_else(|| "—".to_string()),
        reason,
        match event.interface_guid.as_deref() {
            Some(guid) => format!("{source} / {} / {guid}", event.event_id),
            None => format!("{source} / {}", event.event_id),
        },
    ]
}

/// 生成网络页底部扫描摘要，并明确区分无线与介质类型不确定的系统网络事件。
pub fn network_scan_summary(report: &NetworkScanReport) -> String {
    let wireless = report
        .events
        .iter()
        .filter(|event| event.kind == NetworkKind::Wireless)
        .count();
    let other = report.events.len() - wireless;
    let completeness = if report.is_partial() {
        "部分数据源读取失败，无法确认完整总数"
    } else {
        "数据源读取完成"
    };
    format!(
        "网络记录：无线 {} 条，有线/系统 {} 条，当前已读取 {} 条；{}。",
        wireless,
        other,
        report.events.len(),
        completeness
    )
}

/// 生成浏览器虚拟列表的七个固定列。
pub fn browser_row_values(visit: &BrowserVisit) -> [String; 7] {
    [
        visit
            .time
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string(),
        visit.browser.to_string(),
        visit.profile.clone(),
        visit.title.clone().unwrap_or_else(|| "—".to_string()),
        visit.domain.clone().unwrap_or_else(|| "—".to_string()),
        visit.url.clone(),
        visit
            .source_path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| "IE URL History COM".to_string()),
    ]
}

/// 浏览器页始终附带证据边界，避免把落盘历史误判为成功加载证明。
pub fn browser_scan_summary(report: &BrowserScanReport) -> String {
    let completeness = if report.is_partial() {
        "部分数据源读取失败，无法确认完整总数"
    } else {
        "数据源读取完成"
    };
    format!(
        "浏览器访问记录当前已读取 {} 条；{}。注意：历史记录表示浏览器曾记录该地址，不能证明网页已成功加载。",
        report.visits.len(),
        completeness
    )
}

fn missing_as_dash(value: &str) -> String {
    if value.trim().is_empty() {
        "—".to_string()
    } else {
        value.to_string()
    }
}
