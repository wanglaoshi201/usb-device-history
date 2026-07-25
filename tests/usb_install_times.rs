use std::collections::HashMap;

use chrono::{TimeZone, Utc};
use usb_device_history::apply_install_times;
use usb_device_history::device::{DeviceCategory, UsbDevice};

fn device(serial: &str) -> UsbDevice {
    UsbDevice {
        vendor_product: "VID_0781&PID_5591".to_string(),
        serial_number: serial.to_string(),
        friendly_name: None,
        device_desc: None,
        vid: Some("0781".to_string()),
        pid: Some("5591".to_string()),
        vendor_name: None,
        install_time: None,
        install_time_source: None,
        drive_letter: None,
        device_category: DeviceCategory::Storage,
        container_id: None,
        parent_id: None,
        class_guid: None,
    }
}

#[test]
fn attributes_exact_instance_times_without_sharing_vid_pid_fallback() {
    let exact_time = Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap();
    let ambiguous_time = Utc.with_ymd_and_hms(2026, 2, 3, 4, 5, 6).unwrap();
    let mut timestamps = HashMap::new();
    timestamps.insert(r"VID_0781&PID_5591\SERIAL-A".to_string(), exact_time);
    timestamps.insert("VID_0781&PID_5591".to_string(), ambiguous_time);
    let mut devices = vec![device("SERIAL-A"), device("SERIAL-B")];

    apply_install_times(&mut devices, &timestamps, "测试来源");

    assert_eq!(devices[0].install_time, Some(exact_time));
    assert_eq!(devices[1].install_time, None);
}

#[test]
fn permits_vid_pid_fallback_for_one_unambiguous_device() {
    let time = Utc.with_ymd_and_hms(2026, 2, 3, 4, 5, 6).unwrap();
    let timestamps = HashMap::from([("VID_0781&PID_5591".to_string(), time)]);
    let mut devices = vec![device("SERIAL-A")];

    apply_install_times(&mut devices, &timestamps, "测试来源");

    assert_eq!(devices[0].install_time, Some(time));
}
