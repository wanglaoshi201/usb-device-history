use chrono::{TimeZone, Utc};
use usb_device_history::app::{SourceState, SourceStatus, UsbScanReport};
use usb_device_history::device::{DeviceCategory, UsbDevice};
use usb_device_history::presentation::{source_status_text, usb_row_values, usb_scan_summary};
use usb_device_history::usb::model::UsbDeepReport;

fn sample_device() -> UsbDevice {
    UsbDevice {
        vendor_product: "VID_1234&PID_ABCD".to_string(),
        serial_number: "SERIAL-001".to_string(),
        friendly_name: Some("测试 U 盘".to_string()),
        device_desc: None,
        vid: Some("1234".to_string()),
        pid: Some("ABCD".to_string()),
        vendor_name: Some("示例厂商".to_string()),
        install_time: Some(Utc.with_ymd_and_hms(2024, 6, 1, 2, 3, 4).unwrap()),
        install_time_source: Some("setupapi.dev.log"),
        drive_letter: None,
        device_category: DeviceCategory::Storage,
        container_id: None,
        parent_id: None,
        class_guid: None,
    }
}

#[test]
fn formats_usb_row_for_the_native_list() {
    let row = usb_row_values(&sample_device());

    assert_eq!(row[0], "存储设备");
    assert_eq!(row[1], "测试 U 盘");
    assert_eq!(row[2], "1234:ABCD");
    assert_eq!(row[3], "SERIAL-001");
    assert_eq!(row[4], "示例厂商");
    assert!(row[5].starts_with("2024-06-01 "));
    assert_eq!(row[6], "setupapi.dev.log");
}

#[test]
fn explains_partial_sources_without_hiding_the_error() {
    let status = SourceStatus {
        name: "USB 事件日志",
        state: SourceState::AccessDenied,
        detail: Some("拒绝访问".to_string()),
    };

    assert_eq!(
        source_status_text(&status),
        "USB 事件日志：权限不足（拒绝访问）"
    );
}

#[test]
fn distinguishes_partially_read_registry_nodes_from_total_permission_denial() {
    let status = SourceStatus {
        name: "USB DeviceClasses",
        state: SourceState::AccessDenied,
        detail: Some(
            "检查 7305 个候选，已保留 248 条；部分节点失败（277 处：读取失败 0，权限不足 277）"
                .to_string(),
        ),
    };

    assert!(source_status_text(&status).starts_with("USB DeviceClasses：部分节点权限不足"));
}

#[test]
fn distinguishes_partially_parsed_events_from_total_read_failure() {
    let status = SourceStatus {
        name: "Kernel-PnP Configuration 400 USB 事件",
        state: SourceState::Failed,
        detail: Some("候选：360；保留：108；拒绝：32；截断：否；错误：数据无效".to_string()),
    };

    assert!(
        source_status_text(&status)
            .starts_with("Kernel-PnP Configuration 400 USB 事件：部分记录解析失败")
    );
}

#[test]
fn keeps_total_event_channel_failure_as_read_failure() {
    let status = SourceStatus {
        name: "USB 事件日志",
        state: SourceState::Failed,
        detail: Some("通道无法打开".to_string()),
    };

    assert_eq!(
        source_status_text(&status),
        "USB 事件日志：读取失败（通道无法打开）"
    );
}

#[test]
fn zero_retained_registry_records_are_not_partial_success() {
    let status = SourceStatus {
        name: "USB DeviceClasses",
        state: SourceState::AccessDenied,
        detail: Some("已保留 0 条；部分节点失败（权限不足 277）".to_string()),
    };

    assert!(source_status_text(&status).starts_with("USB DeviceClasses：权限不足"));
}

#[test]
fn zero_retained_events_are_not_partial_success() {
    let status = SourceStatus {
        name: "Kernel-PnP Configuration 400 USB 事件",
        state: SourceState::Failed,
        detail: Some("保留：0；拒绝：32".to_string()),
    };

    assert!(
        source_status_text(&status).starts_with("Kernel-PnP Configuration 400 USB 事件：读取失败")
    );
}

#[test]
fn zero_rejected_events_are_not_partial_failure() {
    let status = SourceStatus {
        name: "Kernel-PnP Configuration 400 USB 事件",
        state: SourceState::Failed,
        detail: Some("保留：108；拒绝：0".to_string()),
    };

    assert!(
        source_status_text(&status).starts_with("Kernel-PnP Configuration 400 USB 事件：读取失败")
    );
}

#[test]
fn summarizes_scan_counts_and_partial_state() {
    let report = UsbScanReport {
        scanned_at: chrono::Local::now(),
        devices: vec![sample_device()],
        current_removable_drives: vec![(
            "E:".to_string(),
            Some("U盘".to_string()),
            Some("FAT32".to_string()),
        )],
        deep: UsbDeepReport::default(),
        sources: vec![SourceStatus::new("USB 注册表", SourceState::AccessDenied)],
    };

    let summary = usb_scan_summary(&report);
    assert!(summary.contains("当前已读取 1 个 USB 设备"));
    assert!(summary.contains("当前可移动盘 1 个"));
    assert!(summary.contains("无法确认完整总数"));
}
