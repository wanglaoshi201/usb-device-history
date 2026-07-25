use chrono::{TimeZone, Utc};
use usb_device_history::eventlog::{parse_install_event_xml, parse_usb_event_xml};
use usb_device_history::usb::model::EvidenceAction;

const DRIVER_CHANNEL: &str = "Microsoft-Windows-DriverFrameworks-UserMode/Operational";

#[test]
fn parses_structured_connected_usb_event() {
    let record = parse_usb_event_xml(
        DRIVER_CHANNEL,
        include_str!("fixtures/usb-event-connected.xml"),
    )
    .unwrap()
    .unwrap();

    assert_eq!(record.action, EvidenceAction::Connected);
    assert_eq!(
        record.source_name,
        "Microsoft-Windows-DriverFrameworks-UserMode"
    );
    assert_eq!(record.source_record_id.as_deref(), Some("42"));
    assert_eq!(record.source_locator, DRIVER_CHANNEL);
    assert_eq!(
        record.device_instance.as_deref(),
        Some(r"USB\VID_0781&PID_5591\SERIAL-A")
    );
    assert_eq!(record.vid.as_deref(), Some("0781"));
    assert_eq!(record.pid.as_deref(), Some("5591"));
    assert_eq!(record.serial.as_deref(), Some("SERIAL-A"));
    assert_eq!(
        record.original_time.as_deref(),
        Some("2026-07-25T01:02:03Z")
    );
    assert_eq!(
        record.time,
        Some(Utc.with_ymd_and_hms(2026, 7, 25, 1, 2, 3).unwrap())
    );
    assert!(record.raw_fields.contains(&(
        "Provider".to_string(),
        "Microsoft-Windows-DriverFrameworks-UserMode".to_string()
    )));
    assert!(
        record
            .raw_fields
            .contains(&("EventID".to_string(), "2003".to_string()))
    );
    assert!(record.raw_fields.contains(&(
        "DeviceInstanceId".to_string(),
        r"USB\VID_0781&PID_5591\SERIAL-A".to_string()
    )));
}

#[test]
fn skips_structured_non_usb_event_before_validating_time() {
    assert!(
        parse_usb_event_xml("System", include_str!("fixtures/non-usb-event.xml"))
            .unwrap()
            .is_none()
    );

    let invalid_time = r#"
        <Event><System><TimeCreated SystemTime='not-a-time'/></System>
        <EventData><Data Name='DeviceInstanceId'>PCI\VEN_8086</Data></EventData></Event>
    "#;
    assert!(
        parse_usb_event_xml("System", invalid_time)
            .unwrap()
            .is_none()
    );
}

#[test]
fn classifies_only_explicit_action_values() {
    for (action, expected) in [
        ("Arrival", EvidenceAction::Connected),
        ("Disconnected", EvidenceAction::Disconnected),
        ("Removal", EvidenceAction::Disconnected),
        ("Other", EvidenceAction::Seen),
    ] {
        let xml = format!(
            r#"<Event><System><Provider Name='Microsoft-Windows-Kernel-PnP'/>
            <EventID>219</EventID><EventRecordID>1</EventRecordID>
            <TimeCreated SystemTime='2026-07-25T01:02:03Z'/></System>
            <EventData><Data Name='DeviceId'>USB\VID_1234&amp;PID_5678\SERIAL</Data>
            <Data Name='Action'>{action}</Data></EventData></Event>"#
        );
        assert_eq!(
            parse_usb_event_xml("System", &xml).unwrap().unwrap().action,
            expected
        );
    }

    for (provider, event_id) in [
        ("Microsoft-Windows-DriverFrameworks-UserMode", 2003),
        ("Microsoft-Windows-Kernel-PnP", 400),
        ("Microsoft-Windows-Kernel-PnP", 219),
    ] {
        let xml = format!(
            r#"<Event><System><Provider Name="{provider}"/><EventID>{event_id}</EventID>
            <TimeCreated SystemTime="2026-07-25T01:02:03Z"/></System>
            <EventData><Data Name="InstanceId">USB\VID_1234&amp;PID_5678\SERIAL</Data>
            </EventData></Event>"#
        );
        assert_eq!(
            parse_usb_event_xml("System", &xml).unwrap().unwrap().action,
            EvidenceAction::Seen
        );
    }
}

#[test]
fn maps_usbstor_identity_without_fabricating_device_instance() {
    let xml = r#"
        <Event><System><Provider Name='Microsoft-Windows-Kernel-PnP'/>
        <EventID>400</EventID><TimeCreated SystemTime='2026-07-25T01:02:03Z'/></System>
        <EventData><Data Name='DeviceInstancePath'>USBSTOR\Disk&amp;Ven_SanDisk&amp;Prod_Ultra\SERIAL-A&amp;0</Data>
        </EventData></Event>
    "#;
    let record = parse_usb_event_xml("System", xml).unwrap().unwrap();

    assert_eq!(record.device_instance, None);
    assert_eq!(
        record.storage_id.as_deref(),
        Some(r"USBSTOR\Disk&Ven_SanDisk&Prod_Ultra\SERIAL-A&0")
    );
}

#[test]
fn reads_only_system_and_event_data_scopes_without_attribute_spoofing() {
    let xml = r#"
        <Event>
          <UserData>
            <Provider Name='Fake-Provider'/>
            <EventID>999</EventID>
            <EventRecordID>999</EventRecordID>
            <TimeCreated SystemTime='not-a-time'/>
            <Data Name='DeviceInstanceId'>USB\VID_9999&amp;PID_9999\FAKE</Data>
            <Data Name='Action'>Disconnected</Data>
          </UserData>
          <System>
            <Provider Name="Real-Provider"/>
            <EventID>2003</EventID>
            <EventRecordID>42</EventRecordID>
            <TimeCreated SystemTime="2026-07-25T01:02:03Z"/>
          </System>
          <EventData>
            <Data Name="DeviceInstanceId">USB\VID_0781&amp;PID_5591\SERIAL-A</Data>
            <Data Hint="decoy Name='Action'" Name="Note">Disconnected</Data>
            <Data Name="Action">Connected</Data>
          </EventData>
          <EventID>777</EventID>
        </Event>
    "#;
    let record = parse_usb_event_xml(DRIVER_CHANNEL, xml).unwrap().unwrap();

    assert_eq!(record.source_name, "Real-Provider");
    assert_eq!(record.source_record_id.as_deref(), Some("42"));
    assert_eq!(record.action, EvidenceAction::Connected);
    assert_eq!(record.vid.as_deref(), Some("0781"));
    assert_eq!(record.pid.as_deref(), Some("5591"));
    assert!(record.raw_fields.contains(&(
        "DeviceInstanceId".to_string(),
        r"USB\VID_0781&PID_5591\SERIAL-A".to_string()
    )));
    assert!(!record.raw_fields.iter().any(|(_, value)| value == "FAKE"));
}

#[test]
fn legacy_key_is_case_insensitive_and_normalized_to_uppercase() {
    let xml = r#"
        <Event><System><TimeCreated SystemTime='2026-07-25T01:02:03Z'/></System>
        <EventData><Data Name='DeviceInstanceId'>Usb\Vid_0781&amp;Pid_5591\Serial-A</Data>
        </EventData></Event>
    "#;

    assert_eq!(
        parse_install_event_xml(xml).unwrap().unwrap().0,
        r"VID_0781&PID_5591\SERIAL-A"
    );
}

#[test]
fn skips_non_usb_identity_that_only_contains_vid_pid() {
    let xml = r#"
        <Event><System><Provider Name='Microsoft-Windows-Kernel-PnP'/>
        <EventID>400</EventID><TimeCreated SystemTime='2026-07-25T01:02:03Z'/></System>
        <EventData><Data Name='DeviceInstanceId'>HID\VID_1234&amp;PID_5678\X</Data>
        </EventData></Event>
    "#;

    assert!(parse_usb_event_xml("System", xml).unwrap().is_none());
}

#[test]
fn rejects_usb_event_without_identity_or_valid_system_time() {
    let missing_identity = r#"
        <Event><System><Provider Name='Microsoft-Windows-DriverFrameworks-UserMode'/>
        <EventID>2003</EventID><TimeCreated SystemTime='2026-07-25T01:02:03Z'/></System>
        <EventData><Data Name='Message'>Device changed</Data></EventData></Event>
    "#;
    assert_eq!(
        parse_usb_event_xml("System", missing_identity)
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::InvalidData
    );

    let invalid_time = r#"
        <Event><System><TimeCreated SystemTime='not-a-time'/></System>
        <EventData><Data Name='DeviceInstanceId'>USB\VID_1234&amp;PID_5678\SERIAL</Data>
        </EventData></Event>
    "#;
    assert_eq!(
        parse_usb_event_xml("System", invalid_time)
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::InvalidData
    );

    let malformed_identity = r#"
        <Event><System><EventID>2003</EventID>
        <TimeCreated SystemTime='2026-07-25T01:02:03Z'/></System>
        <EventData><Data Name='DeviceInstanceId'>USB device without instance path</Data>
        </EventData></Event>
    "#;
    assert_eq!(
        parse_usb_event_xml(DRIVER_CHANNEL, malformed_identity)
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::InvalidData
    );
}

#[test]
fn skips_non_usb_pnp_events_without_marking_the_source_failed() {
    let xml = r#"
        <Event>
          <System><EventID>400</EventID><TimeCreated SystemTime='2026-07-24T01:02:03Z'/></System>
          <EventData>
            <Data Name='DeviceInstanceId'>PCI\VEN_8086&amp;DEV_1234</Data>
            <Data Name='Message'>USB controller related text</Data>
          </EventData>
        </Event>
    "#;

    assert!(parse_install_event_xml(xml).unwrap().is_none());
}

#[test]
fn keeps_usb_instance_and_requires_a_valid_time() {
    let xml = r#"
        <Event>
          <System><EventID>400</EventID><TimeCreated SystemTime='2026-07-24T01:02:03Z'/></System>
          <EventData><Data Name='DeviceInstanceId'>USB\VID_0781&amp;PID_5591\SERIAL-A</Data></EventData>
        </Event>
    "#;
    let parsed = parse_install_event_xml(xml).unwrap().unwrap();
    assert_eq!(parsed.0, r"VID_0781&PID_5591\SERIAL-A");

    let missing_time = r#"<Event><Data>USB\VID_0781&amp;PID_5591\SERIAL-A</Data></Event>"#;
    assert!(parse_install_event_xml(missing_time).is_err());
}
