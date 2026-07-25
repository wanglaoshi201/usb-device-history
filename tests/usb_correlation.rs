use chrono::{TimeZone, Utc};
use usb_device_history::usb::correlate::correlate_evidence;
use usb_device_history::usb::model::{
    AssociationConfidence, ConnectionState, EvidenceAction, UsbDeepReport, UsbEvidenceRecord,
    UsbTimelineEvent,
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

/// 构造可建立物理设备档案的 USB 注册表库存实例证据。
fn inventory_instance(record_id: &str, instance: &str, name: &str) -> UsbEvidenceRecord {
    let mut record = UsbEvidenceRecord::new(
        EvidenceAction::Seen,
        None,
        "USB 设备注册表库存",
        r"HKLM\SYSTEM\CurrentControlSet\Enum\USB",
    );
    record.source_record_id = Some(record_id.to_string());
    record.device_instance = Some(instance.to_string());
    record
        .raw_fields
        .push(("设备名称".to_string(), name.to_string()));
    record
}

/// 构造可建立物理设备档案的 USBSTOR 注册表库存证据。
fn inventory_storage(record_id: &str, storage_id: &str, name: &str) -> UsbEvidenceRecord {
    let mut record = UsbEvidenceRecord::new(
        EvidenceAction::Seen,
        None,
        "USB 设备注册表库存",
        r"HKLM\SYSTEM\CurrentControlSet\Enum\USBSTOR",
    );
    record.source_record_id = Some(record_id.to_string());
    record.storage_id = Some(storage_id.to_string());
    record
        .raw_fields
        .push(("设备名称".to_string(), name.to_string()));
    record
}

/// 按稳定的来源记录号查找重新编号后的证据编号，避免测试依赖排序位置。
fn evidence_id(report: &UsbDeepReport, record_id: &str) -> u64 {
    report
        .evidence
        .iter()
        .find(|record| record.source_record_id.as_deref() == Some(record_id))
        .expect("测试证据应保留来源记录号")
        .id
}

/// 按来源记录号查找对应时间线事件，避免测试依赖证据编号。
fn timeline_event<'a>(report: &'a UsbDeepReport, record_id: &str) -> &'a UsbTimelineEvent {
    let evidence_id = evidence_id(report, record_id);
    report
        .timeline
        .iter()
        .find(|event| event.evidence_id == evidence_id)
        .expect("测试证据应生成时间线事件")
}

#[test]
fn interface_only_seen_evidence_stays_unmatched_without_an_anchor() {
    let mut interface = evidence(EvidenceAction::Seen, None, "interface");
    interface.source_name = "USB DeviceClasses".to_string();
    interface.source_locator = r"HKLM\SYSTEM\CurrentControlSet\Control\DeviceClasses".to_string();
    interface.device_instance = Some(
        r"\\?\USB#VID_1234&PID_5678#6&ABC&0&3#{A5DCBF10-6530-11D2-901F-00C04FB951ED}".to_string(),
    );

    let report = correlate_evidence(vec![interface]);

    assert!(report.profiles.is_empty());
    assert_eq!(report.evidence.len(), 1);
    assert_eq!(report.unmatched_evidence_ids, vec![1]);
    assert!(
        timeline_event(&report, "interface")
            .association_reason
            .contains("未匹配到可建立档案的 USB 锚点")
    );
}

#[test]
fn canonical_interface_joins_a_future_inventory_anchor() {
    let anchor = inventory_instance(
        "inventory",
        r"USB\VID_1234&PID_5678\6&ABC&0&3",
        "测试 USB 设备",
    );
    let mut interface = evidence(EvidenceAction::Seen, None, "interface");
    interface.source_name = "USB DeviceClasses".to_string();
    interface.source_locator = r"HKLM\SYSTEM\CurrentControlSet\Control\DeviceClasses".to_string();
    interface.device_instance = Some(
        r"\\?\USB#VID_1234&PID_5678#6&ABC&0&3#{A5DCBF10-6530-11D2-901F-00C04FB951ED}".to_string(),
    );

    for records in [
        vec![anchor.clone(), interface.clone()],
        vec![interface, anchor],
    ] {
        let report = correlate_evidence(records);

        assert_eq!(report.profiles.len(), 1);
        assert_eq!(report.profiles[0].display_name, "测试 USB 设备");
        assert_eq!(report.profiles[0].evidence_ids.len(), 2);
        assert!(report.unmatched_evidence_ids.is_empty());
    }
}

#[test]
fn registry_escaped_usb_interface_joins_an_inventory_anchor() {
    let anchor = inventory_instance(
        "inventory",
        r"USB\VID_1234&PID_5678\6&ABC&0&3",
        "测试 USB 设备",
    );
    let mut interface = evidence(EvidenceAction::Seen, None, "interface");
    interface.source_name = "USB DeviceClasses".to_string();
    interface.device_instance = Some(
        r"##?#USB#VID_1234&PID_5678#6&ABC&0&3#{A5DCBF10-6530-11D2-901F-00C04FB951ED}".to_string(),
    );

    let report = correlate_evidence(vec![interface, anchor]);

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 2);
    assert!(report.unmatched_evidence_ids.is_empty());
}

#[test]
fn direct_usbstor_inventory_anchors_matching_wpd_evidence() {
    let anchor = inventory_storage(
        "inventory",
        r"USBSTOR\DISK&VEN_TEST&PROD_FLASH\SERIAL-A",
        "测试 U 盘",
    );
    let mut wpd = evidence(EvidenceAction::Seen, None, "wpd");
    wpd.source_name = "WPD".to_string();
    wpd.storage_id =
        Some(r"SWD\WPDBUSENUM\_??_USBSTOR#DISK&VEN_TEST&PROD_FLASH#SERIAL-A".to_string());

    let report = correlate_evidence(vec![wpd, anchor]);

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].display_name, "测试 U 盘");
    assert_eq!(report.profiles[0].evidence_ids.len(), 2);
    assert!(report.unmatched_evidence_ids.is_empty());
}

#[test]
fn registry_escaped_usbstor_interface_joins_an_inventory_anchor() {
    let anchor = inventory_storage(
        "inventory",
        r"USBSTOR\DISK&VEN_TEST&PROD_FLASH\SERIAL-A",
        "测试 U 盘",
    );
    let mut interface = evidence(EvidenceAction::Seen, None, "interface");
    interface.source_name = "MountedDevices".to_string();
    interface.storage_id = Some(
        r"##?#USBSTOR#DISK&VEN_TEST&PROD_FLASH#SERIAL-A#{A5DCBF10-6530-11D2-901F-00C04FB951ED}"
            .to_string(),
    );

    let report = correlate_evidence(vec![interface, anchor]);

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 2);
    assert!(report.unmatched_evidence_ids.is_empty());
}

#[test]
fn prefixed_wpd_interface_continues_to_usbstor_canonicalization() {
    let anchor = inventory_storage(
        "inventory",
        r"USBSTOR\DISK&VEN_TEST&PROD_FLASH\SERIAL-A",
        "测试 U 盘",
    );
    let mut wpd = evidence(EvidenceAction::Seen, None, "wpd");
    wpd.source_name = "WPD".to_string();
    wpd.storage_id = Some(
        r"\\?\SWD#WPDBUSENUM#_??_USBSTOR#DISK&VEN_TEST&PROD_FLASH#SERIAL-A#{A5DCBF10-6530-11D2-901F-00C04FB951ED}"
            .to_string(),
    );

    let report = correlate_evidence(vec![wpd, anchor]);

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 2);
    assert!(report.unmatched_evidence_ids.is_empty());
}

#[test]
fn hash_delimited_wpd_storage_joins_an_inventory_anchor() {
    let anchor = inventory_storage(
        "inventory",
        r"USBSTOR\DISK&VEN_TEST&PROD_FLASH\SERIAL-A",
        "测试 U 盘",
    );
    let mut wpd = evidence(EvidenceAction::Seen, None, "wpd");
    wpd.source_name = "WPD".to_string();
    wpd.storage_id = Some(
        r"SWD#WPDBUSENUM#_??_USBSTOR#DISK&VEN_TEST&PROD_FLASH#SERIAL-A#{53F56307-B6BF-11D0-94F2-00A0C91EFB8B}"
            .to_string(),
    );

    let report = correlate_evidence(vec![wpd, anchor]);

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 2);
    assert!(report.unmatched_evidence_ids.is_empty());
}

#[test]
fn bare_usbstor_wrapper_joins_an_inventory_anchor() {
    let anchor = inventory_storage(
        "inventory",
        r"USBSTOR\DISK&VEN_TEST&PROD_FLASH\SERIAL-A",
        "测试 U 盘",
    );
    let mut support = evidence(EvidenceAction::Seen, None, "support");
    support.storage_id = Some(
        r"_??_USBSTOR#DISK&VEN_TEST&PROD_FLASH#SERIAL-A#{53F56307-B6BF-11D0-94F2-00A0C91EFB8B}"
            .to_string(),
    );

    let report = correlate_evidence(vec![support, anchor]);

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 2);
    assert!(report.unmatched_evidence_ids.is_empty());
}

#[test]
fn bare_usbstor_wrapper_keeps_an_invalid_guid_tail() {
    let anchor = inventory_storage(
        "inventory",
        r"USBSTOR\DISK&VEN_TEST&PROD_FLASH\SERIAL-A",
        "测试 U 盘",
    );
    let mut support = evidence(EvidenceAction::Seen, None, "support");
    support.storage_id = Some(
        r"_??_USBSTOR#DISK&VEN_TEST&PROD_FLASH#SERIAL-A#{53F56307-B6BF-11D0-94F2-00A0C91EFB8Z}"
            .to_string(),
    );

    let report = correlate_evidence(vec![support, anchor]);

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 1);
    assert_eq!(timeline_event(&report, "support").profile_id, None);
}

#[test]
fn ordinary_hash_delimited_instance_is_not_canonicalized() {
    let anchor = inventory_instance(
        "inventory",
        r"USB\VID_1234&PID_5678\SERIAL-A",
        "测试 USB 设备",
    );
    let mut support = evidence(EvidenceAction::Seen, None, "support");
    support.device_instance = Some(r"ROOT#OTHER#USB#VID_1234&PID_5678#SERIAL-A".to_string());

    let report = correlate_evidence(vec![support, anchor]);

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 1);
    assert_eq!(timeline_event(&report, "support").profile_id, None);
}

#[test]
fn canonical_wpd_storage_with_an_unowned_drive_stays_with_its_anchor() {
    let anchor = inventory_storage(
        "inventory",
        r"USBSTOR\DISK&VEN_TEST&PROD_FLASH\SERIAL-A",
        "测试 U 盘",
    );
    let mut wpd = evidence(EvidenceAction::Seen, None, "wpd");
    wpd.source_name = "WPD".to_string();
    wpd.storage_id =
        Some(r"SWD\WPDBUSENUM\_??_USBSTOR#DISK&VEN_TEST&PROD_FLASH#SERIAL-A".to_string());
    wpd.drive_letter = Some("E:".to_string());

    let report = correlate_evidence(vec![wpd, anchor]);
    let wpd = timeline_event(&report, "wpd");

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 2);
    assert_eq!(wpd.profile_id, Some(0));
    assert_eq!(wpd.confidence, Some(AssociationConfidence::Indirect));
    assert!(report.unmatched_evidence_ids.is_empty());
}

#[test]
fn storage_match_does_not_promote_an_unmatched_instance_or_pair_a_session() {
    let anchor = inventory_storage(
        "inventory",
        r"USBSTOR\DISK&VEN_TEST&PROD_FLASH\SERIAL-A",
        "测试 U 盘",
    );
    let mut connected = evidence(EvidenceAction::Connected, Some(1), "connected");
    connected.storage_id =
        Some(r"SWD\WPDBUSENUM\_??_USBSTOR#DISK&VEN_TEST&PROD_FLASH#SERIAL-A".to_string());
    connected.device_instance = Some(r"ROOT\UNVERIFIED\INSTANCE-A".to_string());
    let mut disconnected = evidence(EvidenceAction::Disconnected, Some(2), "disconnected");
    disconnected.storage_id = connected.storage_id.clone();
    disconnected.device_instance = connected.device_instance.clone();

    let report = correlate_evidence(vec![disconnected, connected, anchor]);
    let connected = timeline_event(&report, "connected");
    let disconnected = timeline_event(&report, "disconnected");

    assert_eq!(connected.profile_id, Some(0));
    assert_eq!(connected.confidence, Some(AssociationConfidence::Indirect));
    assert_eq!(
        disconnected.confidence,
        Some(AssociationConfidence::Indirect)
    );
    assert_eq!(disconnected.paired_evidence_id, None);
    assert_eq!(disconnected.duration_seconds, None);
}

#[test]
fn shared_storage_support_is_ambiguous_regardless_of_anchor_sort_order() {
    for support_locator in ["A-support-before-anchors", "Z-support-after-anchors"] {
        for reverse_input in [false, true] {
            let mut first = inventory_storage(
                "anchor-a",
                r"USBSTOR\DISK&VEN_TEST&PROD_FLASH\SHARED",
                "测试 U 盘 A",
            );
            first.vid = Some("1111".to_string());
            first.pid = Some("2222".to_string());
            first.serial = Some("SERIAL-A".to_string());
            let mut second = inventory_storage(
                "anchor-b",
                r"USBSTOR\DISK&VEN_TEST&PROD_FLASH\SHARED",
                "测试 U 盘 B",
            );
            second.vid = Some("3333".to_string());
            second.pid = Some("4444".to_string());
            second.serial = Some("SERIAL-B".to_string());
            let mut support = evidence(EvidenceAction::Seen, None, "support");
            support.source_name = "WPD".to_string();
            support.source_locator = support_locator.to_string();
            support.storage_id =
                Some(r"SWD\WPDBUSENUM\_??_USBSTOR#DISK&VEN_TEST&PROD_FLASH#SHARED".to_string());

            let mut records = vec![support, first, second];
            if reverse_input {
                records.reverse();
            }
            let report = correlate_evidence(records);
            let support = timeline_event(&report, "support");

            assert_eq!(report.profiles.len(), 2);
            assert_eq!(support.profile_id, None);
            assert!(support.association_reason.contains("歧义"));
            assert!(
                report
                    .unmatched_evidence_ids
                    .contains(&evidence_id(&report, "support"))
            );
        }
    }
}

#[test]
fn indirect_wpd_storage_identity_does_not_anchor_by_itself() {
    let mut wpd = evidence(EvidenceAction::Seen, None, "wpd");
    wpd.source_name = "WPD".to_string();
    wpd.storage_id =
        Some(r"SWD\WPDBUSENUM\_??_USBSTOR#DISK&VEN_TEST&PROD_FLASH#SERIAL-A".to_string());

    let report = correlate_evidence(vec![wpd]);

    assert!(report.profiles.is_empty());
    assert_eq!(report.unmatched_evidence_ids, vec![1]);
}

#[test]
fn canonicalization_keeps_different_interface_segments_separate() {
    let anchor = inventory_instance(
        "inventory",
        r"USB\VID_1234&PID_5678&MI_00\6&ABC&0&0000",
        "测试 USB 设备",
    );
    let mut interface = evidence(EvidenceAction::Seen, None, "interface");
    interface.source_name = "USB DeviceClasses".to_string();
    interface.device_instance = Some(
        r"\\?\USB#VID_1234&PID_5678&MI_01#6&ABC&0&0001#{A5DCBF10-6530-11D2-901F-00C04FB951ED}"
            .to_string(),
    );

    let report = correlate_evidence(vec![interface, anchor]);

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 1);
    assert_eq!(
        report.unmatched_evidence_ids,
        vec![evidence_id(&report, "interface")]
    );
}

#[test]
fn ordinary_instance_keeps_usb_segment_inside_its_original_path() {
    let anchor = inventory_instance("inventory", r"USB\SERIAL-A", "测试 USB 设备");
    let mut support = evidence(EvidenceAction::Seen, None, "support");
    support.device_instance = Some(r"ROOT\OTHER\USB\SERIAL-A".to_string());

    let report = correlate_evidence(vec![support, anchor]);

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 1);
    assert_eq!(timeline_event(&report, "support").profile_id, None);
}

#[test]
fn ordinary_instance_keeps_a_guid_shaped_real_serial_segment() {
    let anchor = inventory_instance(
        "inventory",
        r"USB\VID_1234&PID_5678\{A5DCBF10-6530-11D2-901F-00C04FB951ED}",
        "测试 USB 设备",
    );
    let mut support = evidence(EvidenceAction::Seen, None, "support");
    support.device_instance = Some(r"USB\VID_1234&PID_5678".to_string());

    let report = correlate_evidence(vec![support, anchor]);

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 1);
    assert_eq!(timeline_event(&report, "support").profile_id, None);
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
    let inventory = inventory_instance("inventory", "INSTANCE-A", "测试 USB 设备");
    let mut disconnected = evidence(EvidenceAction::Disconnected, Some(1), "disconnected");
    disconnected.device_instance = Some("INSTANCE-A".to_string());
    let mut connected = evidence(EvidenceAction::Connected, Some(2), "connected");
    connected.device_instance = Some("INSTANCE-A".to_string());

    let report = correlate_evidence(vec![connected, disconnected, inventory]);
    let disconnected = timeline_event(&report, "disconnected");

    assert_eq!(disconnected.paired_evidence_id, None);
    assert_eq!(disconnected.duration_seconds, None);
}

#[test]
fn pairs_later_disconnect_with_connected_for_same_profile() {
    let inventory = inventory_instance("inventory", "INSTANCE-A", "测试 USB 设备");
    let mut connected = evidence(EvidenceAction::Connected, Some(1), "connected");
    connected.device_instance = Some("INSTANCE-A".to_string());
    let mut disconnected = evidence(EvidenceAction::Disconnected, Some(2), "disconnected");
    disconnected.device_instance = Some("INSTANCE-A".to_string());

    let report = correlate_evidence(vec![disconnected, connected, inventory]);
    let disconnected = timeline_event(&report, "disconnected");

    assert_eq!(
        disconnected.paired_evidence_id,
        Some(evidence_id(&report, "connected"))
    );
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
    let inventory = inventory_instance("inventory", "INSTANCE-A", "测试 USB 设备");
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
        inventory,
    ]);
    let indirect_disconnected = timeline_event(&report, "indirect-disconnect");
    let confirmed_disconnected = timeline_event(&report, "confirmed-disconnect");

    assert_eq!(indirect_disconnected.paired_evidence_id, None);
    assert_eq!(indirect_disconnected.duration_seconds, None);
    assert_eq!(
        confirmed_disconnected.paired_evidence_id,
        Some(evidence_id(&report, "confirmed-connect"))
    );
    assert_eq!(confirmed_disconnected.duration_seconds, Some(3 * 3600));
}

#[test]
fn does_not_pair_connected_and_disconnected_at_same_time() {
    let inventory = inventory_instance("inventory", "INSTANCE-A", "测试 USB 设备");
    let mut connected = evidence(EvidenceAction::Connected, Some(1), "connected");
    connected.device_instance = Some("INSTANCE-A".to_string());
    let mut disconnected = evidence(EvidenceAction::Disconnected, Some(1), "disconnected");
    disconnected.device_instance = Some("INSTANCE-A".to_string());

    let report = correlate_evidence(vec![disconnected, connected, inventory]);
    let disconnected = timeline_event(&report, "disconnected");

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
fn support_instance_does_not_create_a_false_cross_profile_conflict() {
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
    let second = timeline_event(&report, "second");
    let conflict = timeline_event(&report, "conflict");

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(second.profile_id, Some(0));
    assert_eq!(conflict.profile_id, Some(0));
    assert!(second.conflict.is_none());
    assert!(conflict.conflict.is_none());
    assert!(report.profiles[0].conflict.is_none());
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
    let inventory = inventory_instance("inventory", "INSTANCE-A", "测试 USB 设备");
    let mut connected = evidence(EvidenceAction::Connected, None, "connected");
    connected.device_instance = Some("INSTANCE-A".to_string());
    let mut disconnected = evidence(EvidenceAction::Disconnected, None, "disconnected");
    disconnected.device_instance = Some("INSTANCE-A".to_string());

    let report = correlate_evidence(vec![connected, disconnected, inventory]);
    let connected = timeline_event(&report, "connected");
    let disconnected = timeline_event(&report, "disconnected");

    assert!(
        [connected, disconnected]
            .into_iter()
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
fn profile_prefers_a_real_name_over_the_unknown_placeholder() {
    let mut placeholder = inventory_instance("a-placeholder", "INSTANCE-A", "未知 USB 设备");
    placeholder.vid = Some("04a9".to_string());
    placeholder.pid = Some("1176".to_string());
    let mut named = inventory_instance("b-named", "INSTANCE-A", "Canon TR160 series");
    named.vid = Some("04A9".to_string());
    named.pid = Some("1176".to_string());

    let report = correlate_evidence(vec![named, placeholder]);
    let profile = &report.profiles[0];

    assert_eq!(profile.display_name, "Canon TR160 series");
    assert_eq!(profile.vid.as_deref(), Some("04A9"));
    assert_eq!(profile.pid.as_deref(), Some("1176"));
}

#[test]
fn profile_does_not_project_conflicting_vid_pid_values() {
    let mut first = inventory_instance("first", "INSTANCE-A", "测试 USB 设备");
    first.vid = Some("1111".to_string());
    first.pid = Some("2222".to_string());
    let mut second = inventory_instance("second", "INSTANCE-A", "测试 USB 设备");
    second.vid = Some("3333".to_string());
    second.pid = Some("4444".to_string());

    let report = correlate_evidence(vec![second, first]);
    let profile = &report.profiles[0];

    assert_eq!(profile.vid, None);
    assert_eq!(profile.pid, None);
}

#[test]
fn profile_projects_only_one_unique_non_exact_serial() {
    let mut first = inventory_instance("first", "INSTANCE-A", "测试 USB 设备");
    first.serial = Some(" serial-a ".to_string());
    let mut second = inventory_instance("second", "INSTANCE-A", "测试 USB 设备");
    second.serial = Some("SERIAL-A".to_string());

    let report = correlate_evidence(vec![second, first]);

    assert_eq!(report.profiles[0].serial.as_deref(), Some("SERIAL-A"));
}

#[test]
fn profile_rejects_a_generated_topology_serial_but_keeps_a_stable_serial() {
    let mut generated = inventory_instance("generated", "INSTANCE-A", "测试 USB 设备");
    generated.serial = Some("6&2B123ABC&0&3".to_string());
    let generated_report = correlate_evidence(vec![generated]);

    assert_eq!(generated_report.profiles[0].serial, None);

    let mut stable = inventory_instance("stable", "INSTANCE-B", "测试 USB 设备");
    stable.serial = Some(" serial-a ".to_string());
    let stable_report = correlate_evidence(vec![stable]);

    assert_eq!(
        stable_report.profiles[0].serial.as_deref(),
        Some("SERIAL-A")
    );
}

#[test]
fn profile_does_not_project_conflicting_non_exact_serials() {
    let mut first = inventory_instance("first", "INSTANCE-A", "测试 USB 设备");
    first.serial = Some("SERIAL-A".to_string());
    let mut second = inventory_instance("second", "INSTANCE-A", "测试 USB 设备");
    second.serial = Some("SERIAL-B".to_string());

    let report = correlate_evidence(vec![second, first]);

    assert_eq!(report.profiles[0].serial, None);
}

#[test]
fn noise_reduction_preserves_every_input_evidence_record() {
    let anchor = inventory_instance("anchor", "INSTANCE-A", "测试 USB 设备");
    let mut matched = evidence(EvidenceAction::Seen, None, "matched");
    matched.device_instance = Some("INSTANCE-A".to_string());
    let mut unmatched = evidence(EvidenceAction::Seen, None, "unmatched");
    unmatched.device_instance = Some("INSTANCE-B".to_string());

    let report = correlate_evidence(vec![unmatched, matched, anchor]);

    assert_eq!(report.evidence.len(), 3);
    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 2);
    assert_eq!(
        report.unmatched_evidence_ids,
        vec![evidence_id(&report, "unmatched")]
    );
}

#[test]
fn simultaneous_latest_connect_and_disconnect_leave_state_unknown() {
    let inventory = inventory_instance("inventory", "INSTANCE-A", "测试 USB 设备");
    let mut connected = evidence(EvidenceAction::Connected, Some(2), "connected");
    connected.device_instance = Some("INSTANCE-A".to_string());
    let mut disconnected = evidence(EvidenceAction::Disconnected, Some(2), "disconnected");
    disconnected.device_instance = Some("INSTANCE-A".to_string());

    let report = correlate_evidence(vec![disconnected, connected, inventory]);
    let profile_id = timeline_event(&report, "connected")
        .profile_id
        .expect("连接证据应归入库存锚点档案");
    let profile = report
        .profiles
        .iter()
        .find(|profile| profile.id == profile_id)
        .expect("时间线档案编号应存在");

    assert_eq!(profile.state, ConnectionState::Unknown);
}
