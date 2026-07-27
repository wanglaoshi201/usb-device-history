use chrono::{TimeZone, Utc};
use usb_device_history::app::{SourceState, SourceStatus};
use usb_device_history::browser::{
    BrowserRecordState, BrowserScanReport, BrowserVisit, CacheEvidence, VisitOutcome,
};
use usb_device_history::presentation::{browser_row_values, browser_scan_summary};

fn sample_visit() -> BrowserVisit {
    BrowserVisit {
        time: Utc.with_ymd_and_hms(2026, 7, 24, 8, 0, 0).unwrap(),
        browser: "Chrome",
        profile: "Default".to_string(),
        title: Some("示例网站".to_string()),
        domain: Some("example.com".to_string()),
        url: "https://example.com/path".to_string(),
        record_state: BrowserRecordState::HistoryRecorded,
        cache_evidence: CacheEvidence::Present,
        outcome: VisitOutcome::Unknown,
        source_path: Some("C:\\Browser\\History".into()),
    }
}

#[test]
fn formats_browser_history_row() {
    let row = browser_row_values(&sample_visit());
    assert!(row[0].starts_with("2026-07-24 "));
    assert_eq!(row[1], "Chrome");
    assert_eq!(row[2], "Default");
    assert_eq!(row[3], "示例网站");
    assert_eq!(row[4], "example.com");
    assert_eq!(row[5], "https://example.com/path");
    assert_eq!(row[6], "已产生访问记录");
    assert_eq!(row[7], "有缓存证据");
    assert_eq!(row[8], "无法确认");
    assert_eq!(row[9], "C:\\Browser\\History");
}

#[test]
fn browser_summary_always_contains_evidence_warning() {
    let report = BrowserScanReport {
        visits: vec![sample_visit()],
        sources: vec![SourceStatus::new("Chrome 历史", SourceState::Available)],
    };

    let summary = browser_scan_summary(&report);
    assert!(summary.contains("当前已读取 1 条"));
    assert!(summary.contains("不能证明网页已成功加载"));
}

#[test]
fn browser_summary_does_not_present_partial_count_as_total() {
    let report = BrowserScanReport {
        visits: vec![],
        sources: vec![SourceStatus::new("Chrome 历史", SourceState::AccessDenied)],
    };

    let summary = browser_scan_summary(&report);
    assert!(summary.contains("当前已读取 0 条"));
    assert!(summary.contains("无法确认完整总数"));
}
