use chrono::{Datelike, Timelike};
use usb_device_history::windows_update::{
    UpdateOperation, UpdateResult, ole_date_to_local, operation_from_code, result_from_code,
};

#[test]
fn automation_date_converts_without_using_the_scan_time() {
    let value = ole_date_to_local(45_000.5).expect("有效 Automation DATE");
    assert_eq!((value.year(), value.month(), value.day()), (2023, 3, 15));
    assert_eq!((value.hour(), value.minute()), (12, 0));
    assert!(ole_date_to_local(f64::NAN).is_none());
}

#[test]
fn update_codes_have_stable_chinese_meaning() {
    assert_eq!(operation_from_code(1), UpdateOperation::Installation);
    assert_eq!(operation_from_code(2), UpdateOperation::Uninstallation);
    assert_eq!(operation_from_code(99), UpdateOperation::Unknown(99));
    assert_eq!(result_from_code(2), UpdateResult::Succeeded);
    assert_eq!(result_from_code(3), UpdateResult::SucceededWithErrors);
    assert_eq!(result_from_code(99), UpdateResult::Unknown(99));
}
