use chrono::{TimeZone, Utc};
use usb_device_history::usb::model::{
    AssociationConfidence, ConnectionState, EvidenceAction, UsbDeepReport, UsbDeviceProfile,
    UsbEvidenceRecord, UsbTimelineEvent,
};

#[test]
fn evidence_preserves_action_source_and_original_time() {
    let time = Utc.with_ymd_and_hms(2026, 7, 25, 1, 2, 3).unwrap();
    let evidence = UsbEvidenceRecord::new(
        EvidenceAction::Installed,
        Some(time),
        "SetupAPI",
        r"C:\Windows\INF\setupapi.dev.log",
    )
    .with_device_instance(r"USB\VID_0781&PID_5591\SERIAL-A")
    .with_original_time("2026/07/25 09:02:03");

    assert_eq!(evidence.time, Some(time));
    assert_eq!(
        evidence.original_time.as_deref(),
        Some("2026/07/25 09:02:03")
    );
    assert_eq!(evidence.action, EvidenceAction::Installed);
    assert_eq!(
        evidence.device_instance.as_deref(),
        Some(r"USB\VID_0781&PID_5591\SERIAL-A")
    );
    assert_eq!(evidence.source_name, "SetupAPI");
    assert_eq!(evidence.source_locator, r"C:\Windows\INF\setupapi.dev.log");
    assert_eq!(AssociationConfidence::Indirect.as_str(), "间接证据");
}

#[test]
fn profile_and_timeline_use_optional_association_types() {
    let mut evidence = UsbEvidenceRecord::new(EvidenceAction::Connected, None, "事件日志", "42");
    assert_eq!(evidence.id, 0);
    evidence.id = 1;

    let profile = UsbDeviceProfile {
        id: 7,
        display_name: "测试 U 盘".to_string(),
        category: Some("可移动存储".to_string()),
        vendor_name: None,
        vid: Some("0781".to_string()),
        pid: Some("5591".to_string()),
        serial: Some("SERIAL-A".to_string()),
        device_instances: Vec::new(),
        container_ids: Vec::new(),
        first_seen: None,
        last_seen: None,
        state: ConnectionState::Connected,
        highest_confidence: AssociationConfidence::Confirmed,
        evidence_ids: vec![evidence.id],
        conflict: None,
        details: Default::default(),
    };
    let timeline = UsbTimelineEvent {
        evidence_id: evidence.id,
        profile_id: Some(profile.id),
        confidence: Some(AssociationConfidence::Confirmed),
        association_reason: "设备实例精确匹配".to_string(),
        conflict: None,
        paired_evidence_id: None,
        duration_seconds: None,
    };
    let report = UsbDeepReport {
        evidence: vec![evidence],
        profiles: vec![profile],
        timeline: vec![timeline],
        unmatched_evidence_ids: Vec::new(),
    };

    assert_eq!(report.profiles[0].id, 7usize);
    assert_eq!(report.profiles[0].category.as_deref(), Some("可移动存储"));
    assert_eq!(report.profiles[0].evidence_ids, vec![report.evidence[0].id]);
    assert_eq!(report.timeline[0].evidence_id, report.evidence[0].id);
    assert_eq!(report.timeline[0].profile_id, Some(report.profiles[0].id));
    assert_eq!(
        report.timeline[0].confidence,
        Some(AssociationConfidence::Confirmed)
    );
    let empty_report = UsbDeepReport::default();
    assert!(empty_report.evidence.is_empty());
    assert!(empty_report.profiles.is_empty());
    assert!(empty_report.timeline.is_empty());
    assert!(empty_report.unmatched_evidence_ids.is_empty());
}
