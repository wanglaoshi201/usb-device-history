use chrono::{TimeZone, Utc};
use usb_device_history::app::{SourceState, SourceStatus};
use usb_device_history::network::{
    NetworkAction, NetworkEvent, NetworkKind, NetworkScanReport, WLAN_CHANNEL,
};
use usb_device_history::presentation::{network_row_values, network_scan_summary};

fn sample_event() -> NetworkEvent {
    NetworkEvent {
        time: Utc.with_ymd_and_hms(2026, 7, 24, 10, 58, 22).unwrap(),
        kind: NetworkKind::Wireless,
        action: NetworkAction::Failed,
        network_name: Some("办公室 Wi-Fi".to_string()),
        adapter_name: Some("Intel Wi-Fi".to_string()),
        interface_guid: Some("{wifi-guid}".to_string()),
        reason: Some("无可见接入点".to_string()),
        reason_code: Some("229396".to_string()),
        channel: WLAN_CHANNEL,
        event_id: 8002,
    }
}

#[test]
fn formats_network_timeline_row() {
    let row = network_row_values(&sample_event());

    assert!(row[0].starts_with("2026-07-24 "));
    assert_eq!(row[1], "无线");
    assert_eq!(row[2], "连接失败");
    assert_eq!(row[3], "办公室 Wi-Fi");
    assert_eq!(row[4], "Intel Wi-Fi");
    assert_eq!(row[5], "无可见接入点（代码 229396）");
    assert_eq!(row[6], "WLAN-AutoConfig / 8002 / {wifi-guid}");
}

#[test]
fn summarizes_network_counts_and_partial_state() {
    let report = NetworkScanReport {
        events: vec![sample_event()],
        sources: vec![SourceStatus::new(
            "WLAN-AutoConfig 日志",
            SourceState::AccessDenied,
        )],
    };

    let summary = network_scan_summary(&report);
    assert!(summary.contains("无线 1 条"));
    assert!(summary.contains("当前已读取 1 条"));
    assert!(summary.contains("无法确认完整总数"));
}
