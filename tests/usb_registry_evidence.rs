use usb_device_history::device::UsbDevice;
use usb_device_history::mounted::{
    MountedDeviceRecord, decode_mounted_device_path_with_warning, mounted_record_to_evidence,
};
use usb_device_history::registry::{device_to_evidence, is_usb_registry_identity};
use usb_device_history::usb::model::EvidenceAction;

#[test]
fn converts_registry_inventory_without_inventing_time() {
    let device = UsbDevice::from_parts_for_evidence(
        "VID_0781&PID_5591".to_string(),
        "SERIAL-A".to_string(),
        Some("测试U盘".to_string()),
    );

    let evidence = device_to_evidence(&device);

    assert_eq!(evidence.action, EvidenceAction::Seen);
    assert_eq!(evidence.time, None);
    assert_eq!(evidence.serial.as_deref(), Some("SERIAL-A"));
    assert_eq!(evidence.vid.as_deref(), Some("0781"));
    assert_eq!(evidence.pid.as_deref(), Some("5591"));
    assert_eq!(
        evidence.device_instance.as_deref(),
        Some(r"USB\VID_0781&PID_5591\SERIAL-A")
    );
    assert_eq!(evidence.source_name, "USB 设备注册表库存");
    assert_eq!(
        evidence.source_locator,
        r"HKLM\SYSTEM\CurrentControlSet\Enum\USB\VID_0781&PID_5591\SERIAL-A"
    );
    for field in ["设备名称", "设备类别", "VID 注册厂商", "注册表设备类型"] {
        assert!(
            evidence.raw_fields.iter().any(|(name, _)| name == field),
            "缺少原始字段：{field}"
        );
    }
}

#[test]
fn converts_usbstor_inventory_without_faking_a_usb_instance() {
    let device = UsbDevice::from_parts_for_evidence(
        "Disk&Ven_SanDisk&Prod_Ultra&Rev_1.00".to_string(),
        "SERIAL-A".to_string(),
        Some("SanDisk Ultra".to_string()),
    );

    let evidence = device_to_evidence(&device);

    assert_eq!(evidence.device_instance, None);
    assert_eq!(
        evidence.storage_id.as_deref(),
        Some(r"USBSTOR\Disk&Ven_SanDisk&Prod_Ultra&Rev_1.00\SERIAL-A")
    );
    assert_eq!(
        evidence.source_locator,
        r"HKLM\SYSTEM\CurrentControlSet\Enum\USBSTOR\Disk&Ven_SanDisk&Prod_Ultra&Rev_1.00\SERIAL-A"
    );
}

#[test]
fn empty_serial_does_not_create_a_false_strong_identity() {
    let device =
        UsbDevice::from_parts_for_evidence("VID_0781&PID_5591".to_string(), " ".to_string(), None);

    let evidence = device_to_evidence(&device);

    assert_eq!(evidence.serial, None);
    assert_eq!(evidence.device_instance, None);
}

#[test]
fn usb_registry_identity_requires_a_structural_marker() {
    for identity in [
        r"##?#USBSTOR#Disk&Ven_SanDisk&Prod_Ultra#SERIAL-A",
        r"SWD\WPDBUSENUM\_??_USBSTOR#Disk&Ven_SanDisk#SERIAL-A",
        r"usb\vid_0781&pid_5591\serial-a",
    ] {
        assert!(is_usb_registry_identity(identity), "{identity}");
    }

    assert!(!is_usb_registry_identity(
        r"PCI\VEN_8086&DEV_1234\USB-CONTROLLER"
    ));
    assert!(!is_usb_registry_identity("ordinary usb description"));
}

#[test]
fn decodes_utf16le_mounted_device_and_converts_usb_evidence() {
    let path =
        r"\??\USBSTOR#Disk&Ven_SanDisk&Prod_Ultra#SERIAL-A#{53f56307-b6bf-11d0-94f2-00a0c91efb8b}";
    let mut raw_value: Vec<u8> = path.encode_utf16().flat_map(u16::to_le_bytes).collect();
    raw_value.extend_from_slice(&[0, 0]);

    let (decoded, warning) = decode_mounted_device_path_with_warning(&raw_value);
    let record = MountedDeviceRecord {
        raw_value,
        device_path: decoded,
        drive_letter: "E:".to_string(),
        warning,
    };
    let evidence = mounted_record_to_evidence(&record).expect("USB 路径应生成证据");

    assert_eq!(evidence.action, EvidenceAction::Mounted);
    assert_eq!(evidence.time, None);
    assert_eq!(evidence.drive_letter.as_deref(), Some("E:"));
    assert_eq!(evidence.serial.as_deref(), Some("SERIAL-A"));
    assert_eq!(evidence.device_instance, None);
    assert_eq!(
        evidence.storage_id.as_deref(),
        Some(r"USBSTOR\Disk&Ven_SanDisk&Prod_Ultra\SERIAL-A")
    );
    assert_eq!(evidence.warning, None);
    assert_eq!(evidence.source_name, "MountedDevices");
    assert_eq!(evidence.source_locator, r"HKLM\SYSTEM\MountedDevices");
    assert!(
        evidence
            .raw_fields
            .iter()
            .any(|(name, value)| name == "解码路径" && value == path)
    );
}

#[test]
fn odd_utf16_tail_keeps_usb_path_and_propagates_warning() {
    let path = r"\??\USBSTOR#Disk&Ven_SanDisk&Prod_Ultra#SERIAL-A";
    let mut raw_value: Vec<u8> = path.encode_utf16().flat_map(u16::to_le_bytes).collect();
    raw_value.push(0x7f);

    let (device_path, warning) = decode_mounted_device_path_with_warning(&raw_value);
    let record = MountedDeviceRecord {
        raw_value,
        device_path,
        drive_letter: "E:".to_string(),
        warning,
    };
    let evidence = mounted_record_to_evidence(&record).expect("奇数尾字节不应丢失 USBSTOR 路径");

    assert_eq!(
        evidence.storage_id.as_deref(),
        Some(r"USBSTOR\Disk&Ven_SanDisk&Prod_Ultra\SERIAL-A")
    );
    assert!(
        evidence
            .warning
            .as_deref()
            .is_some_and(|warning| warning.contains("奇数"))
    );
}

#[test]
fn invalid_utf16_surrogate_is_lossy_without_panicking() {
    let path = r"\??\USBSTOR#Disk&Ven_SanDisk#SERIAL-A";
    let mut units = vec![0xd800];
    units.extend(path.encode_utf16());
    let raw_value: Vec<u8> = units.into_iter().flat_map(u16::to_le_bytes).collect();

    let (decoded, warning) = decode_mounted_device_path_with_warning(&raw_value);

    assert!(decoded.contains('\u{fffd}'));
    assert!(decoded.contains("USBSTOR"));
    assert!(warning.is_some());
}

#[test]
fn mounted_usb_instance_and_usbstor_identity_are_mutually_exclusive() {
    let usb = MountedDeviceRecord {
        raw_value: Vec::new(),
        device_path: r"USB\VID_0781&PID_5591\SERIAL-A".to_string(),
        drive_letter: "F:".to_string(),
        warning: None,
    };
    let usb_evidence = mounted_record_to_evidence(&usb).expect("USB 实例应生成证据");
    assert_eq!(
        usb_evidence.device_instance.as_deref(),
        Some(r"USB\VID_0781&PID_5591\SERIAL-A")
    );
    assert_eq!(usb_evidence.storage_id, None);

    let generated = MountedDeviceRecord {
        raw_value: Vec::new(),
        device_path: r"\??\USBSTOR#Disk&Ven_Test#6&2B123ABC&0&3".to_string(),
        drive_letter: "G:".to_string(),
        warning: None,
    };
    let generated_evidence =
        mounted_record_to_evidence(&generated).expect("USBSTOR 实例应生成证据");
    assert_eq!(generated_evidence.serial, None);
    assert_eq!(generated_evidence.device_instance, None);
    assert_eq!(
        generated_evidence.storage_id.as_deref(),
        Some(r"USBSTOR\Disk&Ven_Test\6&2B123ABC&0&3")
    );
}

#[test]
fn non_usb_mounted_path_does_not_create_evidence() {
    let record = MountedDeviceRecord {
        raw_value: Vec::new(),
        device_path: r"\??\Volume{01234567-89ab-cdef-0123-456789abcdef}".to_string(),
        drive_letter: "C:".to_string(),
        warning: None,
    };

    assert!(mounted_record_to_evidence(&record).is_none());
}
