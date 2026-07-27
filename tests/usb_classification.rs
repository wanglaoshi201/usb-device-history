use usb_device_history::app::{SourceState, SourceStatus};
use usb_device_history::usb::assemble_evidence;
use usb_device_history::usb::classify::{
    DeviceKind, DevicePlacement, ProfileDetails, classify_fields,
};
use usb_device_history::usb::current::{
    CurrentUsbProperties, evidence_from_current, record_from_property_set,
};

#[test]
fn class_and_service_beat_a_generic_device_name() {
    let fields = vec![
        ("设备名称".to_string(), "USB Device".to_string()),
        ("Class".to_string(), "HIDClass".to_string()),
        ("Service".to_string(), "HidUsb".to_string()),
    ];
    assert_eq!(classify_fields(&fields).kind, DeviceKind::Input);
}

#[test]
fn placement_is_three_state_and_keeps_its_reason() {
    let external = classify_fields(&[("移除策略".to_string(), "ExpectOrderlyRemoval".to_string())]);
    assert_eq!(external.placement, DevicePlacement::External);
    assert!(external.placement_reason.contains("移除策略"));

    let unknown = classify_fields(&[("设备名称".to_string(), "USB Camera".to_string())]);
    assert_eq!(unknown.placement, DevicePlacement::Unknown);
    assert_eq!(unknown.placement_reason, "证据不足，无法确认");
}

#[test]
fn vid_owner_is_not_copied_to_chip_vendor() {
    let details = ProfileDetails {
        vid_vendor: Some("示例 VID 组织".to_string()),
        ..ProfileDetails::default()
    };
    assert_eq!(details.vid_vendor.as_deref(), Some("示例 VID 组织"));
    assert!(details.chip_vendor.is_none());
}

#[test]
fn assembled_usb_report_enriches_profiles_and_keeps_vendor_roles_separate() {
    let device = record_from_property_set(
        r"USB\VID_04E8&PID_6860\PHONE-1",
        CurrentUsbProperties {
            friendly_name: Some("Samsung Android".into()),
            manufacturer: Some("Samsung".into()),
            driver_provider: Some("Microsoft".into()),
            class_name: Some("WPD".into()),
            compatible_ids: vec!["MTP".into()],
            ..CurrentUsbProperties::default()
        },
    )
    .unwrap();
    let (report, _) = assemble_evidence(vec![(
        SourceStatus::new("SetupAPI 当前 USB 设备", SourceState::Available),
        vec![evidence_from_current(&device)],
    )]);

    let details = &report.profiles[0].details;
    assert_eq!(details.kind, DeviceKind::Mobile);
    assert_eq!(details.manufacturer.as_deref(), Some("Samsung"));
    assert_eq!(details.driver_provider.as_deref(), Some("Microsoft"));
    assert!(details.vid_vendor.is_some());
    assert!(details.chip_vendor.is_none());
}
