use chrono::{TimeZone, Utc};
use usb_device_history::usb::correlate::correlate_evidence;
use usb_device_history::usb::model::{
    AssociationConfidence, ConnectionState, EvidenceAction, UsbEvidenceRecord,
};

fn at(hour: u32) -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 7, 25, hour, 0, 0).unwrap()
}

fn evidence(action: EvidenceAction, hour: Option<u32>, record_id: &str) -> UsbEvidenceRecord {
    let mut record = UsbEvidenceRecord::new(
        action,
        hour.map(at),
        "测试来源",
        format!("source-{record_id}"),
    );
    record.source_record_id = Some(record_id.to_string());
    record
}

fn exact(
    action: EvidenceAction,
    hour: Option<u32>,
    record_id: &str,
    vid: &str,
    pid: &str,
    serial: &str,
) -> UsbEvidenceRecord {
    let mut record = evidence(action, hour, record_id);
    record.vid = Some(vid.to_string());
    record.pid = Some(pid.to_string());
    record.serial = Some(serial.to_string());
    record
}

#[test]
fn keeps_different_valid_serials_as_separate_profiles() {
    let report = correlate_evidence(vec![
        exact(
            EvidenceAction::Seen,
            Some(1),
            "a",
            "0781",
            "5591",
            "SERIAL-A",
        ),
        exact(
            EvidenceAction::Seen,
            Some(2),
            "b",
            "0781",
            "5591",
            "SERIAL-B",
        ),
    ]);

    assert_eq!(report.profiles.len(), 2);
}

#[test]
fn leaves_drive_only_shell_access_unmatched_and_indirect() {
    let mut shell = evidence(EvidenceAction::ShellAccess, Some(1), "shell");
    shell.drive_letter = Some(" e: ".to_string());

    let report = correlate_evidence(vec![shell]);

    assert!(report.profiles.is_empty());
    assert_eq!(report.unmatched_evidence_ids, vec![1]);
    assert_eq!(
        report.timeline[0].confidence,
        Some(AssociationConfidence::Indirect)
    );
}

#[test]
fn merges_inventory_and_connection_by_device_instance() {
    let mut inventory = exact(
        EvidenceAction::Seen,
        Some(1),
        "inventory",
        "0781",
        "5591",
        "SERIAL-A",
    );
    inventory.device_instance = Some(r"usb\vid_0781&pid_5591\serial-a".to_string());
    let mut connected = evidence(EvidenceAction::Connected, Some(2), "connected");
    connected.device_instance = Some(r" USB\VID_0781&PID_5591\SERIAL-A ".to_string());

    let report = correlate_evidence(vec![connected, inventory]);

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 2);
    assert_eq!(
        report.profiles[0].highest_confidence,
        AssociationConfidence::Confirmed
    );
}

#[test]
fn does_not_merge_same_serial_across_different_vid() {
    let report = correlate_evidence(vec![
        exact(EvidenceAction::Seen, Some(1), "a", "0781", "5591", "SERIAL"),
        exact(EvidenceAction::Seen, Some(2), "b", "0951", "5591", "SERIAL"),
    ]);

    assert_eq!(report.profiles.len(), 2);
}

#[test]
fn shared_instance_does_not_merge_different_valid_serials() {
    let mut first = exact(
        EvidenceAction::Seen,
        Some(1),
        "first",
        "0781",
        "5591",
        "SERIAL-A",
    );
    first.device_instance = Some("SHARED-INSTANCE".to_string());
    let mut second = exact(
        EvidenceAction::Seen,
        Some(2),
        "second",
        "0781",
        "5591",
        "SERIAL-B",
    );
    second.device_instance = Some("SHARED-INSTANCE".to_string());

    let report = correlate_evidence(vec![second, first]);

    assert_eq!(report.profiles.len(), 2);
    assert!(
        report
            .profiles
            .iter()
            .all(|profile| profile.conflict.is_some())
    );
    assert_eq!(report.timeline[1].profile_id, Some(1));
    assert!(report.timeline[1].conflict.is_some());
}

#[test]
fn shared_container_does_not_merge_same_serial_across_different_vid() {
    let mut first = exact(
        EvidenceAction::Seen,
        Some(1),
        "first",
        "0781",
        "5591",
        "SERIAL",
    );
    first.container_id = Some("SHARED-CONTAINER".to_string());
    let mut second = exact(
        EvidenceAction::Seen,
        Some(2),
        "second",
        "0951",
        "5591",
        "SERIAL",
    );
    second.container_id = Some("SHARED-CONTAINER".to_string());

    let report = correlate_evidence(vec![second, first]);

    assert_eq!(report.profiles.len(), 2);
    assert!(
        report
            .profiles
            .iter()
            .all(|profile| profile.conflict.is_some())
    );
    assert_eq!(report.timeline[1].profile_id, Some(1));
    assert!(report.timeline[1].conflict.is_some());
}

#[test]
fn rejects_placeholder_serial_without_other_strong_identifier() {
    let report = correlate_evidence(vec![exact(
        EvidenceAction::Seen,
        Some(1),
        "placeholder",
        "0781",
        "5591",
        "000000000000",
    )]);

    assert!(report.profiles.is_empty());
    assert_eq!(report.unmatched_evidence_ids, vec![1]);
}

#[test]
fn exactly_deduplicates_identical_evidence_before_numbering() {
    let record = exact(
        EvidenceAction::Seen,
        Some(1),
        "duplicate",
        "0781",
        "5591",
        "SERIAL-A",
    );

    let report = correlate_evidence(vec![record.clone(), record]);

    assert_eq!(report.evidence.len(), 1);
    assert_eq!(report.evidence[0].id, 1);
}

#[test]
fn does_not_pair_disconnect_before_connect() {
    let mut disconnected = evidence(EvidenceAction::Disconnected, Some(1), "disconnected");
    disconnected.device_instance = Some("INSTANCE-A".to_string());
    let mut connected = evidence(EvidenceAction::Connected, Some(2), "connected");
    connected.device_instance = Some("INSTANCE-A".to_string());

    let report = correlate_evidence(vec![connected, disconnected]);
    let disconnected = report
        .timeline
        .iter()
        .find(|event| event.evidence_id == 1)
        .unwrap();

    assert_eq!(disconnected.paired_evidence_id, None);
    assert_eq!(disconnected.duration_seconds, None);
}

#[test]
fn pairs_later_disconnect_with_connected_for_same_profile() {
    let mut connected = evidence(EvidenceAction::Connected, Some(1), "connected");
    connected.device_instance = Some("INSTANCE-A".to_string());
    let mut disconnected = evidence(EvidenceAction::Disconnected, Some(2), "disconnected");
    disconnected.device_instance = Some("INSTANCE-A".to_string());

    let report = correlate_evidence(vec![disconnected, connected]);
    let disconnected = report
        .timeline
        .iter()
        .find(|event| event.evidence_id == 2)
        .unwrap();

    assert_eq!(disconnected.paired_evidence_id, Some(1));
    assert_eq!(disconnected.duration_seconds, Some(3600));
}

#[test]
fn high_confidence_exact_identity_does_not_create_a_confirmed_session() {
    let connected = exact(
        EvidenceAction::Connected,
        Some(1),
        "connected",
        "0781",
        "5591",
        "SERIAL-A",
    );
    let disconnected = exact(
        EvidenceAction::Disconnected,
        Some(2),
        "disconnected",
        "0781",
        "5591",
        "SERIAL-A",
    );

    let report = correlate_evidence(vec![disconnected, connected]);

    assert!(
        report
            .timeline
            .iter()
            .all(|event| event.paired_evidence_id.is_none() && event.duration_seconds.is_none())
    );
}

#[test]
fn indirect_events_do_not_replace_or_close_a_confirmed_connection() {
    let mut confirmed_connected = evidence(EvidenceAction::Connected, Some(1), "confirmed-connect");
    confirmed_connected.device_instance = Some("INSTANCE-A".to_string());
    confirmed_connected.drive_letter = Some("E:".to_string());
    let mut indirect_connected = evidence(EvidenceAction::Connected, Some(2), "indirect-connect");
    indirect_connected.drive_letter = Some("E:".to_string());
    let mut indirect_disconnected =
        evidence(EvidenceAction::Disconnected, Some(3), "indirect-disconnect");
    indirect_disconnected.drive_letter = Some("E:".to_string());
    let mut confirmed_disconnected = evidence(
        EvidenceAction::Disconnected,
        Some(4),
        "confirmed-disconnect",
    );
    confirmed_disconnected.device_instance = Some("INSTANCE-A".to_string());

    let report = correlate_evidence(vec![
        confirmed_disconnected,
        indirect_disconnected,
        indirect_connected,
        confirmed_connected,
    ]);
    let indirect_disconnected = report
        .timeline
        .iter()
        .find(|event| event.evidence_id == 3)
        .unwrap();
    let confirmed_disconnected = report
        .timeline
        .iter()
        .find(|event| event.evidence_id == 4)
        .unwrap();

    assert_eq!(indirect_disconnected.paired_evidence_id, None);
    assert_eq!(indirect_disconnected.duration_seconds, None);
    assert_eq!(confirmed_disconnected.paired_evidence_id, Some(1));
    assert_eq!(confirmed_disconnected.duration_seconds, Some(3 * 3600));
}

#[test]
fn does_not_pair_connected_and_disconnected_at_same_time() {
    let mut connected = evidence(EvidenceAction::Connected, Some(1), "connected");
    connected.device_instance = Some("INSTANCE-A".to_string());
    let mut disconnected = evidence(EvidenceAction::Disconnected, Some(1), "disconnected");
    disconnected.device_instance = Some("INSTANCE-A".to_string());

    let report = correlate_evidence(vec![disconnected, connected]);
    let disconnected = report
        .timeline
        .iter()
        .find(|event| event.evidence_id == 2)
        .unwrap();

    assert_eq!(disconnected.paired_evidence_id, None);
    assert_eq!(disconnected.duration_seconds, None);
}

#[test]
fn indirectly_associates_drive_only_evidence_when_drive_is_unique() {
    let mut device = exact(
        EvidenceAction::Mounted,
        Some(1),
        "device",
        "0781",
        "5591",
        "SERIAL-A",
    );
    device.drive_letter = Some("E:".to_string());
    let mut shell = evidence(EvidenceAction::ShellAccess, Some(2), "shell");
    shell.drive_letter = Some(" e: ".to_string());

    let report = correlate_evidence(vec![shell, device]);
    let shell = report
        .timeline
        .iter()
        .find(|event| event.evidence_id == 2)
        .unwrap();

    assert_eq!(shell.profile_id, Some(0));
    assert_eq!(shell.confidence, Some(AssociationConfidence::Indirect));
    assert!(report.unmatched_evidence_ids.is_empty());
}

#[test]
fn leaves_drive_only_evidence_unmatched_when_drive_is_ambiguous() {
    let mut first = exact(
        EvidenceAction::Mounted,
        Some(1),
        "first",
        "0781",
        "5591",
        "SERIAL-A",
    );
    first.drive_letter = Some("E:".to_string());
    let mut second = exact(
        EvidenceAction::Mounted,
        Some(2),
        "second",
        "0951",
        "5591",
        "SERIAL-B",
    );
    second.drive_letter = Some("e:".to_string());
    let mut shell = evidence(EvidenceAction::ShellAccess, Some(3), "shell");
    shell.drive_letter = Some("E:".to_string());

    let report = correlate_evidence(vec![shell, second, first]);
    let shell = report
        .timeline
        .iter()
        .find(|event| event.evidence_id == 3)
        .unwrap();

    assert_eq!(shell.profile_id, None);
    assert!(report.unmatched_evidence_ids.contains(&3));
}

#[test]
fn keeps_cross_profile_strong_alias_conflict_unmatched() {
    let first = exact(
        EvidenceAction::Seen,
        Some(1),
        "first",
        "0781",
        "5591",
        "SERIAL-A",
    );
    let mut second = evidence(EvidenceAction::Seen, Some(2), "second");
    second.device_instance = Some("INSTANCE-B".to_string());
    let mut conflict = exact(
        EvidenceAction::Connected,
        Some(3),
        "conflict",
        "0781",
        "5591",
        "SERIAL-A",
    );
    conflict.device_instance = Some("INSTANCE-B".to_string());

    let report = correlate_evidence(vec![conflict, second, first]);
    let conflict = report
        .timeline
        .iter()
        .find(|event| event.evidence_id == 3)
        .unwrap();

    assert_eq!(conflict.profile_id, None);
    assert!(
        conflict
            .association_reason
            .contains("强标识分别指向多个设备档案")
    );
    assert!(conflict.conflict.is_some());
    assert!(
        report
            .profiles
            .iter()
            .all(|profile| profile.conflict.is_some())
    );
}

#[test]
fn empty_short_and_ffffffffffff_serials_are_not_strong_identifiers() {
    let report = correlate_evidence(vec![
        exact(EvidenceAction::Seen, Some(1), "empty", "0781", "5591", ""),
        exact(
            EvidenceAction::Seen,
            Some(2),
            "short",
            "0781",
            "5591",
            "ABC",
        ),
        exact(
            EvidenceAction::Seen,
            Some(3),
            "ffff",
            "0781",
            "5591",
            "FFFFFFFFFFFF",
        ),
    ]);

    assert!(report.profiles.is_empty());
    assert_eq!(report.unmatched_evidence_ids.len(), 3);
}

#[test]
fn does_not_invent_pairing_when_timestamps_are_missing() {
    let mut connected = evidence(EvidenceAction::Connected, None, "connected");
    connected.device_instance = Some("INSTANCE-A".to_string());
    let mut disconnected = evidence(EvidenceAction::Disconnected, None, "disconnected");
    disconnected.device_instance = Some("INSTANCE-A".to_string());

    let report = correlate_evidence(vec![connected, disconnected]);

    assert!(
        report
            .timeline
            .iter()
            .all(|event| event.paired_evidence_id.is_none() && event.duration_seconds.is_none())
    );
}

#[test]
fn ignores_input_ids_when_deduplicating_and_renumbering() {
    let mut first = exact(
        EvidenceAction::Seen,
        Some(1),
        "same",
        "0781",
        "5591",
        "SERIAL-A",
    );
    first.id = 7;
    let mut second = first.clone();
    second.id = 99;

    let report = correlate_evidence(vec![first, second]);

    assert_eq!(report.evidence.len(), 1);
    assert_eq!(report.evidence[0].id, 1);
}

#[test]
fn later_exact_evidence_uses_its_profile_despite_ambiguous_shared_instance() {
    let mut first = exact(
        EvidenceAction::Seen,
        Some(1),
        "first",
        "0781",
        "5591",
        "SERIAL-A",
    );
    first.device_instance = Some("SHARED-INSTANCE".to_string());
    let mut second = exact(
        EvidenceAction::Seen,
        Some(2),
        "second",
        "0781",
        "5591",
        "SERIAL-B",
    );
    second.device_instance = Some("SHARED-INSTANCE".to_string());
    let mut third = exact(
        EvidenceAction::Connected,
        Some(3),
        "third",
        "0781",
        "5591",
        "SERIAL-B",
    );
    third.device_instance = Some("SHARED-INSTANCE".to_string());

    let report = correlate_evidence(vec![third, second, first]);

    assert_eq!(report.profiles.len(), 2);
    assert_eq!(report.timeline[2].profile_id, Some(1));
    assert!(report.timeline[2].conflict.is_some());
    assert!(!report.unmatched_evidence_ids.contains(&3));
}

#[test]
fn indirect_values_pointing_to_different_profiles_remain_unmatched() {
    let mut first = exact(
        EvidenceAction::Seen,
        Some(1),
        "first",
        "0781",
        "5591",
        "SERIAL-A",
    );
    first.storage_id = Some("STORAGE-A".to_string());
    let mut second = exact(
        EvidenceAction::Seen,
        Some(2),
        "second",
        "0951",
        "5591",
        "SERIAL-B",
    );
    second.drive_letter = Some("F:".to_string());
    let mut indirect = evidence(EvidenceAction::ShellAccess, Some(3), "indirect");
    indirect.storage_id = Some("STORAGE-A".to_string());
    indirect.drive_letter = Some("F:".to_string());

    let report = correlate_evidence(vec![indirect, second, first]);

    assert_eq!(report.timeline[2].profile_id, None);
    assert!(
        report.timeline[2]
            .association_reason
            .contains("多个设备档案")
    );
}

#[test]
fn ambiguous_indirect_value_is_not_hidden_by_a_unique_value() {
    let mut first = exact(
        EvidenceAction::Seen,
        Some(1),
        "first",
        "0781",
        "5591",
        "SERIAL-A",
    );
    first.storage_id = Some("STORAGE-A".to_string());
    first.drive_letter = Some("E:".to_string());
    let mut second = exact(
        EvidenceAction::Seen,
        Some(2),
        "second",
        "0951",
        "5591",
        "SERIAL-B",
    );
    second.drive_letter = Some("E:".to_string());
    let mut indirect = evidence(EvidenceAction::ShellAccess, Some(3), "indirect");
    indirect.storage_id = Some("STORAGE-A".to_string());
    indirect.drive_letter = Some("E:".to_string());

    let report = correlate_evidence(vec![indirect, second, first]);

    assert_eq!(report.timeline[2].profile_id, None);
    assert!(report.timeline[2].association_reason.contains("歧义"));
}

#[test]
fn profile_projects_vid_pid_and_serial_from_one_valid_exact_identity() {
    let mut placeholder = exact(
        EvidenceAction::Seen,
        Some(1),
        "placeholder",
        "1111",
        "2222",
        "000000000000",
    );
    placeholder.device_instance = Some("INSTANCE-A".to_string());
    let mut valid = exact(
        EvidenceAction::Seen,
        Some(2),
        "valid",
        "3333",
        "4444",
        "SERIAL-VALID",
    );
    valid.device_instance = Some("INSTANCE-A".to_string());

    let report = correlate_evidence(vec![valid, placeholder]);
    let profile = &report.profiles[0];

    assert_eq!(profile.vid.as_deref(), Some("3333"));
    assert_eq!(profile.pid.as_deref(), Some("4444"));
    assert_eq!(profile.serial.as_deref(), Some("SERIAL-VALID"));
}

#[test]
fn simultaneous_latest_connect_and_disconnect_leave_state_unknown() {
    let mut connected = evidence(EvidenceAction::Connected, Some(2), "connected");
    connected.device_instance = Some("INSTANCE-A".to_string());
    let mut disconnected = evidence(EvidenceAction::Disconnected, Some(2), "disconnected");
    disconnected.device_instance = Some("INSTANCE-A".to_string());

    let report = correlate_evidence(vec![disconnected, connected]);

    assert_eq!(report.profiles[0].state, ConnectionState::Unknown);
}
