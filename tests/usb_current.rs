use usb_device_history::app::{SourceState, SourceStatus};
use usb_device_history::usb::current::{
    CurrentUsbDevice, CurrentUsbProperties, collect_current_usb_evidence, deduplicate_devices,
    evidence_from_current, record_from_properties, record_from_property_set,
};
use usb_device_history::usb::model::{
    AssociationConfidence, ConnectionState, EvidenceAction, UsbDeepReport, UsbDeviceProfile,
};

#[test]
fn parses_a_present_usb_device_without_inventing_connection_time() {
    let device = record_from_properties(
        r"USB\VID_0951&PID_1666\C87F00000000",
        Some("Kingston DataTraveler 3.0"),
        Some("USB 大容量存储设备"),
        Some("Kingston"),
        Some("USB"),
    )
    .expect("应识别 USB 设备实例");

    assert_eq!(device.vid.as_deref(), Some("0951"));
    assert_eq!(device.pid.as_deref(), Some("1666"));
    assert_eq!(device.serial.as_deref(), Some("C87F00000000"));
    assert_eq!(device.display_name, "Kingston DataTraveler 3.0");

    let evidence = evidence_from_current(&device);
    assert_eq!(evidence.action, EvidenceAction::Present);
    assert!(evidence.time.is_none());
    assert!(evidence.original_time.is_none());
    assert_eq!(
        evidence.device_instance.as_deref(),
        Some(r"USB\VID_0951&PID_1666\C87F00000000")
    );
    assert!(evidence.raw_fields.iter().any(|(name, value)| {
        name == "判读说明" && value.contains("扫描时当前在线") && value.contains("不是插入时间")
    }));
}

#[test]
fn rejects_non_usb_instances_and_generated_port_topology_serials() {
    assert!(
        record_from_properties(
            r"PCI\VEN_8086&DEV_1234\0",
            Some("PCI Device"),
            None,
            None,
            None
        )
        .is_none()
    );

    let device = record_from_properties(
        r"USB\VID_1234&PID_ABCD\6&2B123ABC&0&3",
        None,
        Some("USB Device"),
        None,
        Some("USB"),
    )
    .expect("应保留当前 USB 节点");
    assert_eq!(device.display_name, "USB Device");
    assert!(device.serial.is_none());
}

#[test]
fn deduplication_is_case_insensitive_and_keeps_the_best_name() {
    let generic = CurrentUsbDevice {
        device_instance: r"usb\vid_0951&pid_1666\serial-a".into(),
        display_name: "USB Device".into(),
        description: Some("USB Device".into()),
        manufacturer: None,
        class_name: Some("USB".into()),
        vid: Some("0951".into()),
        pid: Some("1666".into()),
        serial: Some("SERIAL-A".into()),
        properties: Default::default(),
    };
    let named = CurrentUsbDevice {
        device_instance: r"USB\VID_0951&PID_1666\SERIAL-A".into(),
        display_name: "Kingston DataTraveler 3.0".into(),
        description: Some("USB 大容量存储设备".into()),
        manufacturer: Some("Kingston".into()),
        class_name: Some("USB".into()),
        vid: Some("0951".into()),
        pid: Some("1666".into()),
        serial: Some("SERIAL-A".into()),
        properties: Default::default(),
    };

    let devices = deduplicate_devices(vec![generic, named]);
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].display_name, "Kingston DataTraveler 3.0");
    assert_eq!(devices[0].manufacturer.as_deref(), Some("Kingston"));
}

#[test]
fn current_snapshot_projects_present_not_present_and_unknown_states() {
    let profile = UsbDeviceProfile {
        id: 0,
        display_name: "USB".into(),
        category: None,
        vendor_name: None,
        vid: Some("0951".into()),
        pid: Some("1666".into()),
        serial: Some("SERIAL-A".into()),
        device_instances: vec![r"USB\VID_0951&PID_1666\SERIAL-A".into()],
        container_ids: Vec::new(),
        first_seen: None,
        last_seen: None,
        state: ConnectionState::Unknown,
        highest_confidence: AssociationConfidence::Confirmed,
        evidence_ids: vec![1],
        conflict: None,
        details: Default::default(),
    };
    let mut report = UsbDeepReport {
        profiles: vec![profile.clone()],
        ..UsbDeepReport::default()
    };
    report.evidence.push(evidence_from_current(
        &record_from_properties(
            r"USB\VID_0951&PID_1666\SERIAL-A",
            Some("USB"),
            None,
            None,
            None,
        )
        .unwrap(),
    ));
    report.evidence[0].id = 1;

    usb_device_history::usb::current::project_profile_states(
        &mut report,
        &SourceStatus::new("SetupAPI 当前 USB 设备", SourceState::Available),
    );
    assert_eq!(report.profiles[0].state, ConnectionState::Present);

    let mut absent = UsbDeepReport {
        profiles: vec![profile.clone()],
        ..UsbDeepReport::default()
    };
    usb_device_history::usb::current::project_profile_states(
        &mut absent,
        &SourceStatus::new("SetupAPI 当前 USB 设备", SourceState::Empty),
    );
    assert_eq!(absent.profiles[0].state, ConnectionState::NotPresent);

    let mut unknown = UsbDeepReport {
        profiles: vec![profile],
        ..UsbDeepReport::default()
    };
    usb_device_history::usb::current::project_profile_states(
        &mut unknown,
        &SourceStatus::new("SetupAPI 当前 USB 设备", SourceState::Failed),
    );
    assert_eq!(unknown.profiles[0].state, ConnectionState::Unknown);
}

#[test]
fn live_setupapi_snapshot_returns_a_consistent_source_state() {
    let report = collect_current_usb_evidence();

    assert!(matches!(
        report.source.state,
        SourceState::Available | SourceState::Empty
    ));
    assert_eq!(
        report.source.state == SourceState::Available,
        !report.evidence.is_empty()
    );
    assert!(report.evidence.iter().all(|record| {
        record.action == EvidenceAction::Present
            && record.time.is_none()
            && record.original_time.is_none()
            && record.device_instance.as_deref().is_some_and(|instance| {
                let upper = instance.to_ascii_uppercase();
                upper.starts_with(r"USB\")
                    || upper.starts_with(r"USBSTOR\")
                    || upper.starts_with(r"SWD\WPDBUSENUM\")
            })
    }));
}

#[test]
fn extended_setupapi_properties_are_preserved_as_evidence() {
    let device = record_from_property_set(
        r"USB\VID_18D1&PID_4EE7\PHONE-1",
        CurrentUsbProperties {
            friendly_name: Some("Android Phone".into()),
            manufacturer: Some("Google".into()),
            class_name: Some("WPD".into()),
            service: Some("WUDFRd".into()),
            hardware_ids: vec![r"USB\VID_18D1&PID_4EE7".into()],
            compatible_ids: vec![r"USB\Class_06&SubClass_01&Prot_01".into()],
            removal_policy: Some("ExpectOrderlyRemoval".into()),
            driver_provider: Some("Microsoft".into()),
            driver_version: Some("6.1.7601.0".into()),
            ..CurrentUsbProperties::default()
        },
    )
    .unwrap();
    let evidence = evidence_from_current(&device);

    for expected in [
        "Service",
        "硬件 ID",
        "兼容 ID",
        "移除策略",
        "驱动提供商",
        "驱动版本",
    ] {
        assert!(evidence.raw_fields.iter().any(|(name, _)| name == expected));
    }
}

#[test]
fn present_wpd_wrapper_is_collected_but_cannot_create_a_profile_alone() {
    let device = record_from_property_set(
        r"SWD\WPDBUSENUM\_??_USBSTOR#DISK&VEN_PHONE#SERIAL#{GUID}",
        CurrentUsbProperties {
            friendly_name: Some("Phone".into()),
            class_name: Some("WPD".into()),
            ..CurrentUsbProperties::default()
        },
    )
    .expect("当前 WPD 节点应保留");
    let report =
        usb_device_history::usb::correlate::correlate_evidence(vec![evidence_from_current(
            &device,
        )]);

    assert!(report.profiles.is_empty());
    assert_eq!(report.unmatched_evidence_ids.len(), 1);
}
