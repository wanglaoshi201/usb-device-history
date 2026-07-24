use std::io::Cursor;

use usb_device_history::setupapi::parse_setupapi_reader;

/// Windows 真实 setupapi 日志可能使用小写设备实例路径，解析结果仍应统一为大写键。
#[test]
fn parses_lowercase_usb_device_id() {
    let input = include_str!("fixtures/setupapi-lowercase.log");
    let timestamps = parse_setupapi_reader(Cursor::new(input));

    assert_eq!(timestamps.len(), 1);
    assert!(timestamps.contains_key("VID_0781&PID_5591"));
    assert_eq!(
        timestamps["VID_0781&PID_5591"]
            .format("%Y-%m-%d %H:%M:%S")
            .to_string(),
        "2026-01-31 23:41:31"
    );
}
