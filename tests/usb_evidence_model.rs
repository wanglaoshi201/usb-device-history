use chrono::{TimeZone, Utc};
use usb_device_history::usb::model::{
    AssociationConfidence, EvidenceAction, UsbDeviceProfile, UsbEvidenceRecord, UsbTimelineEvent,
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
    assert_eq!(evidence.original_time.as_deref(), Some("2026/07/25 09:02:03"));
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
    let profile_id: fn(&UsbDeviceProfile) -> usize = |profile| profile.id;
    let category: fn(&UsbDeviceProfile) -> Option<String> = |profile| profile.category.clone();
    let timeline_profile_id: fn(&UsbTimelineEvent) -> Option<usize> = |event| event.profile_id;
    let confidence: fn(&UsbTimelineEvent) -> Option<AssociationConfidence> = |event| event.confidence;

    let _ = (profile_id, category, timeline_profile_id, confidence);
}
