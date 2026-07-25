use usb_device_history::eventlog::parse_install_event_xml;

#[test]
fn skips_non_usb_pnp_events_without_marking_the_source_failed() {
    let xml = r#"
        <Event>
          <System><EventID>400</EventID><TimeCreated SystemTime='2026-07-24T01:02:03Z'/></System>
          <EventData><Data Name='DeviceInstanceId'>PCI\VEN_8086&amp;DEV_1234</Data></EventData>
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
