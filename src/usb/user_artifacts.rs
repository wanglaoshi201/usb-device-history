//! 从当前用户及本机现有用户配置单元读取 MountPoints2 挂载痕迹。

use std::cmp::Ordering;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use crate::app::{SourceState, SourceStatus};
use crate::usb::model::{EvidenceAction, UsbEvidenceRecord};
use windows::Win32::Foundation::BOOL;
use windows::Win32::Globalization::{
    CSTR_EQUAL, CSTR_GREATER_THAN, CSTR_LESS_THAN, CompareStringOrdinal,
};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::core::PCWSTR;
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_PROCESS_APPKEY};

const MOUNTPOINTS2_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\MountPoints2";
const PROFILE_LIST_PATH: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";
const MAX_MOUNTPOINT_SUBKEYS: usize = 50_000;
const SOURCE_NAME: &str = "用户 MountPoints2";
const MOUNTPOINT_WARNING: &str = "MountPoints2只证明系统保留挂载痕迹，不等于本次连接时间";

/// 从 MountPoints2 子键名中取得的卷或盘符身份。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountPointIdentity {
    pub volume_guid: Option<String>,
    pub drive_letter: Option<String>,
}

/// 一个可读取用户配置单元的本机用户资料。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserProfile {
    pub sid: String,
    pub name: String,
    pub profile_path: PathBuf,
}

/// 单用户 MountPoints2 扫描结果；错误不清空已经取得的证据。
#[derive(Debug, Default)]
pub struct UserMountScan {
    pub evidence: Vec<UsbEvidenceRecord>,
    pub truncated: bool,
    pub errors: Vec<io::Error>,
}

impl UserMountScan {
    /// 按失败、拒绝、截断、正常的顺序计算最终状态。
    pub fn source_status(&self, user: &UserProfile) -> SourceStatus {
        status_for_scan(
            user,
            MOUNTPOINTS2_PATH,
            self.evidence.len(),
            self.truncated,
            &self.errors,
        )
    }
}

/// 全部用户挂载痕迹及每个用户独立的数据源状态。
#[derive(Debug, Default)]
pub struct UserArtifactScanReport {
    pub evidence: Vec<UsbEvidenceRecord>,
    pub sources: Vec<SourceStatus>,
}

#[derive(Debug, Default)]
struct ProfileDiscovery {
    profiles: Vec<UserProfile>,
    failures: Vec<ProfileDiscoveryFailure>,
}

#[derive(Debug)]
struct ProfileDiscoveryFailure {
    user: UserProfile,
    locator: String,
    error: io::Error,
}

/// 解析盘符和常见 `Volume{GUID}` MountPoints2 子键名。
pub fn parse_mountpoint_name(name: &str) -> Option<MountPointIdentity> {
    let bytes = name.as_bytes();
    if bytes.len() == 1 && bytes[0].is_ascii_alphabetic() {
        return Some(MountPointIdentity {
            volume_guid: None,
            drive_letter: Some(format!("{}:", (bytes[0] as char).to_ascii_uppercase())),
        });
    }

    let guid = parse_volume_guid(name)?;
    is_guid(guid).then(|| MountPointIdentity {
        volume_guid: Some(format!("{{{}}}", guid.to_ascii_uppercase())),
        drive_letter: None,
    })
}

/// 将一条可解析子键转换为无虚构时间的用户挂载证据。
pub fn mountpoint_to_evidence(
    user: &UserProfile,
    raw_name: &str,
    registry_path: &str,
) -> Option<UsbEvidenceRecord> {
    let identity = parse_mountpoint_name(raw_name)?;
    let sid = display_sid(user);
    let mut evidence = UsbEvidenceRecord::new(
        EvidenceAction::Mounted,
        None,
        SOURCE_NAME,
        format!("用户 {} ({sid})；{registry_path}", user.name),
    );
    evidence.volume_guid = identity.volume_guid;
    evidence.drive_letter = identity.drive_letter;
    evidence.user_sid = (!user.sid.trim().is_empty()).then(|| user.sid.clone());
    evidence.user_name = (!user.name.trim().is_empty()).then(|| user.name.clone());
    evidence.raw_fields = vec![("原始子键名".to_string(), raw_name.to_string())];
    evidence.warning = Some(MOUNTPOINT_WARNING.to_string());
    Some(evidence)
}

/// 流式保留至多 `limit` 个枚举项，并只多读取一个项目判断是否截断。
///
/// 枚举或打开单个子键失败时记录错误，后续可枚举项目仍会继续处理。
pub fn scan_mountpoint_names<I>(
    user: &UserProfile,
    registry_path: &str,
    names: I,
    limit: usize,
) -> UserMountScan
where
    I: IntoIterator<Item = io::Result<String>>,
{
    let mut scan = UserMountScan::default();
    for (index, name) in names.into_iter().enumerate() {
        if index == limit {
            match name {
                Ok(_) => scan.truncated = true,
                Err(error) => scan.errors.push(error),
            }
            break;
        }
        match name {
            Ok(name) => {
                if let Some(record) = mountpoint_to_evidence(user, &name, registry_path) {
                    scan.evidence.push(record);
                }
            }
            Err(error) => scan.errors.push(error),
        }
    }
    scan
}

/// 汇总简单单用户结果；失败用户不会清空其他用户已经取得的证据。
pub fn append_user_result(
    user: &UserProfile,
    locator: &str,
    result: io::Result<Vec<UsbEvidenceRecord>>,
    evidence: &mut Vec<UsbEvidenceRecord>,
    sources: &mut Vec<SourceStatus>,
) {
    match result {
        Ok(records) => {
            let status = status_for_scan(user, locator, records.len(), false, &[]);
            evidence.extend(records);
            sources.push(status);
        }
        Err(error) => {
            let mut status = status_for_scan(user, locator, 0, false, std::slice::from_ref(&error));
            status.state = state_from_error(&error);
            sources.push(status);
        }
    }
}

/// 选择要扫描的用户：当前用户优先参与去重，最终按 SID、路径稳定排序。
pub fn select_user_profiles(
    include_all_users: bool,
    mut current: UserProfile,
    mut discovered: Vec<UserProfile>,
) -> Vec<UserProfile> {
    if !include_all_users {
        return vec![current];
    }

    if current.sid.trim().is_empty()
        && let Some(profile) = discovered.iter().find(|profile| {
            !profile.sid.trim().is_empty()
                && compare_windows_paths(&current.profile_path, &profile.profile_path)
                    == Ordering::Equal
        })
    {
        current.sid = profile.sid.clone();
    }
    discovered.sort_by(|left, right| {
        left.sid
            .to_ascii_uppercase()
            .cmp(&right.sid.to_ascii_uppercase())
            .then_with(|| compare_windows_paths(&left.profile_path, &right.profile_path))
    });
    let mut seen_sids = HashSet::new();
    let mut seen_paths: Vec<Vec<u16>> = Vec::new();
    if !current.sid.trim().is_empty() {
        seen_sids.insert(current.sid.to_ascii_uppercase());
    }
    seen_paths.push(normalized_path(&current.profile_path));

    let mut selected = vec![current];
    for profile in discovered {
        let sid = profile.sid.to_ascii_uppercase();
        let path = normalized_path(&profile.profile_path);
        if (!sid.is_empty() && seen_sids.contains(&sid))
            || seen_paths
                .iter()
                .any(|seen| compare_windows_ordinal(seen, &path) == Ordering::Equal)
        {
            continue;
        }
        if !sid.is_empty() {
            seen_sids.insert(sid);
        }
        seen_paths.push(path);
        selected.push(profile);
    }
    selected.sort_by(|left, right| {
        left.sid
            .to_ascii_uppercase()
            .cmp(&right.sid.to_ascii_uppercase())
            .then_with(|| compare_windows_paths(&left.profile_path, &right.profile_path))
    });
    selected
}

/// 使用 Windows 自身规则展开 ProfileList 的 `REG_EXPAND_SZ` 环境变量。
///
/// 未定义变量由 `ExpandEnvironmentStringsW` 原样保留，避免猜测或丢失路径。
pub fn expand_profile_path(value: &str) -> io::Result<PathBuf> {
    if value.encode_utf16().any(|unit| unit == 0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "ProfileImagePath 含内嵌 NUL",
        ));
    }
    let source: Vec<u16> = OsStr::new(value)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: source 以 NUL 结尾；第一次调用只查询所需缓冲区长度。
    let required = unsafe { ExpandEnvironmentStringsW(PCWSTR(source.as_ptr()), None) };
    if required == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0u16; required as usize];
    // SAFETY: buffer 长度来自上一调用，API 最多写入该切片长度。
    let written = unsafe { ExpandEnvironmentStringsW(PCWSTR(source.as_ptr()), Some(&mut buffer)) };
    if written == 0 {
        return Err(io::Error::last_os_error());
    }
    if written > buffer.len() as u32 {
        return Err(io::Error::other(
            "环境在展开期间发生变化，目标缓冲区长度不足",
        ));
    }
    let content_length = written.saturating_sub(1) as usize;
    Ok(PathBuf::from(OsString::from_wide(
        &buffer[..content_length],
    )))
}

/// 返回用户配置单元文件路径，不创建文件或目录。
pub fn ntuser_dat_path(user: &UserProfile) -> PathBuf {
    user.profile_path.join("NTUSER.DAT")
}

/// 读取当前用户；可选顺序读取其他用户现有 NTUSER.DAT 应用配置单元。
pub fn collect_user_mount_evidence(include_all_users: bool) -> UserArtifactScanReport {
    let current = current_user_profile();
    let current_path = current.profile_path.clone();
    let discovery = match discover_profiles_if_requested(include_all_users, discover_user_profiles)
    {
        Ok(discovery) => discovery,
        Err(error) => {
            let mut report = UserArtifactScanReport::default();
            append_current_user(&current, &mut report);
            report.sources.push(SourceStatus {
                name: SOURCE_NAME,
                state: state_from_error(&error),
                detail: Some(format!(
                    r"用户资料列表 HKEY_LOCAL_MACHINE\{PROFILE_LIST_PATH} 读取失败：{error}"
                )),
            });
            return report;
        }
    };
    let mut users = select_user_profiles(include_all_users, current, discovery.profiles);
    let mut report = UserArtifactScanReport::default();

    if let Some(index) = users.iter().position(|profile| {
        compare_windows_paths(&profile.profile_path, &current_path) == Ordering::Equal
    }) {
        let current = users.remove(index);
        append_current_user(&current, &mut report);
    }
    for failure in discovery.failures {
        report.sources.push(status_for_scan(
            &failure.user,
            &failure.locator,
            0,
            false,
            std::slice::from_ref(&failure.error),
        ));
    }
    for user in &users {
        append_loaded_user(user, &mut report);
    }
    report
}

fn is_guid(value: &str) -> bool {
    let groups = [8, 4, 4, 4, 12];
    let mut parts = value.split('-');
    groups.into_iter().all(|length| {
        parts.next().is_some_and(|part| {
            part.len() == length && part.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    }) && parts.next().is_none()
}

fn parse_volume_guid(name: &str) -> Option<&str> {
    let lowercase = name.to_ascii_lowercase();
    let (prefix, suffix) = if lowercase.starts_with("##?#volume{") && lowercase.ends_with("}#") {
        ("##?#volume{", "}#")
    } else if lowercase.starts_with(r"\\?\volume{") && lowercase.ends_with(r"}\") {
        (r"\\?\volume{", r"}\")
    } else if lowercase.starts_with("volume{") && lowercase.ends_with('}') {
        ("volume{", "}")
    } else {
        return None;
    };
    let guid = &name[prefix.len()..name.len() - suffix.len()];
    (!guid.is_empty()).then_some(guid)
}

fn display_sid(user: &UserProfile) -> &str {
    if user.sid.trim().is_empty() {
        "SID未知"
    } else {
        &user.sid
    }
}

fn status_for_scan(
    user: &UserProfile,
    locator: &str,
    retained: usize,
    truncated: bool,
    errors: &[io::Error],
) -> SourceStatus {
    let denied = errors
        .iter()
        .filter(|error| error.kind() == io::ErrorKind::PermissionDenied)
        .count();
    let failed = errors.len() - denied;
    let state = if failed > 0 {
        SourceState::Failed
    } else if denied > 0 {
        SourceState::AccessDenied
    } else if truncated {
        SourceState::Truncated
    } else if retained == 0 {
        SourceState::Empty
    } else {
        SourceState::Available
    };
    let truncation = if truncated { "已截断" } else { "未截断" };
    let mut detail = format!(
        "用户 {}（{}）；{locator}；已保留 {retained} 条；错误 {}（权限不足 {denied}，读取失败 {failed}）；{truncation}",
        user.name,
        display_sid(user),
        errors.len()
    );
    if let Some(error) = errors
        .iter()
        .find(|error| error.kind() != io::ErrorKind::PermissionDenied)
        .or_else(|| errors.first())
    {
        detail.push_str(&format!("；代表错误：{error}"));
    }
    SourceStatus {
        name: SOURCE_NAME,
        state,
        detail: Some(detail),
    }
}

fn state_from_error(error: &io::Error) -> SourceState {
    match error.kind() {
        io::ErrorKind::PermissionDenied => SourceState::AccessDenied,
        io::ErrorKind::NotFound => SourceState::Unavailable,
        _ => SourceState::Failed,
    }
}

fn append_user_scan(user: &UserProfile, scan: UserMountScan, report: &mut UserArtifactScanReport) {
    report.sources.push(scan.source_status(user));
    report.evidence.extend(scan.evidence);
}

fn append_current_user(user: &UserProfile, report: &mut UserArtifactScanReport) {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match scan_open_root(
        &hkcu,
        user,
        &format!(r"HKEY_CURRENT_USER\{MOUNTPOINTS2_PATH}"),
    ) {
        Ok(scan) => append_user_scan(user, scan, report),
        Err(error) => append_user_result(
            user,
            &format!(r"HKEY_CURRENT_USER\{MOUNTPOINTS2_PATH}"),
            Err(error),
            &mut report.evidence,
            &mut report.sources,
        ),
    }
}

/// 每次调用只在本词法作用域中持有一个应用配置单元及其子键。
fn append_loaded_user(user: &UserProfile, report: &mut UserArtifactScanReport) {
    let ntuser = ntuser_dat_path(user);
    match ntuser.try_exists() {
        Ok(true) => {}
        Ok(false) => {
            append_user_result(
                user,
                &ntuser.to_string_lossy(),
                Err(io::Error::new(io::ErrorKind::NotFound, "NTUSER.DAT 不存在")),
                &mut report.evidence,
                &mut report.sources,
            );
            return;
        }
        Err(error) => {
            append_user_result(
                user,
                &ntuser.to_string_lossy(),
                Err(error),
                &mut report.evidence,
                &mut report.sources,
            );
            return;
        }
    }

    let result = (|| -> io::Result<UserMountScan> {
        let hive = RegKey::load_app_key_with_flags(&ntuser, KEY_READ, REG_PROCESS_APPKEY)?;
        let locator = format!(r"{}\{MOUNTPOINTS2_PATH}", ntuser.display());
        scan_open_root(&hive, user, &locator)
    })();
    match result {
        Ok(scan) => append_user_scan(user, scan, report),
        Err(error) => append_user_result(
            user,
            &ntuser.to_string_lossy(),
            Err(error),
            &mut report.evidence,
            &mut report.sources,
        ),
    }
}

fn scan_open_root(root: &RegKey, user: &UserProfile, locator: &str) -> io::Result<UserMountScan> {
    let key = root.open_subkey_with_flags(MOUNTPOINTS2_PATH, KEY_READ)?;
    let names = key.enum_keys().map(|name| {
        let name = name?;
        // 打开动作只验证该枚举项仍可只读访问；句柄在本次迭代立即释放。
        let _subkey = key.open_subkey_with_flags(&name, KEY_READ)?;
        Ok(name)
    });
    Ok(scan_mountpoint_names(
        user,
        locator,
        names,
        MAX_MOUNTPOINT_SUBKEYS,
    ))
}

fn current_user_profile() -> UserProfile {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let volatile = hkcu
        .open_subkey_with_flags("Volatile Environment", KEY_READ)
        .ok();
    let profile_path = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .or_else(|| {
            volatile
                .as_ref()
                .and_then(|key| key.get_value::<String, _>("USERPROFILE").ok())
                .map(PathBuf::from)
        })
        .unwrap_or_default();
    let name = std::env::var("USERNAME")
        .ok()
        .or_else(|| {
            volatile
                .as_ref()
                .and_then(|key| key.get_value::<String, _>("USERNAME").ok())
        })
        .or_else(|| {
            profile_path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "当前用户".to_string());
    UserProfile {
        // 普通模式不读取 ProfileList；SID 未知时以空值保守采集当前 HKCU。
        sid: String::new(),
        name,
        profile_path,
    }
}

fn discover_profiles_if_requested<F>(
    include_all_users: bool,
    discover: F,
) -> io::Result<ProfileDiscovery>
where
    F: FnOnce() -> io::Result<ProfileDiscovery>,
{
    if include_all_users {
        discover()
    } else {
        Ok(ProfileDiscovery::default())
    }
}

fn discover_user_profiles() -> io::Result<ProfileDiscovery> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let root = hklm.open_subkey_with_flags(PROFILE_LIST_PATH, KEY_READ)?;
    Ok(accumulate_profile_entries(root.enum_keys(), |sid| {
        let key = root.open_subkey_with_flags(sid, KEY_READ)?;
        let raw_path: String = match key.get_value("ProfileImagePath") {
            Ok(path) => path,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let profile_path = expand_profile_path(raw_path.trim())?;
        Ok((!profile_path.as_os_str().is_empty()).then_some(profile_path))
    }))
}

/// 为近期快捷方式采集复用同一套当前用户与 ProfileList 发现规则。
///
/// 普通模式完全不访问 ProfileList；管理员模式保留成功发现的资料，同时把逐项失败
/// 返回给组装层记录状态，避免一个损坏资料项清空其他用户。
pub(crate) fn profiles_for_shell_scan(
    include_all_users: bool,
) -> (UserProfile, Vec<UserProfile>, Vec<io::Error>) {
    let current = current_user_profile();
    match discover_profiles_if_requested(include_all_users, discover_user_profiles) {
        Ok(discovery) => {
            let errors = discovery
                .failures
                .into_iter()
                .map(|failure| {
                    io::Error::new(
                        failure.error.kind(),
                        format!("{}：{}", failure.locator, failure.error),
                    )
                })
                .collect();
            (current, discovery.profiles, errors)
        }
        Err(error) => (current, Vec::new(), vec![error]),
    }
}

fn accumulate_profile_entries<I, F>(entries: I, mut read_path: F) -> ProfileDiscovery
where
    I: IntoIterator<Item = io::Result<String>>,
    F: FnMut(&str) -> io::Result<Option<PathBuf>>,
{
    let mut discovery = ProfileDiscovery::default();
    for sid in entries {
        let sid = match sid {
            Ok(sid) => sid,
            Err(error) => {
                discovery.failures.push(ProfileDiscoveryFailure {
                    user: UserProfile {
                        sid: String::new(),
                        name: "未知用户资料".to_string(),
                        profile_path: PathBuf::new(),
                    },
                    locator: format!(r"HKEY_LOCAL_MACHINE\{PROFILE_LIST_PATH}"),
                    error,
                });
                continue;
            }
        };
        if !sid.to_ascii_uppercase().starts_with("S-1-5-21-") {
            continue;
        }
        match read_path(&sid) {
            Ok(Some(profile_path)) => {
                let name = profile_path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| sid.clone());
                discovery.profiles.push(UserProfile {
                    sid,
                    name,
                    profile_path,
                });
            }
            Ok(None) => {}
            Err(error) => discovery.failures.push(ProfileDiscoveryFailure {
                user: UserProfile {
                    sid: sid.clone(),
                    name: sid.clone(),
                    profile_path: PathBuf::new(),
                },
                locator: format!(r"HKEY_LOCAL_MACHINE\{PROFILE_LIST_PATH}\{sid}"),
                error,
            }),
        }
    }
    discovery
}

fn normalized_path(path: &Path) -> Vec<u16> {
    let mut units: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .map(|unit| {
            if unit == b'/' as u16 {
                b'\\' as u16
            } else {
                unit
            }
        })
        .collect();
    while units.len() > 3 && units.last() == Some(&(b'\\' as u16)) {
        units.pop();
    }
    units
}

fn compare_windows_paths(left: &Path, right: &Path) -> Ordering {
    compare_windows_ordinal(&normalized_path(left), &normalized_path(right))
}

fn compare_windows_ordinal(left: &[u16], right: &[u16]) -> Ordering {
    // SAFETY: 两个切片在调用期间有效；长度由 windows crate 安全转换并传给 Win32。
    let result = unsafe { CompareStringOrdinal(left, right, BOOL(1)) };
    if result == CSTR_LESS_THAN {
        Ordering::Less
    } else if result == CSTR_EQUAL {
        Ordering::Equal
    } else if result == CSTR_GREATER_THAN {
        Ordering::Greater
    } else {
        left.cmp(right)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ProfileDiscovery, UserProfile, accumulate_profile_entries, discover_profiles_if_requested,
    };
    use std::cell::Cell;
    use std::io;
    use std::path::PathBuf;

    fn user(name: &str, sid: &str, path: &str) -> UserProfile {
        UserProfile {
            sid: sid.to_string(),
            name: name.to_string(),
            profile_path: PathBuf::from(path),
        }
    }

    #[test]
    fn ordinary_mode_never_calls_profile_discovery() {
        let called = Cell::new(false);

        let discovery = discover_profiles_if_requested(false, || {
            called.set(true);
            Ok(ProfileDiscovery::default())
        })
        .expect("普通模式无需 ProfileList");

        assert!(!called.get());
        assert!(discovery.profiles.is_empty());
        assert!(discovery.failures.is_empty());
    }

    #[test]
    fn profile_entry_errors_are_isolated_and_later_users_survive() {
        let sid1 = "S-1-5-21-100";
        let sid2 = "S-1-5-21-200";
        let discovery = accumulate_profile_entries(
            vec![
                Ok(sid1.to_string()),
                Err(io::Error::from(io::ErrorKind::PermissionDenied)),
                Ok(sid2.to_string()),
            ],
            |sid| match sid {
                value if value == sid1 => Ok(Some(PathBuf::from(r"C:\Users\Alice"))),
                value if value == sid2 => Err(io::Error::other("损坏的 ProfileImagePath")),
                _ => Ok(None),
            },
        );

        assert_eq!(
            discovery.profiles,
            vec![user("Alice", sid1, r"C:\Users\Alice")]
        );
        assert_eq!(discovery.failures.len(), 2);
        assert_eq!(
            discovery.failures[0].error.kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(discovery.failures[1].user.sid, sid2);
    }
}
