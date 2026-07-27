use usb_device_history::mobile::{MobileKind, build_mobile_report};
use usb_device_history::usb::classify::{DeviceKind, ProfileDetails};
use usb_device_history::usb::model::{
    AssociationConfidence, ConnectionState, UsbDeepReport, UsbDeviceProfile,
};

#[test]
fn one_usb_profile_produces_one_mobile_profile() {
    let profile = UsbDeviceProfile {
        id: 7,
        display_name: "Android Phone".into(),
        category: Some("手机/便携设备".into()),
        vendor_name: Some("Google".into()),
        vid: Some("18D1".into()),
        pid: Some("4EE7".into()),
        serial: Some("PHONE-1".into()),
        device_instances: vec![
            r"USB\VID_18D1&PID_4EE7\PHONE-1".into(),
            r"USB\VID_18D1&PID_4EE7&MI_01\PHONE-1".into(),
        ],
        container_ids: Vec::new(),
        first_seen: None,
        last_seen: None,
        state: ConnectionState::Present,
        highest_confidence: AssociationConfidence::Confirmed,
        evidence_ids: Vec::new(),
        conflict: None,
        details: ProfileDetails {
            kind: DeviceKind::Mobile,
            manufacturer: Some("Google".into()),
            compatible_ids: vec!["MTP".into(), "ADB".into()],
            ..ProfileDetails::default()
        },
    };
    let report = build_mobile_report(&UsbDeepReport {
        profiles: vec![profile],
        ..UsbDeepReport::default()
    });

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].usb_profile_id, 7);
    assert_eq!(report.profiles[0].kind, MobileKind::Android);
    assert_eq!(report.profiles[0].state, ConnectionState::Present);
}

#[test]
fn generic_composite_device_is_not_called_a_phone() {
    let mut deep = UsbDeepReport::default();
    deep.profiles.push(UsbDeviceProfile {
        id: 0,
        display_name: "USB Composite Device".into(),
        category: Some("USB Hub/控制器".into()),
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
    });
    assert!(build_mobile_report(&deep).profiles.is_empty());
}
