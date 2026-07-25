use std::io;

use usb_device_history::app::{SourceState, SourceStatus};
use usb_device_history::usb::model::{EvidenceAction, UsbEvidenceRecord};
use usb_device_history::usb::{USB_SCAN_STAGES, assemble_evidence};

fn identified(source: &'static str, serial: &str) -> UsbEvidenceRecord {
    UsbEvidenceRecord::new(EvidenceAction::Seen, None, source, source)
        .with_device_instance(format!(r"USB\VID_0781&PID_5591\{serial}"))
}

#[test]
fn failed_collector_keeps_its_records_and_other_sources() {
    let failure = io::Error::other("collector failed after one record");
    let (deep, sources) = assemble_evidence(vec![
        (
            SourceStatus::new("USB 注册表", SourceState::Available),
            vec![identified("注册表", "SERIAL-A")],
        ),
        (
            SourceStatus::from_io_error("SetupAPI", &failure),
            vec![identified("SetupAPI", "SERIAL-B")],
        ),
    ]);

    assert_eq!(deep.evidence.len(), 2);
    assert_eq!(deep.profiles.len(), 2);
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].name, "USB 注册表");
    assert_eq!(sources[1].state, SourceState::Failed);
}

#[test]
fn empty_parts_produce_an_empty_deep_report() {
    let (deep, sources) = assemble_evidence(Vec::new());

    assert!(deep.evidence.is_empty());
    assert!(deep.profiles.is_empty());
    assert!(deep.timeline.is_empty());
    assert!(deep.unmatched_evidence_ids.is_empty());
    assert!(sources.is_empty());
}

#[test]
fn preserves_source_order_and_reports_unmatched_evidence() {
    let unmatched = UsbEvidenceRecord::new(
        EvidenceAction::ShellAccess,
        None,
        "近期快捷方式",
        r"C:\Users\Test\Recent\evidence.lnk",
    );
    let (deep, sources) = assemble_evidence(vec![
        (
            SourceStatus::new("第一来源", SourceState::Empty),
            Vec::new(),
        ),
        (
            SourceStatus::new("第二来源", SourceState::Failed),
            vec![unmatched],
        ),
    ]);

    assert_eq!(
        sources.iter().map(|status| status.name).collect::<Vec<_>>(),
        vec!["第一来源", "第二来源"]
    );
    assert_eq!(deep.evidence.len(), 1);
    assert_eq!(deep.timeline.len(), 1);
    assert_eq!(deep.unmatched_evidence_ids.len(), 1);
}

#[test]
fn exposes_the_exact_usb_progress_sequence() {
    assert_eq!(
        USB_SCAN_STAGES,
        [
            "正在读取 USB 设备注册表……",
            "正在读取 SetupAPI 安装日志……",
            "正在读取 USB 事件日志……",
            "正在读取用户挂载痕迹……",
            "正在读取近期快捷方式……",
            "正在关联 USB 证据……",
        ]
    );
}
