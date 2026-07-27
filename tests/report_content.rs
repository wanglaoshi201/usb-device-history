use chrono::{Local, TimeZone, Utc};
use usb_device_history::ScanReport;
use usb_device_history::app::{SourceState, SourceStatus, UsbScanReport};
use usb_device_history::bluetooth::{BluetoothDevice, BluetoothDeviceKind, BluetoothScanReport};
use usb_device_history::browser::{
    BrowserRecordState, BrowserScanReport, BrowserVisit, CacheEvidence, VisitOutcome,
};
use usb_device_history::mobile::{MobileHistoryEntry, MobileKind, MobileProfile, MobileScanReport};
use usb_device_history::network::{
    NetworkAction, NetworkEvent, NetworkKind, NetworkScanReport, WLAN_CHANNEL,
};
use usb_device_history::report::{ReportLineKind, build_report_lines, wrap_report_text};
use usb_device_history::system_info::{SystemInfoItem, SystemInfoReport, SystemTimeline};
use usb_device_history::usb::model::{
    AssociationConfidence, ConnectionState, EvidenceAction, UsbDeepReport, UsbDeviceProfile,
};
use usb_device_history::windows_update::{
    QuickFixEntry, UpdateOperation, UpdateResult, WindowsUpdateEntry, WindowsUpdateReport,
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
            timeline: SystemTimeline {
                install_time: Some(time.fixed_offset()),
                last_boot_time: Some(time.fixed_offset()),
                scanned_at: Some(time.with_timezone(&Local)),
                uptime_seconds: Some(3_661),
            },
        },
        updates: WindowsUpdateReport {
            history: vec![WindowsUpdateEntry {
                time: Some(time.with_timezone(&Local)),
                title: "安全更新".to_string(),
                operation: UpdateOperation::Installation,
                result: UpdateResult::Succeeded,
                update_id: Some("UPDATE-ID".to_string()),
                support_url: None,
            }],
            quick_fixes: vec![QuickFixEntry {
                hot_fix_id: "KB123456".to_string(),
                description: "Security Update".to_string(),
                installed_by: "SYSTEM".to_string(),
                installed_on: "2026-07-26".to_string(),
            }],
            sources: vec![source()],
            history_truncated: false,
        },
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
        mobile: MobileScanReport {
            profiles: vec![MobileProfile {
                usb_profile_id: 0,
                kind: MobileKind::Android,
                display_name: "测试手机".to_string(),
                manufacturer: Some("Example".to_string()),
                model: Some("Phone".to_string()),
                serial: Some("PHONE-SERIAL".to_string()),
                vid: Some("18D1".to_string()),
                pid: Some("4EE7".to_string()),
                state: ConnectionState::Present,
                first_seen: Some(time),
                last_seen: Some(time),
                evidence_ids: vec![1],
            }],
            history: vec![MobileHistoryEntry {
                usb_profile_id: 0,
                evidence_id: 1,
                time: Some(time),
                action: EvidenceAction::Seen,
                source: "WPD".to_string(),
            }],
            sources: vec![source()],
        },
        bluetooth: BluetoothScanReport {
            devices: vec![BluetoothDevice {
                address: "00:11:22:33:44:55".to_string(),
                name: "测试蓝牙设备".to_string(),
                kind: BluetoothDeviceKind::Phone,
                class_of_device: 0x0200,
                connected: false,
                remembered: true,
                authenticated: true,
                last_seen: Some(time.with_timezone(&Local)),
                last_used: Some(time.with_timezone(&Local)),
                radio_name: Some("Bluetooth Radio".to_string()),
                source: "BTHPORT".to_string(),
            }],
            sources: vec![source()],
        },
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
        "系统时间线",
        "Windows Update 历史",
        "QFE 补丁",
        "USB 设备档案",
        "USB 证据时间线",
        "手机设备",
        "手机历史证据",
        "蓝牙设备",
        "蓝牙历史证据",
        "网络记录",
        "浏览器记录",
        "数据源状态",
    ] {
        assert!(texts.contains(&heading), "缺少报告章节：{heading}");
    }
    assert!(texts.iter().any(|line| line.contains("当前在线")));
    assert!(
        texts
            .iter()
            .any(|line| line.contains("访问结果") && line.contains("无法确认"))
    );
    assert!(texts.iter().any(|line| line.contains("VID 注册厂商")));
    assert!(texts.iter().any(|line| line.contains("芯片/控制器厂商：—")));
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
