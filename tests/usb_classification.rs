use usb_device_history::usb::classify::{
    DeviceKind, DevicePlacement, ProfileDetails, classify_fields,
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
