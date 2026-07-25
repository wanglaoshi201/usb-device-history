use std::io::Cursor;

use chrono::{Local, TimeZone, Utc};
use usb_device_history::setupapi::{
    collect_setupapi_evidence_from_dir, parse_setupapi_evidence_reader, parse_setupapi_reader,
};
use usb_device_history::usb::model::EvidenceAction;

struct TempDirectory(std::path::PathBuf);

impl TempDirectory {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "usb-device-history-setupapi-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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

#[test]
fn preserves_each_install_section_for_the_same_usb_instance() {
    let input = include_str!("fixtures/setupapi-multiple.log");
    let evidence =
        parse_setupapi_evidence_reader(Cursor::new(input), r"C:\Windows\INF\setupapi.dev.log")
            .unwrap();

    assert_eq!(evidence.len(), 2);
    assert!(
        evidence
            .iter()
            .all(|record| record.action == EvidenceAction::Installed)
    );
    assert_eq!(
        evidence[0].time,
        Local
            .with_ymd_and_hms(2025, 1, 1, 9, 10, 11)
            .earliest()
            .map(|time| time.with_timezone(&Utc))
    );
    assert_eq!(
        evidence[1].time,
        Local
            .with_ymd_and_hms(2026, 2, 2, 10, 20, 30)
            .earliest()
            .map(|time| time.with_timezone(&Utc))
    );
    assert_eq!(
        evidence[0].original_time.as_deref(),
        Some("2025/01/01 09:10:11.000")
    );
    assert_eq!(
        evidence[1].original_time.as_deref(),
        Some("2026/02/02 10:20:30.000")
    );
    assert!(
        evidence
            .iter()
            .all(|record| record.device_instance.as_deref()
                == Some(r"usb\vid_0781&pid_5591\SERIAL-A"))
    );
    assert!(
        evidence
            .iter()
            .all(|record| record.source_locator == r"C:\Windows\INF\setupapi.dev.log")
    );
    assert!(
        evidence
            .iter()
            .all(|record| record.source_name == "SetupAPI 设备安装日志")
    );
    assert_eq!(evidence[0].vid.as_deref(), Some("0781"));
    assert_eq!(evidence[0].pid.as_deref(), Some("5591"));
    assert_eq!(evidence[0].serial.as_deref(), Some("SERIAL-A"));

    let timestamps = parse_setupapi_reader(Cursor::new(input)).unwrap();
    assert_eq!(
        timestamps[r"VID_0781&PID_5591\SERIAL-A"],
        evidence[1].time.unwrap()
    );
}

#[test]
fn preserves_complete_usbstor_identity() {
    let input = include_str!("fixtures/setupapi-usbstor.log");
    let evidence =
        parse_setupapi_evidence_reader(Cursor::new(input), "setupapi-usbstor.log").unwrap();

    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].action, EvidenceAction::Installed);
    assert_eq!(evidence[0].serial.as_deref(), Some("SERIAL-A&0"));
    assert_eq!(
        evidence[0].storage_id.as_deref(),
        Some(r"USBSTOR\Disk&Ven_SanDisk&Prod_Ultra&Rev_1.00\SERIAL-A&0")
    );
}

#[test]
fn parses_usb_section_after_non_utf8_ansi_bytes() {
    let mut input = b"local device name: ".to_vec();
    input.extend_from_slice(&[0xff, 0xfe, b'\n']);
    input.extend_from_slice(include_bytes!("fixtures/setupapi-usbstor.log"));

    let evidence = parse_setupapi_evidence_reader(Cursor::new(input), "ansi.log").unwrap();

    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].serial.as_deref(), Some("SERIAL-A&0"));
}

#[test]
fn ignores_non_usb_and_invalid_install_sections() {
    let input = "\
>>>  [Device Install (Hardware initiated) - PCI\\VEN_1234\\INSTANCE]\n\
>>>  Section start 2026/03/03 11:22:33.000\n\
>>>  [Device Install (Hardware initiated) - USB\\VID_0781&PID_5591\\SERIAL-A]\n\
>>>  Section start invalid-time\n";

    let evidence = parse_setupapi_evidence_reader(Cursor::new(input), "fixture.log").unwrap();

    assert!(evidence.is_empty());
}

#[test]
fn does_not_carry_a_usb_instance_across_another_section_header() {
    let input = "\
>>>  [Device Install (Hardware initiated) - USB\\VID_0781&PID_5591\\SERIAL-A]\n\
>>>  [Driver Install (Add Service) - disk.inf\n\
>>>  Section start 2026/03/03 11:22:33.000\n";

    let evidence = parse_setupapi_evidence_reader(Cursor::new(input), "fixture.log").unwrap();

    assert!(evidence.is_empty());
}

#[test]
fn missing_main_log_does_not_discard_rotated_log_evidence() {
    let directory = TempDirectory::new("missing-main");
    std::fs::write(
        directory.0.join("setupapi.dev.log.1"),
        include_str!("fixtures/setupapi-usbstor.log"),
    )
    .unwrap();
    std::fs::write(directory.0.join("setupapi.log"), "ignored").unwrap();

    let report = collect_setupapi_evidence_from_dir(&directory.0);

    assert_eq!(report.evidence.len(), 1);
    assert_eq!(report.sources.len(), 2);
    assert!(
        report.sources[0]
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("setupapi.dev.log"))
    );
    assert!(
        report.evidence[0]
            .source_locator
            .ends_with("setupapi.dev.log.1")
    );
}

#[test]
fn ansi_bytes_do_not_mark_a_setupapi_log_corrupt() {
    let directory = TempDirectory::new("ansi");
    let mut input = vec![0xff, 0xfe, b'\n'];
    input.extend_from_slice(include_bytes!("fixtures/setupapi-usbstor.log"));
    std::fs::write(directory.0.join("setupapi.dev.log"), input).unwrap();

    let report = collect_setupapi_evidence_from_dir(&directory.0);

    assert_eq!(report.evidence.len(), 1);
    assert_eq!(report.sources.len(), 1);
    assert_eq!(
        report.sources[0].state,
        usb_device_history::app::SourceState::Available
    );
}

#[test]
fn reports_directory_enumeration_and_main_file_errors() {
    let directory = TempDirectory::new("missing-directory");
    std::fs::remove_dir_all(&directory.0).unwrap();

    let report = collect_setupapi_evidence_from_dir(&directory.0);

    assert!(report.evidence.is_empty());
    assert_eq!(report.sources.len(), 2);
    assert!(
        report
            .sources
            .iter()
            .all(|status| status.state == usb_device_history::app::SourceState::Unavailable)
    );
    assert!(report.sources.iter().all(|status| {
        status
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains(directory.0.to_string_lossy().as_ref()))
    }));
}

#[test]
fn collects_only_setupapi_main_and_rotated_files_in_stable_order() {
    let directory = TempDirectory::new("sort");
    for name in [
        "setupapi.dev.log.2",
        "setupapi.log",
        "setupapi.dev.log",
        "setupapi.dev.log.10",
    ] {
        std::fs::write(
            directory.0.join(name),
            include_str!("fixtures/setupapi-usbstor.log"),
        )
        .unwrap();
    }

    let report = collect_setupapi_evidence_from_dir(&directory.0);
    let names: Vec<_> = report
        .evidence
        .iter()
        .map(|record| {
            std::path::Path::new(&record.source_locator)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();

    assert_eq!(
        names,
        [
            "setupapi.dev.log",
            "setupapi.dev.log.10",
            "setupapi.dev.log.2"
        ]
    );
    assert_eq!(report.sources.len(), 3);
}
