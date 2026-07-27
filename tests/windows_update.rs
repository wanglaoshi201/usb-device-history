use chrono::{Datelike, Timelike};
use usb_device_history::app::SourceState;
use usb_device_history::windows_update::{
    UpdateOperation, UpdateResult, collect_windows_updates, ole_date_to_local, operation_from_code,
    result_from_code,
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

#[test]
fn live_update_collection_reports_both_local_sources() {
    let report = collect_windows_updates();
    let names = report
        .sources
        .iter()
        .map(|source| source.name)
        .collect::<Vec<_>>();

    assert!(names.contains(&"Windows Update 本地历史"));
    assert!(names.contains(&"WMI QFE 补丁"));
    assert!(report.sources.iter().all(|source| matches!(
        source.state,
        SourceState::Available
            | SourceState::Empty
            | SourceState::Unavailable
            | SourceState::AccessDenied
            | SourceState::Truncated
            | SourceState::Failed
    )));
}

#[test]
fn complete_scan_keeps_update_results_separate_from_system_items() {
    let report = usb_device_history::collect_scan_report();
    assert_eq!(report.updates.sources.len(), 2);
    assert!(report.system.sources.iter().all(|source| {
        source.name != "Windows Update 本地历史" && source.name != "WMI QFE 补丁"
    }));
}
