use chrono::{TimeZone, Utc};
use usb_device_history::presentation::{
    usb_profile_details, usb_profile_row_values, usb_timeline_details, usb_timeline_row_values,
    usb_unmatched_details, usb_unmatched_row_values,
};
use usb_device_history::usb::classify::{DeviceKind, DevicePlacement, ProfileDetails};
use usb_device_history::usb::filter::UsbDeepFilter;
use usb_device_history::usb::model::{
    AssociationConfidence, ConnectionState, EvidenceAction, UsbDeepReport, UsbDeviceProfile,
    UsbEvidenceRecord, UsbTimelineEvent,
};

const SHELL_WARNING: &str =
    "快捷方式修改时间只能证明该快捷方式元数据曾更新，不能单独证明文件已成功打开";

fn sample_report() -> UsbDeepReport {
    let time = Utc.with_ymd_and_hms(2026, 7, 25, 1, 2, 3).unwrap();
    let mut connected = UsbEvidenceRecord::new(
        EvidenceAction::Connected,
        Some(time),
        "DriverFrameworks",
        "event:42",
    )
    .with_device_instance(r"USB\VID_0781&PID_5591\SERIAL-A");
    connected.id = 1;
    connected.vid = Some("0781".to_string());
    connected.pid = Some("5591".to_string());
    connected.serial = Some("SERIAL-A".to_string());
    connected.user_name = Some("Alice".to_string());
    connected.original_time = Some("2026-07-25T01:02:03.000Z".to_string());
    connected.raw_fields = vec![("EventID".to_string(), "42".to_string())];

    let mut shell = UsbEvidenceRecord::new(
        EvidenceAction::ShellAccess,
        Some(time),
        "近期快捷方式",
        r"C:\Users\Alice\Recent\report.lnk",
    );
    shell.id = 2;
    shell.drive_letter = Some("E:".to_string());
    shell.user_name = Some("Alice".to_string());
    shell.raw_fields = vec![(
        "目标路径".to_string(),
        r"E:\Evidence\report.docx".to_string(),
    )];
    shell.warning = Some(SHELL_WARNING.to_string());

    let mut unmatched = UsbEvidenceRecord::new(
        EvidenceAction::Seen,
        None,
        "MountedDevices",
        r"HKLM\SYSTEM\MountedDevices",
    );
    unmatched.id = 3;
    unmatched.storage_id = Some("STORAGE-RAW".to_string());

    UsbDeepReport {
        evidence: vec![connected, shell, unmatched],
        profiles: vec![UsbDeviceProfile {
            id: 0,
            display_name: "测试 U 盘".to_string(),
            category: Some("存储设备".to_string()),
            vendor_name: Some("SanDisk".to_string()),
            vid: Some("0781".to_string()),
            pid: Some("5591".to_string()),
            serial: Some("SERIAL-A".to_string()),
            device_instances: vec![r"USB\VID_0781&PID_5591\SERIAL-A".to_string()],
            container_ids: Vec::new(),
            first_seen: Some(time),
            last_seen: Some(time),
            state: ConnectionState::Connected,
            highest_confidence: AssociationConfidence::Confirmed,
            evidence_ids: vec![1, 2],
            conflict: None,
            details: ProfileDetails {
                kind: DeviceKind::Storage,
                placement: DevicePlacement::External,
                placement_reason: "移除策略：ExpectOrderlyRemoval".to_string(),
                manufacturer: Some("SanDisk Corporation".to_string()),
                driver_provider: Some("Microsoft".to_string()),
                driver_version: Some("6.1.7601.0".to_string()),
                driver_date: Some("2026-07-25".to_string()),
                vid_vendor: Some("SanDisk".to_string()),
                ..ProfileDetails::default()
            },
        }],
        timeline: vec![
            UsbTimelineEvent {
                evidence_id: 1,
                profile_id: Some(0),
                confidence: Some(AssociationConfidence::Confirmed),
                association_reason: "设备实例路径完全一致".to_string(),
                conflict: None,
                paired_evidence_id: None,
                duration_seconds: None,
            },
            UsbTimelineEvent {
                evidence_id: 2,
                profile_id: Some(0),
                confidence: Some(AssociationConfidence::Indirect),
                association_reason: "盘符在本次扫描中唯一指向一个设备档案".to_string(),
                conflict: None,
                paired_evidence_id: None,
                duration_seconds: None,
            },
            UsbTimelineEvent {
                evidence_id: 3,
                profile_id: None,
                confidence: Some(AssociationConfidence::Indirect),
                association_reason: "没有可用于设备归并的强标识".to_string(),
                conflict: None,
                paired_evidence_id: None,
                duration_seconds: None,
            },
        ],
        unmatched_evidence_ids: vec![3],
    }
}

#[test]
fn fixed_rows_expose_required_columns_without_inventing_missing_values() {
    let report = sample_report();
    let profile = usb_profile_row_values(&report.profiles[0]);
    let timeline = usb_timeline_row_values(&report.evidence[0], &report.timeline[0]);
    let unmatched = usb_unmatched_row_values(&report.evidence[2]);

    assert_eq!(profile.len(), 8);
    assert_eq!(profile[0], "测试 U 盘");
    assert_eq!(profile[1], "存储设备");
    assert_eq!(profile[2], "外接设备");
    assert_eq!(profile[3], "0781:5591");
    assert_eq!(profile[4], "SERIAL-A");
    assert_eq!(profile[5], "2026-07-25 09:02:03");
    assert_eq!(profile[6], "已连接");
    assert_eq!(profile[7], "已确认");

    assert_eq!(timeline.len(), 7);
    assert_eq!(timeline[1], "连接");
    assert!(timeline[2].contains("SERIAL-A"));
    assert_eq!(timeline[3], "Alice");
    assert_eq!(timeline[4], "已确认");
    assert_eq!(timeline[5], "DriverFrameworks");
    assert_eq!(timeline[6], "设备实例路径完全一致");

    assert_eq!(unmatched.len(), 6);
    assert_eq!(unmatched[0], "未记录");
    assert_eq!(unmatched[2], "STORAGE-RAW");
    assert_eq!(unmatched[3], "—");
}

#[test]
fn detail_text_keeps_source_confidence_reason_raw_values_and_limits() {
    let report = sample_report();
    let timeline = usb_timeline_details(&report.evidence[0], &report.timeline[0]);
    let profile = usb_profile_details(&report.profiles[0], &report.evidence, &report.timeline);
    let unmatched = usb_unmatched_details(&report.evidence[2], &report.timeline[2]);
    let shell = usb_timeline_details(&report.evidence[1], &report.timeline[1]);

    for detail in [&timeline, &profile, &unmatched] {
        assert!(detail.contains("来源"));
        assert!(detail.contains("可信"));
        assert!(detail.contains("系统现有痕迹不代表完整插拔流水"));
    }
    assert!(timeline.contains("event:42"));
    assert!(timeline.contains("原始时间：2026-07-25T01:02:03.000Z"));
    assert!(timeline.contains("EventID：42"));
    assert!(timeline.contains("设备实例路径完全一致"));
    assert!(profile.contains("DriverFrameworks"));
    assert!(profile.contains("原始时间：2026-07-25T01:02:03.000Z"));
    assert!(profile.contains("档案归并依据：设备实例路径完全一致"));
    assert!(profile.contains("设备类型：存储设备"));
    assert!(profile.contains("设备位置：外接设备"));
    assert!(profile.contains("设备制造商：SanDisk Corporation"));
    assert!(profile.contains("驱动提供商：Microsoft"));
    assert!(profile.contains("VID 注册厂商：SanDisk"));
    assert!(profile.contains("芯片/控制器厂商：—"));
    assert!(unmatched.contains("没有可用于设备归并的强标识"));
    assert!(shell.contains(r"E:\Evidence\report.docx"));
    assert!(shell.contains(SHELL_WARNING));
}

#[test]
fn filter_combines_query_date_action_and_minimum_confidence() {
    let report = sample_report();
    let filter = UsbDeepFilter::parse(
        "serial-a",
        "2026-07-25",
        "2026-07-25",
        Some(EvidenceAction::Connected),
        Some(AssociationConfidence::High),
    )
    .unwrap();

    assert!(filter.matches_timeline(&report.evidence[0], &report.timeline[0]));
    assert!(!filter.matches_timeline(&report.evidence[1], &report.timeline[1]));
    assert_eq!(filter.timeline_indices(&report), vec![0]);
}

#[test]
fn confidence_threshold_orders_indirect_high_and_confirmed() {
    let report = sample_report();
    let mut high = report.timeline[0].clone();
    high.confidence = Some(AssociationConfidence::High);
    let threshold =
        UsbDeepFilter::parse("", "", "", None, Some(AssociationConfidence::High)).unwrap();

    assert!(threshold.matches_timeline(&report.evidence[0], &report.timeline[0]));
    assert!(threshold.matches_timeline(&report.evidence[0], &high));
    assert!(!threshold.matches_timeline(&report.evidence[1], &report.timeline[1]));
}

#[test]
fn date_bounds_are_inclusive_and_missing_time_is_excluded() {
    let report = sample_report();
    let exact_day = UsbDeepFilter::parse("", "2026-07-25", "2026-07-25", None, None).unwrap();

    assert!(exact_day.matches_timeline(&report.evidence[0], &report.timeline[0]));
    assert!(!exact_day.matches_unmatched(&report.evidence[2], &report.timeline[2]));
}

#[test]
fn profile_query_includes_evidence_sources_and_index_filters_do_not_copy_reports() {
    let report = sample_report();
    let source = UsbDeepFilter::parse("driverframeworks", "", "", None, None).unwrap();
    let missing = UsbDeepFilter::parse("does-not-exist", "", "", None, None).unwrap();

    assert!(source.matches_profile(&report.profiles[0], &report.evidence));
    assert_eq!(source.profile_indices(&report), vec![0]);
    assert!(missing.profile_indices(&report).is_empty());
    assert!(missing.timeline_indices(&report).is_empty());
    assert!(missing.unmatched_indices(&report).is_empty());
}

#[test]
fn unmatched_filter_searches_locator_and_reason() {
    let report = sample_report();
    let locator = UsbDeepFilter::parse("mounteddevices", "", "", None, None).unwrap();
    let reason = UsbDeepFilter::parse("强标识", "", "", None, None).unwrap();

    assert_eq!(locator.unmatched_indices(&report), vec![2]);
    assert_eq!(reason.unmatched_indices(&report), vec![2]);
}

#[test]
fn missing_profile_fields_use_existing_placeholders() {
    let profile = UsbDeviceProfile {
        id: 0,
        display_name: String::new(),
        category: None,
        vendor_name: None,
        vid: None,
        pid: None,
        serial: None,
        device_instances: Vec::new(),
        container_ids: Vec::new(),
        first_seen: None,
        last_seen: None,
        state: ConnectionState::Unknown,
        highest_confidence: AssociationConfidence::Indirect,
        evidence_ids: Vec::new(),
        conflict: None,
        details: Default::default(),
    };

    assert_eq!(
        usb_profile_row_values(&profile),
        [
            "—",
            "其他设备",
            "无法确认",
            "—",
            "—",
            "未记录",
            "未知",
            "间接证据"
        ]
    );
    assert!(usb_profile_details(&profile, &[], &[]).contains("档案归并依据：未记录"));
}

#[test]
fn blank_or_one_sided_vid_pid_never_produces_partial_identifiers() {
    let report = sample_report();
    for (vid, pid) in [
        (Some("   ".to_string()), Some("5591".to_string())),
        (Some("0781".to_string()), Some(String::new())),
        (None, Some("5591".to_string())),
    ] {
        let mut profile = report.profiles[0].clone();
        profile.vid = vid;
        profile.pid = pid;

        assert_eq!(usb_profile_row_values(&profile)[3], "—");
        assert!(
            usb_profile_details(&profile, &report.evidence, &report.timeline)
                .contains("VID:PID：—")
        );
    }
}

#[test]
fn profile_action_and_date_must_match_the_same_evidence() {
    let mut report = sample_report();
    let outside = Utc.with_ymd_and_hms(2026, 7, 24, 1, 2, 3).unwrap();
    let inside = Utc.with_ymd_and_hms(2026, 7, 25, 1, 2, 3).unwrap();
    let mut connected_outside =
        UsbEvidenceRecord::new(EvidenceAction::Connected, Some(outside), "source-a", "a");
    connected_outside.id = 1;
    let mut seen_inside =
        UsbEvidenceRecord::new(EvidenceAction::Seen, Some(inside), "source-b", "b");
    seen_inside.id = 2;
    report.evidence = vec![connected_outside, seen_inside];
    report.profiles[0].evidence_ids = vec![1, 2];
    let filter = UsbDeepFilter::parse(
        "",
        "2026-07-25",
        "2026-07-25",
        Some(EvidenceAction::Connected),
        None,
    )
    .unwrap();

    assert!(!filter.matches_profile(&report.profiles[0], &report.evidence));

    report.evidence[0].time = Some(inside);
    assert!(filter.matches_profile(&report.profiles[0], &report.evidence));
}

#[test]
fn evidence_query_must_share_the_record_that_matches_action_and_date() {
    let mut report = sample_report();
    let inside = Utc.with_ymd_and_hms(2026, 7, 25, 1, 2, 3).unwrap();
    let mut connected =
        UsbEvidenceRecord::new(EvidenceAction::Connected, Some(inside), "source-a", "a");
    connected.id = 1;
    let mut named_source =
        UsbEvidenceRecord::new(EvidenceAction::Seen, Some(inside), "source-b", "b");
    named_source.id = 2;
    report.evidence = vec![connected, named_source];
    report.profiles[0].evidence_ids = vec![1, 2];
    let source_filter = UsbDeepFilter::parse(
        "source-b",
        "2026-07-25",
        "2026-07-25",
        Some(EvidenceAction::Connected),
        None,
    )
    .unwrap();
    let profile_filter = UsbDeepFilter::parse(
        "测试 U 盘",
        "2026-07-25",
        "2026-07-25",
        Some(EvidenceAction::Connected),
        None,
    )
    .unwrap();

    assert!(!source_filter.matches_profile(&report.profiles[0], &report.evidence));
    assert!(profile_filter.matches_profile(&report.profiles[0], &report.evidence));
}

#[test]
fn profile_lookup_skips_invalid_and_out_of_position_evidence_ids() {
    let mut report = sample_report();
    report.evidence = (1..=256)
        .map(|id| {
            let mut record = UsbEvidenceRecord::new(
                EvidenceAction::Seen,
                None,
                format!("source-{id}"),
                format!("locator-{id}"),
            );
            record.id = id;
            record
        })
        .collect();
    report.evidence[0].id = 256;
    report.evidence[0].source_name = "不应串入的来源".to_string();
    report.evidence[255].id = 1;
    report.profiles[0].evidence_ids = vec![2, 256, 0, u64::MAX];

    let owned = UsbDeepFilter::parse("source-2", "", "", None, None).unwrap();
    let misplaced = UsbDeepFilter::parse("不应串入的来源", "", "", None, None).unwrap();
    let details = usb_profile_details(&report.profiles[0], &report.evidence, &report.timeline);

    assert!(owned.matches_profile(&report.profiles[0], &report.evidence));
    assert!(!misplaced.matches_profile(&report.profiles[0], &report.evidence));
    assert!(details.contains("source-2"));
    assert!(!details.contains("不应串入的来源"));
}
