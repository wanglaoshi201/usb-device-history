use chrono::{TimeZone, Utc};

use crate::usb::model::{
    AssociationConfidence, ConnectionState, EvidenceAction, UsbDeepReport, UsbDeviceProfile,
    UsbEvidenceRecord, UsbTimelineEvent,
};

use super::{
    UsbView, paired_duration_text, sort_indices, sort_unmatched_indices, unmatched_index_at,
};

fn profile(id: usize, name: &str, evidence_count: usize) -> UsbDeviceProfile {
    UsbDeviceProfile {
        id,
        display_name: name.to_string(),
        category: None,
        vendor_name: None,
        vid: None,
        pid: None,
        serial: None,
        device_instances: Vec::new(),
        container_ids: Vec::new(),
        first_seen: None,
        last_seen: None,
        state: ConnectionState::Unknown,
        highest_confidence: AssociationConfidence::Indirect,
        evidence_ids: (1..=evidence_count as u64).collect(),
        conflict: None,
        details: Default::default(),
    }
}

#[test]
fn profile_last_seen_sort_is_chronological_and_deterministic() {
    let older = Utc.with_ymd_and_hms(2026, 7, 1, 0, 0, 0).unwrap();
    let newer = Utc.with_ymd_and_hms(2026, 7, 2, 0, 0, 0).unwrap();
    let mut recent = profile(0, "beta", 10);
    let mut old = profile(1, "Alpha", 2);
    recent.last_seen = Some(newer);
    old.last_seen = Some(older);
    let report = UsbDeepReport {
        profiles: vec![recent, old],
        ..Default::default()
    };
    let mut indices = vec![0, 1];

    sort_indices(&mut indices, UsbView::Profiles, 5, true, &report);
    assert_eq!(indices, vec![1, 0]);

    sort_indices(&mut indices, UsbView::Profiles, 5, false, &report);
    assert_eq!(indices, vec![0, 1]);
}

#[test]
fn profile_text_sort_is_case_insensitive_and_time_sort_keeps_missing_last() {
    let time = Utc.with_ymd_and_hms(2026, 7, 1, 0, 0, 0).unwrap();
    let mut beta = profile(0, "beta", 1);
    let mut alpha = profile(1, "Alpha", 1);
    alpha.last_seen = Some(time);
    beta.last_seen = None;
    let report = UsbDeepReport {
        profiles: vec![beta, alpha],
        ..Default::default()
    };
    let mut indices = vec![0, 1];

    sort_indices(&mut indices, UsbView::Profiles, 0, true, &report);
    assert_eq!(indices, vec![1, 0]);

    sort_indices(&mut indices, UsbView::Profiles, 5, false, &report);
    assert_eq!(indices, vec![1, 0]);
}

#[test]
fn timeline_time_sort_uses_timestamp_and_keeps_missing_time_last() {
    let older = Utc.with_ymd_and_hms(2026, 7, 1, 0, 0, 0).unwrap();
    let newer = Utc.with_ymd_and_hms(2026, 7, 2, 0, 0, 0).unwrap();
    let mut missing = UsbEvidenceRecord::new(EvidenceAction::Seen, None, "s", "missing");
    missing.id = 1;
    let mut recent = UsbEvidenceRecord::new(EvidenceAction::Connected, Some(newer), "s", "newer");
    recent.id = 2;
    let mut old = UsbEvidenceRecord::new(EvidenceAction::Connected, Some(older), "s", "older");
    old.id = 3;
    let report = UsbDeepReport {
        evidence: vec![missing, recent, old],
        timeline: (1..=3)
            .map(|id| UsbTimelineEvent {
                evidence_id: id,
                profile_id: Some(0),
                confidence: Some(AssociationConfidence::Confirmed),
                association_reason: String::new(),
                conflict: None,
                paired_evidence_id: None,
                duration_seconds: None,
            })
            .collect(),
        ..Default::default()
    };
    let mut indices = vec![0, 1, 2];

    sort_indices(&mut indices, UsbView::Timeline, 0, false, &report);
    assert_eq!(indices, vec![1, 2, 0]);
}

#[test]
fn unmatched_sort_uses_its_visible_text_columns() {
    let mut zulu = UsbEvidenceRecord::new(EvidenceAction::Seen, None, "z-source", "z");
    zulu.id = 1;
    let mut alpha = UsbEvidenceRecord::new(EvidenceAction::Seen, None, "A-source", "a");
    alpha.id = 2;
    let report = UsbDeepReport {
        evidence: vec![zulu, alpha],
        timeline: (1..=2)
            .map(|id| UsbTimelineEvent {
                evidence_id: id,
                profile_id: None,
                confidence: None,
                association_reason: String::new(),
                conflict: None,
                paired_evidence_id: None,
                duration_seconds: None,
            })
            .collect(),
        ..Default::default()
    };
    let mut indices = vec![0_u64, 1];

    sort_unmatched_indices(&mut indices, 4, true, &report);
    assert_eq!(indices, vec![1, 0]);

    let mut empty = Vec::new();
    sort_unmatched_indices(&mut empty, 4, true, &report);
    assert!(empty.is_empty());

    let mut out_of_bounds = vec![u64::MAX, 1];
    sort_unmatched_indices(&mut out_of_bounds, 4, true, &report);
    assert_eq!(out_of_bounds, vec![1, u64::MAX]);

    assert_eq!(
        unmatched_index_at(&indices, 0, report.timeline.len()),
        Some(1)
    );
    assert_eq!(unmatched_index_at(&empty, 0, report.timeline.len()), None);
    assert_eq!(
        unmatched_index_at(&out_of_bounds, 1, report.timeline.len()),
        None
    );
}

#[test]
fn paired_duration_is_only_shown_for_direct_paired_disconnect() {
    let disconnected = UsbEvidenceRecord::new(EvidenceAction::Disconnected, None, "s", "event");
    let mut event = UsbTimelineEvent {
        evidence_id: 8,
        profile_id: Some(0),
        confidence: Some(AssociationConfidence::Confirmed),
        association_reason: String::new(),
        conflict: None,
        paired_evidence_id: Some(7),
        duration_seconds: Some(3661),
    };

    assert_eq!(
        paired_duration_text(&disconnected, &event),
        Some("配对连接证据 ID：7\r\n持续时间：1小时 1分 1秒".to_string())
    );

    event.confidence = Some(AssociationConfidence::Indirect);
    assert_eq!(paired_duration_text(&disconnected, &event), None);

    event.confidence = None;
    assert_eq!(paired_duration_text(&disconnected, &event), None);

    event.confidence = Some(AssociationConfidence::High);
    event.profile_id = None;
    assert_eq!(paired_duration_text(&disconnected, &event), None);
}
