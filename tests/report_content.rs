use chrono::{Local, TimeZone, Utc};
use usb_device_history::ScanReport;
use usb_device_history::app::{SourceState, SourceStatus, UsbScanReport};
use usb_device_history::browser::{
    BrowserRecordState, BrowserScanReport, BrowserVisit, CacheEvidence, VisitOutcome,
};
use usb_device_history::network::{
    NetworkAction, NetworkEvent, NetworkKind, NetworkScanReport, WLAN_CHANNEL,
};
use usb_device_history::report::{ReportLineKind, build_report_lines, wrap_report_text};
use usb_device_history::system_info::{SystemInfoItem, SystemInfoReport};
use usb_device_history::usb::model::{
    AssociationConfidence, ConnectionState, UsbDeepReport, UsbDeviceProfile,
};

fn sample_scan() -> ScanReport {
    let time = Utc.with_ymd_and_hms(2026, 7, 26, 8, 9, 10).unwrap();
    let source = || SourceStatus::new("测试数据源", SourceState::Available);
    ScanReport {
        scanned_at: time.with_timezone(&Local),
        system: SystemInfoReport {
            items: vec![SystemInfoItem::new(
                "操作系统",
                "名称",
                Some("Windows 7".to_string()),
            )],
            sources: vec![source()],
            timeline: Default::default(),
        },
        updates: Default::default(),
        usb: UsbScanReport {
            scanned_at: time.with_timezone(&Local),
            devices: Vec::new(),
            current_removable_drives: vec![(
                "E:".to_string(),
                Some("TEST".to_string()),
                Some("可移动磁盘".to_string()),
            )],
            deep: UsbDeepReport {
                profiles: vec![UsbDeviceProfile {
                    id: 0,
                    display_name: "测试 U 盘".to_string(),
                    category: Some("存储设备".to_string()),
                    vendor_name: None,
                    vid: Some("0781".to_string()),
                    pid: Some("5591".to_string()),
                    serial: None,
                    device_instances: vec![r"USB\VID_0781&PID_5591\TEST".to_string()],
                    container_ids: Vec::new(),
                    first_seen: None,
                    last_seen: None,
                    state: ConnectionState::Present,
                    highest_confidence: AssociationConfidence::Confirmed,
                    evidence_ids: Vec::new(),
                    conflict: None,
                    details: Default::default(),
                }],
                ..UsbDeepReport::default()
            },
            sources: vec![source()],
        },
        mobile: Default::default(),
        bluetooth: Default::default(),
        network: NetworkScanReport {
            events: vec![NetworkEvent {
                time,
                kind: NetworkKind::Wireless,
                action: NetworkAction::Connected,
                network_name: Some("Office Wi-Fi".to_string()),
                adapter_name: Some("Intel Wi-Fi".to_string()),
                interface_guid: None,
                reason: None,
                reason_code: None,
                channel: WLAN_CHANNEL,
                event_id: 8001,
            }],
            sources: vec![source()],
        },
        browser: BrowserScanReport {
            visits: vec![BrowserVisit {
                time,
                browser: "Internet Explorer",
                profile: "当前用户".to_string(),
                title: None,
                domain: Some("example.com".to_string()),
                url: "https://example.com/test".to_string(),
                record_state: BrowserRecordState::HistoryRecorded,
                cache_evidence: CacheEvidence::Unknown,
                outcome: VisitOutcome::Unknown,
                source_path: None,
            }],
            sources: vec![source()],
        },
    }
}

#[test]
fn complete_report_contains_every_required_section_and_evidence_boundary() {
    let lines = build_report_lines(&sample_scan());
    let texts = lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>();

    for heading in [
        "计算机信息",
        "USB 设备档案",
        "USB 证据时间线",
        "网络记录",
        "浏览器记录",
        "数据源状态",
    ] {
        assert!(texts.contains(&heading), "缺少报告章节：{heading}");
    }
    assert!(texts.iter().any(|line| line.contains("当前在线")));
    assert!(
        lines.iter().any(|line| {
            line.kind == ReportLineKind::Warning && line.text.contains("不能证明网页已成功加载")
        }),
        "缺少浏览器证据边界"
    );
}

#[test]
fn long_report_text_wraps_without_losing_characters() {
    let text = format!("https://example.com/{}", "a".repeat(90));
    let wrapped = wrap_report_text(&text, 24);

    assert!(wrapped.iter().all(|line| line.chars().count() <= 24));
    assert_eq!(wrapped.concat(), text);
}
