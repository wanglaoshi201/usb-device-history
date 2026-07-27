use usb_device_history::app::SourceState;
use usb_device_history::bluetooth::{
    BluetoothDevice, BluetoothDeviceKind, address_text, class_of_device_kind,
    collect_bluetooth_report, decode_bthport_name, merge_bluetooth_devices, system_time_to_local,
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

#[test]
fn live_bluetooth_scan_always_reports_native_api_state() {
    let report = collect_bluetooth_report();
    assert!(report.sources.iter().any(|source| {
        source.name == "Windows 蓝牙 API（扫描时状态）"
            && matches!(
                source.state,
                SourceState::Available
                    | SourceState::Empty
                    | SourceState::Unavailable
                    | SourceState::AccessDenied
                    | SourceState::Failed
            )
    }));
}

#[test]
fn bthport_name_is_trimmed_without_guessing_encoding_after_nul() {
    assert_eq!(
        decode_bthport_name(b"Old Phone\0ignored"),
        Some("Old Phone".to_string())
    );
}

#[test]
fn same_address_merges_current_and_historical_flags() {
    let current = BluetoothDevice {
        address: "00:11:22:33:44:55".into(),
        name: "Phone".into(),
        kind: BluetoothDeviceKind::Phone,
        class_of_device: 0x0200,
        connected: true,
        remembered: false,
        authenticated: false,
        last_seen: None,
        last_used: None,
        radio_name: Some("Radio".into()),
        source: "API".into(),
    };
    let mut historical = current.clone();
    historical.connected = false;
    historical.remembered = true;
    historical.authenticated = true;
    historical.source = "BTHPORT".into();

    let merged = merge_bluetooth_devices(vec![current], vec![historical]);
    assert_eq!(merged.len(), 1);
    assert!(merged[0].connected);
    assert!(merged[0].remembered);
    assert!(merged[0].authenticated);
    assert!(merged[0].source.contains("API"));
    assert!(merged[0].source.contains("BTHPORT"));
}

#[test]
fn complete_scan_contains_bluetooth_source_status() {
    let report = usb_device_history::collect_scan_report();
    assert!(!report.bluetooth.sources.is_empty());
}
