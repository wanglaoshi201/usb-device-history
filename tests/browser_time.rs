use chrono::{TimeZone, Utc};
use usb_device_history::browser::ie::filetime_ticks_to_utc;
use usb_device_history::browser::{chromium_time_to_utc, firefox_time_to_utc, host_from_url};

#[test]
fn converts_chromium_and_firefox_microseconds() {
    let expected = Utc.with_ymd_and_hms(2020, 10, 16, 11, 6, 40).unwrap();
    let unix_micros = expected.timestamp_micros();
    assert_eq!(
        chromium_time_to_utc(unix_micros + 11_644_473_600_000_000),
        Some(expected)
    );
    assert_eq!(firefox_time_to_utc(unix_micros), Some(expected));
}

#[test]
fn converts_ie_filetime_ticks() {
    assert_eq!(
        filetime_ticks_to_utc(116_444_736_000_000_000),
        Some(Utc.timestamp_opt(0, 0).unwrap())
    );
}

#[test]
fn extracts_host_without_mistaking_ports_or_user_info() {
    assert_eq!(
        host_from_url("https://user@example.com:8443/path?q=1"),
        Some("example.com".to_string())
    );
    assert_eq!(
        host_from_url("http://[2001:db8::1]:8080/"),
        Some("2001:db8::1".to_string())
    );
    assert_eq!(host_from_url("file:///C:/test.txt"), None);
}
