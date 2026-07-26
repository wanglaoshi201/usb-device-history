use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{TimeZone, Utc};
use usb_device_history::ScanReport;
use usb_device_history::app::{ScanMessage, SourceState, SourceStatus, scan_message_from_result};
use usb_device_history::usb::model::{EvidenceAction, UsbEvidenceRecord};
use usb_device_history::usb::shell_links::recent_directories;
use usb_device_history::usb::user_artifacts::UserProfile;
use usb_device_history::usb::{USB_SCAN_STAGES, assemble_evidence, setupapi_install_times};

fn identified(source: &'static str, serial: &str) -> UsbEvidenceRecord {
    UsbEvidenceRecord::new(EvidenceAction::Seen, None, source, source)
        .with_device_instance(format!(r"USB\VID_0781&PID_5591\{serial}"))
}

fn user(name: &str, sid: &str, path: &str) -> UserProfile {
    UserProfile {
        sid: sid.to_string(),
        name: name.to_string(),
        profile_path: path.into(),
    }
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
    assert!(deep.profiles.is_empty());
    assert_eq!(deep.unmatched_evidence_ids, vec![1, 2]);
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].name, "USB 注册表");
    assert_eq!(sources[1].state, SourceState::Failed);
}

#[test]
fn permission_scope_and_one_denied_user_remain_isolated_during_assembly() {
    let current = user("Alice", "S-1-5-21-100", r"C:\Users\Alice");
    let discovered = vec![
        user("Carol", "S-1-5-21-300", r"C:\Users\Carol"),
        user("Bob", "S-1-5-21-200", r"C:\Users\Bob"),
    ];

    let ordinary = recent_directories(false, current.clone(), discovered.clone());
    let all_users = recent_directories(true, current, discovered);
    assert_eq!(ordinary.len(), 1);
    assert!(ordinary[0].1.starts_with(r"C:\Users\Alice"));
    assert_eq!(all_users.len(), 3);
    assert!(
        all_users
            .iter()
            .any(|(_, path)| path.starts_with(r"C:\Users\Bob"))
    );
    assert!(
        all_users
            .iter()
            .any(|(_, path)| path.starts_with(r"C:\Users\Carol"))
    );

    let (deep, sources) = assemble_evidence(vec![
        (
            SourceStatus::new("Alice MountPoints2", SourceState::Available),
            vec![identified("Alice MountPoints2", "SERIAL-A")],
        ),
        (
            SourceStatus::new("Bob MountPoints2", SourceState::AccessDenied),
            Vec::new(),
        ),
        (
            SourceStatus::new("USB 事件日志", SourceState::Available),
            vec![identified("USB 事件日志", "SERIAL-B")],
        ),
    ]);

    assert_eq!(deep.evidence.len(), 2);
    assert_eq!(sources.len(), 3);
    assert_eq!(sources[1].state, SourceState::AccessDenied);
    assert_eq!(sources[2].state, SourceState::Available);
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
            "正在枚举当前在线 USB 设备……",
            "正在读取 USB 设备注册表……",
            "正在读取 SetupAPI 安装日志……",
            "正在读取 USB 事件日志……",
            "正在读取用户挂载痕迹……",
            "正在读取近期快捷方式……",
            "正在关联 USB 证据……",
        ]
    );
}

#[test]
fn setupapi_install_time_keeps_the_latest_value_in_any_input_order() {
    let older = Utc.with_ymd_and_hms(2025, 1, 2, 3, 4, 5).unwrap();
    let newer = Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap();
    let record = |time| {
        UsbEvidenceRecord::new(
            EvidenceAction::Installed,
            Some(time),
            "SetupAPI 设备安装日志",
            r"C:\Windows\INF\setupapi.dev.log",
        )
        .with_device_instance(r"usb\vid_0781&pid_5591\serial-a")
    };

    for records in [
        vec![record(newer), record(older)],
        vec![record(older), record(newer)],
    ] {
        assert_eq!(
            setupapi_install_times(&records)
                .get(r"VID_0781&PID_5591\SERIAL-A")
                .copied(),
            Some(newer)
        );
    }
}

#[test]
fn panicked_scan_becomes_a_terminal_failure_message() {
    struct PanicPayload(Arc<AtomicBool>);
    impl Drop for PanicPayload {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let dropped = Arc::new(AtomicBool::new(false));
    let panic: std::thread::Result<ScanReport> = Err(Box::new(PanicPayload(dropped.clone())));

    assert!(matches!(
        scan_message_from_result(panic),
        ScanMessage::Failed("扫描线程异常中止，未生成完整报告。")
    ));
    assert!(dropped.load(Ordering::SeqCst));
}
