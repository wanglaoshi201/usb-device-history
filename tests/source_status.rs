use std::io;

use chrono::Local;
use usb_device_history::app::{SourceState, SourceStatus, UsbScanReport};
use usb_device_history::presentation::{source_status_text, usb_scan_summary};
use usb_device_history::usb::model::UsbDeepReport;

/// 缺少数据源不等于扫描失败；只有实际读取异常才标记为“部分数据”。
#[test]
fn only_problem_states_mark_a_scan_partial() {
    assert!(!SourceStatus::new("注册表", SourceState::Available).is_partial());
    assert!(!SourceStatus::new("安装日志", SourceState::Empty).is_partial());
    assert!(!SourceStatus::new("IE 历史", SourceState::Unavailable).is_partial());
    assert!(SourceStatus::new("事件日志", SourceState::AccessDenied).is_partial());
    assert!(SourceStatus::new("浏览器数据库", SourceState::Corrupt).is_partial());
    assert!(SourceStatus::new("WMI", SourceState::Failed).is_partial());
    assert!(SourceStatus::new("安装日志", SourceState::Truncated).is_partial());
}

#[test]
fn describes_truncated_source_as_reaching_the_read_limit() {
    let status = SourceStatus::new("安装日志", SourceState::Truncated);

    assert!(source_status_text(&status).contains("达到读取上限"));
}

#[test]
fn maps_permission_denied_without_losing_error_detail() {
    let error = io::Error::from(io::ErrorKind::PermissionDenied);

    let status = SourceStatus::from_io_error("安装日志", &error);

    assert_eq!(status.state, SourceState::AccessDenied);
    assert!(
        status
            .detail
            .as_deref()
            .is_some_and(|text| !text.is_empty())
    );
}

#[test]
fn report_is_partial_when_any_source_failed() {
    let report = UsbScanReport {
        scanned_at: Local::now(),
        devices: Vec::new(),
        current_removable_drives: Vec::new(),
        deep: UsbDeepReport::default(),
        sources: vec![
            SourceStatus::new("注册表", SourceState::Available),
            SourceStatus::new("事件日志", SourceState::AccessDenied),
        ],
    };

    assert!(report.is_partial());
    assert!(usb_scan_summary(&report).contains("读取失败或未完整读取"));
}
