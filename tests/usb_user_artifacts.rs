use std::io;
use std::path::PathBuf;

use usb_device_history::app::SourceState;
use usb_device_history::usb::model::{EvidenceAction, UsbEvidenceRecord};
use usb_device_history::usb::user_artifacts::{
    MountPointIdentity, UserProfile, append_user_result, expand_profile_path,
    mountpoint_to_evidence, ntuser_dat_path, parse_mountpoint_name, scan_mountpoint_names,
    select_user_profiles,
};

fn user(name: &str, sid: &str, path: &str) -> UserProfile {
    UserProfile {
        sid: sid.to_string(),
        name: name.to_string(),
        profile_path: PathBuf::from(path),
    }
}

#[test]
fn parses_drive_letters_and_normalizes_case() {
    assert_eq!(
        parse_mountpoint_name("e"),
        Some(MountPointIdentity {
            volume_guid: None,
            drive_letter: Some("E:".to_string()),
        })
    );
    assert_eq!(
        parse_mountpoint_name("E"),
        Some(MountPointIdentity {
            volume_guid: None,
            drive_letter: Some("E:".to_string()),
        })
    );
}

#[test]
fn parses_common_volume_names_and_normalizes_guid() {
    let expected = Some(MountPointIdentity {
        volume_guid: Some("{11111111-2222-3333-AAAA-BBBBBBBBBBBB}".to_string()),
        drive_letter: None,
    });

    assert_eq!(
        parse_mountpoint_name("##?#Volume{11111111-2222-3333-aAaA-bBbBbBbBbBbB}#"),
        expected
    );
    assert_eq!(
        parse_mountpoint_name(r"\\?\Volume{11111111-2222-3333-AAAA-BBBBBBBBBBBB}\"),
        expected
    );
}

#[test]
fn rejects_incomplete_or_unrelated_mountpoint_names() {
    for value in [
        "",
        "Volume{}",
        "##?#Volume{11111111-2222-3333-4444-555555555555#",
        "##server#share",
        "##server#Volume{11111111-2222-3333-4444-555555555555}",
        "junkVolume{11111111-2222-3333-4444-555555555555}",
        "Volume{11111111-2222-3333-4444-555555555555}junk",
        "##?#Volume{11111111-2222-3333-4444-555555555555}#junk",
        "ordinary",
        "盘",
    ] {
        assert_eq!(parse_mountpoint_name(value), None, "{value}");
    }
}

#[test]
fn creates_untimed_per_user_mounted_evidence() {
    let user = user("Alice", "S-1-5-21-100", r"C:\Users\Alice");

    let evidence = mountpoint_to_evidence(
        &user,
        "e",
        r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\MountPoints2",
    )
    .expect("盘符应生成证据");

    assert_eq!(evidence.action, EvidenceAction::Mounted);
    assert_eq!(evidence.time, None);
    assert_eq!(evidence.drive_letter.as_deref(), Some("E:"));
    assert_eq!(evidence.user_sid.as_deref(), Some("S-1-5-21-100"));
    assert_eq!(evidence.user_name.as_deref(), Some("Alice"));
    assert_eq!(evidence.source_name, "用户 MountPoints2");
    assert!(evidence.source_locator.contains("Alice"));
    assert!(evidence.source_locator.contains("S-1-5-21-100"));
    assert!(evidence.source_locator.contains("HKEY_CURRENT_USER"));
    assert!(
        evidence
            .raw_fields
            .contains(&("原始子键名".to_string(), "e".to_string()))
    );
    assert!(evidence.warning.as_deref().is_some_and(|warning| {
        warning.contains("MountPoints2只证明系统保留挂载痕迹")
            && warning.contains("不等于本次连接时间")
    }));
}

#[test]
fn streaming_limit_distinguishes_exact_limit_from_limit_plus_one() {
    let user = user("Alice", "S-1-5-21-100", r"C:\Users\Alice");
    let path = r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\MountPoints2";

    let exact = scan_mountpoint_names(
        &user,
        path,
        vec![Ok("E".to_string()), Ok("F".to_string())],
        2,
    );
    assert_eq!(exact.evidence.len(), 2);
    assert!(!exact.truncated);

    let overflow = scan_mountpoint_names(
        &user,
        path,
        vec![
            Ok("E".to_string()),
            Ok("F".to_string()),
            Ok("G".to_string()),
        ],
        2,
    );
    assert_eq!(overflow.evidence.len(), 2);
    assert!(overflow.truncated);
}

#[test]
fn lookahead_error_is_preserved_without_claiming_truncation() {
    let user = user("Alice", "S-1-5-21-100", r"C:\Users\Alice");
    let scan = scan_mountpoint_names(
        &user,
        "NTUSER.DAT\\MountPoints2",
        vec![
            Ok("E".to_string()),
            Ok("F".to_string()),
            Err(io::Error::from(io::ErrorKind::PermissionDenied)),
            Ok("G".to_string()),
        ],
        2,
    );

    assert_eq!(scan.evidence.len(), 2);
    assert!(!scan.truncated);
    assert_eq!(scan.errors.len(), 1);
    assert_eq!(scan.source_status(&user).state, SourceState::AccessDenied);
}

#[test]
fn partial_errors_keep_prior_and_later_records() {
    let user = user("Alice", "S-1-5-21-100", r"C:\Users\Alice");
    let scan = scan_mountpoint_names(
        &user,
        "NTUSER.DAT\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\MountPoints2",
        vec![
            Ok("E".to_string()),
            Err(io::Error::from(io::ErrorKind::PermissionDenied)),
            Ok("F".to_string()),
        ],
        50_000,
    );

    let status = scan.source_status(&user);
    assert_eq!(scan.evidence.len(), 2);
    assert_eq!(status.state, SourceState::AccessDenied);
    assert!(status.detail.as_deref().is_some_and(|detail| {
        detail.contains("Alice")
            && detail.contains("S-1-5-21-100")
            && detail.contains("已保留 2 条")
            && detail.contains("错误 1")
            && detail.contains("未截断")
    }));
}

#[test]
fn status_severity_is_failed_then_denied_then_truncated() {
    let user = user("Alice", "S-1-5-21-100", r"C:\Users\Alice");
    let failed = scan_mountpoint_names(
        &user,
        "NTUSER.DAT\\MountPoints2",
        vec![
            Ok("E".to_string()),
            Err(io::Error::from(io::ErrorKind::PermissionDenied)),
            Err(io::Error::other("坏子键")),
            Ok("F".to_string()),
        ],
        3,
    );
    assert!(failed.truncated);
    assert_eq!(failed.source_status(&user).state, SourceState::Failed);

    let denied = scan_mountpoint_names(
        &user,
        "NTUSER.DAT\\MountPoints2",
        vec![
            Ok("E".to_string()),
            Err(io::Error::from(io::ErrorKind::PermissionDenied)),
            Ok("F".to_string()),
        ],
        2,
    );
    assert!(denied.truncated);
    assert_eq!(denied.source_status(&user).state, SourceState::AccessDenied);

    let truncated = scan_mountpoint_names(
        &user,
        "NTUSER.DAT\\MountPoints2",
        vec![
            Ok("E".to_string()),
            Ok("F".to_string()),
            Ok("G".to_string()),
        ],
        2,
    );
    assert_eq!(truncated.source_status(&user).state, SourceState::Truncated);
}

#[test]
fn denied_user_does_not_discard_other_user_evidence() {
    let readable = user("Alice", "S-1-5-21-100", r"C:\Users\Alice");
    let denied = user("Bob", "S-1-5-21-200", r"C:\Users\Bob");
    let mut evidence = Vec::new();
    let mut sources = Vec::new();
    let record = UsbEvidenceRecord::new(EvidenceAction::Mounted, None, "测试", "测试");

    append_user_result(
        &readable,
        "当前用户",
        Ok(vec![record]),
        &mut evidence,
        &mut sources,
    );
    append_user_result(
        &denied,
        "NTUSER.DAT",
        Err(io::Error::from(io::ErrorKind::PermissionDenied)),
        &mut evidence,
        &mut sources,
    );

    assert_eq!(evidence.len(), 1);
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].state, SourceState::Available);
    assert_eq!(sources[1].state, SourceState::AccessDenied);
    assert!(
        sources[1]
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("Bob"))
    );
}

#[test]
fn missing_ntuser_is_unavailable_and_unknown_sid_is_explicit() {
    let current = user("Alice", "", r"C:\Users\Alice");
    let missing = user("Bob", "S-1-5-21-200", r"C:\Users\Bob");
    let mut evidence = Vec::new();
    let mut sources = Vec::new();

    append_user_result(
        &current,
        "HKEY_CURRENT_USER\\MountPoints2",
        Ok(Vec::new()),
        &mut evidence,
        &mut sources,
    );
    append_user_result(
        &missing,
        r"C:\Users\Bob\NTUSER.DAT",
        Err(io::Error::from(io::ErrorKind::NotFound)),
        &mut evidence,
        &mut sources,
    );

    assert_eq!(sources[0].state, SourceState::Empty);
    assert!(
        sources[0]
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("SID未知"))
    );
    assert_eq!(sources[1].state, SourceState::Unavailable);
}

#[test]
fn profile_selection_sorts_all_sids_and_deduplicates_deterministically() {
    let current = user("Alice", "S-1-5-21-250", r"C:\Users\Alice");
    let discovered = vec![
        user("Carol", "S-1-5-21-300", r"C:\Users\Carol"),
        user("Alice duplicate", "", r"c:\users\alice\\"),
        user("Bob", "S-1-5-21-200", r"C:\Users\Bob"),
        user("Bob duplicate", "s-1-5-21-200", r"D:\Profiles\Bob"),
    ];

    assert_eq!(
        select_user_profiles(false, current.clone(), discovered.clone()),
        vec![current.clone()]
    );
    assert_eq!(
        select_user_profiles(true, current, discovered)
            .into_iter()
            .map(|profile| profile.name)
            .collect::<Vec<_>>(),
        vec!["Bob", "Alice", "Carol"]
    );
}

#[test]
fn all_user_selection_adds_a_missing_current_profile_and_sorts_other_sids() {
    let current = user("Current", "S-1-5-21-250", r"C:\Users\Current");
    let discovered = vec![
        user("Carol", "S-1-5-21-300", r"C:\Users\Carol"),
        user("Bob duplicate", "s-1-5-21-200", r"D:\Profiles\Bob"),
        user("Bob", "S-1-5-21-200", r"C:\Users\Bob"),
    ];

    let selected = select_user_profiles(true, current.clone(), discovered);

    assert_eq!(selected[1], current);
    assert_eq!(
        selected
            .iter()
            .map(|profile| profile.sid.to_ascii_uppercase())
            .collect::<Vec<_>>(),
        vec!["S-1-5-21-200", "S-1-5-21-250", "S-1-5-21-300"]
    );
    assert_eq!(
        selected
            .iter()
            .filter(|profile| profile.sid.eq_ignore_ascii_case("S-1-5-21-200"))
            .count(),
        1
    );
}

#[test]
fn current_profile_wins_when_discovery_contains_the_same_sid() {
    let current = user("Current", "S-1-5-21-250", r"C:\Users\Current");
    let discovered = vec![
        user("Current duplicate", "s-1-5-21-250", r"D:\Profiles\Current"),
        user("Bob", "S-1-5-21-200", r"C:\Users\Bob"),
    ];

    let selected = select_user_profiles(true, current.clone(), discovered);

    assert_eq!(
        selected
            .iter()
            .map(|profile| profile.sid.to_ascii_uppercase())
            .collect::<Vec<_>>(),
        vec!["S-1-5-21-200", "S-1-5-21-250"]
    );
    assert_eq!(selected[1], current);
}

#[test]
fn profile_selection_deduplicates_unicode_paths_with_windows_case_rules() {
    let current = user("Älice", "", r"C:\Users\ÄLICE");
    let discovered = vec![
        user("duplicate", "S-1-5-21-100", r"c:\users\älice\\"),
        user("Bob", "S-1-5-21-200", r"C:\Users\Bob"),
    ];

    let selected = select_user_profiles(true, current, discovered);

    assert_eq!(selected[0].sid, "S-1-5-21-100");
    assert_eq!(
        selected
            .into_iter()
            .map(|profile| profile.name)
            .collect::<Vec<_>>(),
        vec!["Älice", "Bob"]
    );
}

#[test]
fn expands_any_defined_environment_variable_and_preserves_undefined_one() {
    let temp = std::env::var_os("TEMP").expect("Windows 测试环境应提供 TEMP");
    let expanded = expand_profile_path(r"%TEMP%\Alice").expect("环境变量展开应成功");
    let undefined =
        expand_profile_path(r"%USB_HISTORY_TEST_UNDEFINED%\Alice").expect("未定义变量应原样保留");

    assert_eq!(expanded, PathBuf::from(temp).join("Alice"));
    assert_eq!(
        undefined,
        PathBuf::from(r"%USB_HISTORY_TEST_UNDEFINED%\Alice")
    );
}

#[test]
fn builds_ntuser_path_from_expanded_profile_path() {
    let profile = user(
        "Alice",
        "S-1-5-21-100",
        &expand_profile_path(r"%SystemDrive%\Users\Alice")
            .expect("系统盘变量应展开")
            .to_string_lossy(),
    );

    assert_eq!(
        profile.profile_path,
        PathBuf::from(format!(
            r"{}\Users\Alice",
            std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string())
        ))
    );
    assert_eq!(
        ntuser_dat_path(&profile),
        profile.profile_path.join("NTUSER.DAT")
    );
}
