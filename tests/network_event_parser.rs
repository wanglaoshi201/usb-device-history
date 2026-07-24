use usb_device_history::network::{
    NETWORK_PROFILE_CHANNEL, NLA_CHANNEL, NetworkAction, NetworkKind, WLAN_CHANNEL,
    parse_network_event_xml,
};

#[test]
fn parses_wireless_connection_and_failure_details() {
    let connected = r#"
        <Event><System><EventID>8001</EventID>
        <TimeCreated SystemTime='2026-07-24T10:58:22.5969919Z'/></System>
        <EventData>
        <Data Name='InterfaceGuid'>{wifi-guid}</Data>
        <Data Name='InterfaceDescription'>Intel Wi-Fi</Data>
        <Data Name='SSID'>办公室&amp;访客</Data>
        </EventData></Event>"#;
    let failed = r#"
        <Event><System><EventID>8002</EventID>
        <TimeCreated SystemTime="2026-07-22T04:22:47.9817171Z"/></System>
        <EventData>
        <Data Name="SSID">测试网络</Data>
        <Data Name="FailureReason">无可见接入点</Data>
        <Data Name="ReasonCode">229396</Data>
        </EventData></Event>"#;

    let connected = parse_network_event_xml(WLAN_CHANNEL, connected).unwrap();
    assert_eq!(connected.kind, NetworkKind::Wireless);
    assert_eq!(connected.action, NetworkAction::Connected);
    assert_eq!(connected.network_name.as_deref(), Some("办公室&访客"));
    assert_eq!(connected.adapter_name.as_deref(), Some("Intel Wi-Fi"));

    let failed = parse_network_event_xml(WLAN_CHANNEL, failed).unwrap();
    assert_eq!(failed.action, NetworkAction::Failed);
    assert_eq!(failed.reason.as_deref(), Some("无可见接入点"));
    assert_eq!(failed.reason_code.as_deref(), Some("229396"));
}

#[test]
fn parses_network_profile_without_claiming_it_is_definitely_wired() {
    let xml = r#"
        <Event><System><EventID>10000</EventID>
        <TimeCreated SystemTime='2024-01-02T03:04:05Z'/></System>
        <EventData>
        <Data Name='Name'>公司网络</Data>
        <Data Name='Description'>Intel Ethernet</Data>
        <Data Name='Guid'>{profile-guid}</Data>
        </EventData></Event>"#;

    let event = parse_network_event_xml(NETWORK_PROFILE_CHANNEL, xml).unwrap();
    assert_eq!(event.kind, NetworkKind::WiredOrSystem);
    assert_eq!(event.action, NetworkAction::Connected);
    assert_eq!(event.network_name.as_deref(), Some("公司网络"));
    assert_eq!(event.interface_guid.as_deref(), Some("{profile-guid}"));
}

#[test]
fn parses_nla_gateway_failure() {
    let xml = r#"
        <Event><System><EventID>4205</EventID>
        <TimeCreated SystemTime='2026-07-21T10:06:18.0773849Z'/></System>
        <EventData>
        <Data Name='InterfaceGuid'>{interface-guid}</Data>
        <Data Name='GatewayIpAddress'>192.0.2.1</Data>
        <Data Name='ErrorCode'>67</Data>
        </EventData></Event>"#;

    let event = parse_network_event_xml(NLA_CHANNEL, xml).unwrap();
    assert_eq!(event.kind, NetworkKind::System);
    assert_eq!(event.action, NetworkAction::Failed);
    assert_eq!(event.network_name.as_deref(), Some("192.0.2.1"));
    assert_eq!(event.reason_code.as_deref(), Some("67"));
}
