use usb_device_history::device::{DeviceCategory, UsbDevice};
use usb_device_history::normalize_devices;

fn device(
    vendor_product: &str,
    serial_number: &str,
    friendly_name: &str,
    vid: Option<&str>,
) -> UsbDevice {
    UsbDevice {
        vendor_product: vendor_product.to_owned(),
        serial_number: serial_number.to_owned(),
        friendly_name: Some(friendly_name.to_owned()),
        device_desc: None,
        vid: vid.map(str::to_owned),
        pid: vid.map(|_| "5591".to_owned()),
        vendor_name: None,
        install_time: None,
        install_time_source: None,
        drive_letter: None,
        device_category: DeviceCategory::Storage,
    }
}

#[test]
fn filters_system_usb_interfaces() {
    let devices = vec![
        device("ROOT_HUB30", "ROOT", "USB Root Hub", None),
        device("VID_0781&PID_5591", "SERIAL", "SanDisk Ultra", Some("0781")),
    ];

    let normalized = normalize_devices(devices);

    assert_eq!(normalized.len(), 1);
    assert_eq!(
        normalized[0].friendly_name.as_deref(),
        Some("SanDisk Ultra")
    );
}

#[test]
fn merges_registry_duplicates_by_long_serial_prefix() {
    let full_serial = "0401f51759fee3a2a5379070fa6f14887";
    let prefix_serial = "0401f51759fee3a2a537";
    let devices = vec![
        device("VID_0781&PID_5591", full_serial, "USB Device", Some("0781")),
        device(
            "Disk&Ven_SanDisk",
            prefix_serial,
            "SanDisk Ultra USB Device",
            None,
        ),
    ];

    let normalized = normalize_devices(devices);

    assert_eq!(normalized.len(), 1);
    assert_eq!(normalized[0].vid.as_deref(), Some("0781"));
    assert_eq!(normalized[0].serial_number, full_serial);
    assert_eq!(
        normalized[0].friendly_name.as_deref(),
        Some("SanDisk Ultra USB Device")
    );
}

#[test]
fn keeps_merging_after_the_later_record_is_selected() {
    let full_serial = "0401f51759fee3a2a5379070fa6f14887";
    let prefix_serial = "0401f51759fee3a2a537";
    let devices = vec![
        device("Disk&Ven_SanDisk", prefix_serial, "USB Device", None),
        device(
            "VID_0781&PID_5591",
            full_serial,
            "SanDisk Ultra USB Device",
            Some("0781"),
        ),
        device("Disk&Ven_SanDisk", prefix_serial, "USB Device", None),
    ];

    let normalized = normalize_devices(devices);

    assert_eq!(normalized.len(), 1);
}
