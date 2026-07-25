use std::io;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use usb_device_history::app::SourceState;
use usb_device_history::usb::correlate::correlate_evidence;
use usb_device_history::usb::model::{AssociationConfidence, EvidenceAction};
use usb_device_history::usb::shell_links::{
    ShellLinkUserScan, collect_recent_shell_evidence, drive_letter_from_target,
    io_error_kind_from_hresult, read_recent_candidates, recent_directories,
    select_newest_candidates, shell_target_to_evidence,
};
use usb_device_history::usb::user_artifacts::UserProfile;

#[test]
fn accepts_only_absolute_local_drive_targets() {
    assert_eq!(
        drive_letter_from_target(r"E:\Evidence\report.docx").as_deref(),
        Some("E:")
    );
    assert_eq!(
        drive_letter_from_target("c:/Users/Test/report.docx").as_deref(),
        Some("C:")
    );
    assert_eq!(drive_letter_from_target(r"\\server\share\a.docx"), None);
    assert_eq!(drive_letter_from_target(r"E:relative.txt"), None);
    assert_eq!(drive_letter_from_target(r"\rooted.txt"), None);
    assert_eq!(drive_letter_from_target("1:\\invalid.txt"), None);
    assert_eq!(drive_letter_from_target(""), None);
}

fn user(name: &str, sid: &str, path: &str) -> UserProfile {
    UserProfile {
        sid: sid.to_string(),
        name: name.to_string(),
        profile_path: PathBuf::from(path),
    }
}

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("usb-device-history-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("创建测试目录");
        Self(path)
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn ordinary_mode_selects_only_the_current_users_recent_directory() {
    let directories = recent_directories(
        false,
        user("Current", "", r"C:\Users\Current"),
        vec![user("Other", "S-1-5-21-2", r"C:\Users\Other")],
    );

    assert_eq!(directories.len(), 1);
    assert_eq!(directories[0].0.name, "Current");
    assert_eq!(
        directories[0].1,
        PathBuf::from(r"C:\Users\Current\AppData\Roaming\Microsoft\Windows\Recent")
    );
}

#[test]
fn newest_candidate_selection_marks_only_real_overflow_as_truncated() {
    let second = UNIX_EPOCH + Duration::from_secs(2);
    let third = UNIX_EPOCH + Duration::from_secs(3);
    let exact = select_newest_candidates(
        vec![
            Ok((PathBuf::from("a.lnk"), UNIX_EPOCH)),
            Ok((PathBuf::from("b.lnk"), second)),
        ],
        2,
    );
    assert!(!exact.truncated);

    let overflow = select_newest_candidates(
        vec![
            Ok((PathBuf::from("a.lnk"), UNIX_EPOCH)),
            Ok((PathBuf::from("b.lnk"), second)),
            Ok((PathBuf::from("c.lnk"), third)),
        ],
        2,
    );
    assert!(overflow.truncated);
    assert_eq!(
        overflow
            .candidates
            .iter()
            .map(|(path, _)| path.as_path())
            .collect::<Vec<_>>(),
        vec![std::path::Path::new("c.lnk"), std::path::Path::new("b.lnk")]
    );
}

#[test]
fn candidate_errors_are_isolated_from_later_entries() {
    let scan = select_newest_candidates(
        vec![
            Err(io::Error::from(io::ErrorKind::PermissionDenied)),
            Ok((PathBuf::from("good.lnk"), UNIX_EPOCH)),
        ],
        10,
    );

    assert_eq!(scan.candidates.len(), 1);
    assert_eq!(scan.errors.len(), 1);
    assert_eq!(scan.errors[0].kind(), io::ErrorKind::PermissionDenied);
}

#[test]
fn local_target_becomes_indirect_shell_access_evidence() {
    let profile = user("Alice", "S-1-5-21-1", r"C:\Users\Alice");
    let shortcut =
        PathBuf::from(r"C:\Users\Alice\AppData\Roaming\Microsoft\Windows\Recent\report.lnk");
    let modified = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let evidence =
        shell_target_to_evidence(&profile, &shortcut, r"E:\Evidence\report.docx", modified)
            .expect("本地盘符目标应生成证据");

    assert_eq!(evidence.action, EvidenceAction::ShellAccess);
    assert_eq!(evidence.drive_letter.as_deref(), Some("E:"));
    assert_eq!(evidence.user_sid.as_deref(), Some("S-1-5-21-1"));
    assert_eq!(evidence.user_name.as_deref(), Some("Alice"));
    assert_eq!(evidence.source_name, "近期快捷方式");
    assert_eq!(evidence.source_locator, shortcut.to_string_lossy());
    assert_eq!(
        evidence.raw_fields,
        vec![(
            "目标路径".to_string(),
            r"E:\Evidence\report.docx".to_string()
        )]
    );
    assert_eq!(
        evidence.warning.as_deref(),
        Some("快捷方式修改时间只能证明该快捷方式元数据曾更新，不能单独证明文件已成功打开")
    );

    let report = correlate_evidence(vec![evidence]);
    assert_eq!(
        report.timeline[0].confidence,
        Some(AssociationConfidence::Indirect)
    );
    assert!(
        report.timeline[0]
            .association_reason
            .contains("未映射到已确认设备档案")
    );
}

#[test]
fn unc_target_produces_no_shell_access_evidence() {
    assert!(
        shell_target_to_evidence(
            &user("Alice", "", r"C:\Users\Alice"),
            std::path::Path::new("a.lnk"),
            r"\\server\share\report.docx",
            UNIX_EPOCH,
        )
        .is_none()
    );
}

#[test]
fn source_status_prioritizes_failures_then_denials_then_truncation() {
    let profile = user("Alice", "S-1-5-21-1", r"C:\Users\Alice");
    let failed = ShellLinkUserScan {
        evidence: Vec::new(),
        truncated: true,
        errors: vec![
            io::Error::from(io::ErrorKind::PermissionDenied),
            io::Error::other("坏快捷方式"),
        ],
    };
    assert_eq!(failed.source_status(&profile).state, SourceState::Failed);

    let denied = ShellLinkUserScan {
        evidence: Vec::new(),
        truncated: true,
        errors: vec![io::Error::from(io::ErrorKind::PermissionDenied)],
    };
    assert_eq!(
        denied.source_status(&profile).state,
        SourceState::AccessDenied
    );

    let truncated = ShellLinkUserScan {
        evidence: Vec::new(),
        truncated: true,
        errors: Vec::new(),
    };
    assert_eq!(
        truncated.source_status(&profile).state,
        SourceState::Truncated
    );

    let vanished_link = ShellLinkUserScan {
        evidence: Vec::new(),
        truncated: false,
        errors: vec![io::Error::from(io::ErrorKind::NotFound)],
    };
    assert_eq!(
        vanished_link.source_status(&profile).state,
        SourceState::Empty
    );
}

#[test]
fn recent_directory_scan_is_non_recursive_and_lnk_only() {
    let temp = TempDirectory::new("recent-candidates");
    std::fs::write(temp.0.join("first.lnk"), b"not a real link").unwrap();
    std::fs::write(temp.0.join("second.LNK"), b"not a real link").unwrap();
    std::fs::write(temp.0.join("note.txt"), b"ignored").unwrap();
    std::fs::create_dir(temp.0.join("nested")).unwrap();
    std::fs::write(temp.0.join("nested").join("inside.lnk"), b"ignored").unwrap();

    let scan = read_recent_candidates(&temp.0, 10).expect("Recent 目录可读取");
    let mut names = scan
        .candidates
        .iter()
        .filter_map(|(path, _)| path.file_name()?.to_str())
        .collect::<Vec<_>>();
    names.sort_unstable();

    assert_eq!(names, vec!["first.lnk", "second.LNK"]);
    assert!(!scan.truncated);
    assert!(scan.errors.is_empty());
}

#[test]
fn ordinary_collection_never_scans_discovered_users() {
    let temp = TempDirectory::new("ordinary-scope");
    let recent = temp.0.join(r"AppData\Roaming\Microsoft\Windows\Recent");
    std::fs::create_dir_all(&recent).unwrap();
    let report = collect_recent_shell_evidence(
        false,
        user("Current", "", &temp.0.to_string_lossy()),
        vec![user("Other", "S-1-5-21-2", r"Z:\definitely-not-a-profile")],
    );

    assert_eq!(report.sources.len(), 1);
    assert_eq!(report.sources[0].state, SourceState::Empty);
    assert!(
        report.sources[0]
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("Current"))
    );
}

#[test]
fn a_bad_link_is_reported_without_aborting_the_user_scan() {
    let temp = TempDirectory::new("bad-link");
    let recent = temp.0.join(r"AppData\Roaming\Microsoft\Windows\Recent");
    std::fs::create_dir_all(&recent).unwrap();
    std::fs::write(recent.join("bad.lnk"), b"not a shell link").unwrap();

    let report = collect_recent_shell_evidence(
        false,
        user("Current", "", &temp.0.to_string_lossy()),
        Vec::new(),
    );

    assert!(report.evidence.is_empty());
    assert_eq!(report.sources[0].state, SourceState::Failed);
    assert!(
        report.sources[0]
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("bad.lnk"))
    );
}

#[test]
fn classifies_storage_and_win32_hresult_errors_consistently() {
    assert_eq!(
        io_error_kind_from_hresult(0x8003_0005),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        io_error_kind_from_hresult(0x8007_0005),
        io::ErrorKind::PermissionDenied
    );
    for code in [0x8003_0002, 0x8003_0003, 0x8007_0002, 0x8007_0003] {
        assert_eq!(io_error_kind_from_hresult(code), io::ErrorKind::NotFound);
    }
    assert_eq!(
        io_error_kind_from_hresult(0x8000_4005),
        io::ErrorKind::Other
    );
}

#[test]
fn windows_path_api_recognizes_supported_absolute_profile_forms() {
    for path in [
        r"C:\Users\Alice",
        "c:/Users/Alice",
        r"\\server\profiles\Alice",
        r"\\?\C:\Users\Alice",
        r"\\?\UNC\server\profiles\Alice",
        r"\\?\Volume{01234567-89AB-CDEF-0123-456789ABCDEF}\Users\Alice",
    ] {
        assert!(
            std::path::Path::new(path).is_absolute(),
            "{path} 应为绝对 Windows 路径"
        );
    }
    for path in [
        "",
        r"Users\Alice",
        r"\Users\Alice",
        r"C:Users\Alice",
        r"\\server",
    ] {
        assert!(
            !std::path::Path::new(path).is_absolute(),
            "{path} 不应为绝对 Windows 路径"
        );
    }
}

#[test]
fn extended_volume_profile_is_not_rejected_by_the_profile_guard() {
    let report = collect_recent_shell_evidence(
        false,
        user(
            "VolumeUser",
            "",
            r"\\?\Volume{01234567-89AB-CDEF-0123-456789ABCDEF}\Users\Alice",
        ),
        Vec::new(),
    );

    assert!(report.evidence.is_empty());
    assert!(
        report.sources[0]
            .detail
            .as_deref()
            .is_some_and(|detail| !detail.contains("不是绝对 Windows 路径"))
    );
}

#[test]
fn empty_profile_path_is_unavailable_without_scanning_the_working_directory() {
    let report = collect_recent_shell_evidence(false, user("Empty", "", ""), Vec::new());

    assert!(report.evidence.is_empty());
    assert_eq!(report.sources[0].state, SourceState::Unavailable);
    assert!(
        report.sources[0]
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("不是绝对 Windows 路径"))
    );
}

#[test]
fn relative_profile_path_is_unavailable_without_scanning_the_working_directory() {
    let report =
        collect_recent_shell_evidence(false, user("Relative", "", r"Users\Relative"), Vec::new());

    assert!(report.evidence.is_empty());
    assert_eq!(report.sources[0].state, SourceState::Unavailable);
    assert!(
        report.sources[0]
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("不是绝对 Windows 路径"))
    );
}
