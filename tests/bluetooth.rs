use usb_device_history::bluetooth::{
    BluetoothDeviceKind, address_text, class_of_device_kind, system_time_to_local,
};
use windows::Win32::Foundation::SYSTEMTIME;

#[test]
fn bluetooth_address_uses_canonical_big_endian_display() {
    assert_eq!(address_text(0x0011_2233_4455), "00:11:22:33:44:55");
}

#[test]
fn class_of_device_maps_only_the_standard_major_class() {
    assert_eq!(class_of_device_kind(0x0200), BluetoothDeviceKind::Phone);
    assert_eq!(
        class_of_device_kind(0x0400),
        BluetoothDeviceKind::AudioVideo
    );
    assert_eq!(class_of_device_kind(0), BluetoothDeviceKind::Unknown);
}

#[test]
fn zero_system_time_is_unknown() {
    assert!(system_time_to_local(&SYSTEMTIME::default()).is_none());
}
