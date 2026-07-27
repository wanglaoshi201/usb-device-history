use chrono::{NaiveDate, TimeZone, Utc};
use usb_device_history::browser::{BrowserRecordState, BrowserVisit, CacheEvidence, VisitOutcome};
use usb_device_history::filter::HistoryFilter;

fn visit() -> BrowserVisit {
    BrowserVisit {
        time: Utc.with_ymd_and_hms(2026, 7, 24, 8, 0, 0).unwrap(),
        browser: "Chrome",
        profile: "Default".to_string(),
        title: Some("案件查询页面".to_string()),
        domain: Some("example.com".to_string()),
        url: "https://example.com/case/1".to_string(),
        record_state: BrowserRecordState::HistoryRecorded,
        cache_evidence: CacheEvidence::Unknown,
        outcome: VisitOutcome::Unknown,
        source_path: None,
    }
}

#[test]
fn parses_inclusive_date_range_and_rejects_reversed_dates() {
    let filter = HistoryFilter::parse("", "2026-07-01", "2026-07-31").unwrap();
    assert_eq!(
        filter.from,
        Some(NaiveDate::from_ymd_opt(2026, 7, 1).unwrap())
    );
    assert!(HistoryFilter::parse("", "2026-08-01", "2026-07-01").is_err());
    assert!(HistoryFilter::parse("", "2026/07/01", "").is_err());
}

#[test]
fn matches_browser_title_domain_url_and_date() {
    assert!(
        HistoryFilter::parse("案件", "", "")
            .unwrap()
            .matches_browser(&visit())
    );
    assert!(
        HistoryFilter::parse("EXAMPLE.COM", "", "")
            .unwrap()
            .matches_browser(&visit())
    );
    assert!(
        HistoryFilter::parse("/case/1", "", "")
            .unwrap()
            .matches_browser(&visit())
    );
    assert!(
        !HistoryFilter::parse("", "2026-07-25", "")
            .unwrap()
            .matches_browser(&visit())
    );
}
