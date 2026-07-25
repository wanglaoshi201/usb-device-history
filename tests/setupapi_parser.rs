use std::io::Cursor;

use chrono::{Local, TimeZone, Utc};
use usb_device_history::setupapi::parse_setupapi_reader;

/// Windows 真实 setupapi 日志可能使用小写设备实例路径，解析结果仍应保留序列号并统一大写。
#[test]
fn parses_lowercase_usb_device_id() {
    let input = include_str!("fixtures/setupapi-lowercase.log");
    let timestamps = parse_setupapi_reader(Cursor::new(input)).unwrap();

    assert_eq!(timestamps.len(), 1);
    assert!(timestamps.contains_key(r"VID_0781&PID_5591\123456"));
}

/// SetupAPI 的 Section start 是本地时间，存储前必须按本机时区换算为 UTC。
#[test]
fn converts_setupapi_local_time_to_utc() {
    let input = include_str!("fixtures/setupapi-lowercase.log");
    let timestamps = parse_setupapi_reader(Cursor::new(input)).unwrap();
    let expected = Local
        .with_ymd_and_hms(2026, 1, 31, 23, 41, 31)
        .earliest()
        .expect("测试时间在本机时区中应有效")
        .with_timezone(&Utc);

    assert_eq!(timestamps[r"VID_0781&PID_5591\123456"], expected);
}
