//! 将采集层数据转换为界面可直接显示的中文文本。

use chrono::Local;

use crate::app::{SourceState, SourceStatus, UsbScanReport};
use crate::device::UsbDevice;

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
        "部分数据源读取失败"
    } else {
        "数据源读取完成"
    };
    format!(
        "扫描完成：发现 {} 个 USB 设备，当前可移动盘 {} 个；{}。扫描时间 {}",
        report.devices.len(),
        report.current_removable_drives.len(),
        completeness,
        report.scanned_at.format("%Y-%m-%d %H:%M:%S")
    )
}

fn missing_as_dash(value: &str) -> String {
    if value.trim().is_empty() {
        "—".to_string()
    } else {
        value.to_string()
    }
}
