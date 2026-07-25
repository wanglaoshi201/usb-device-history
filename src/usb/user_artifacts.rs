//! 从当前用户及本机现有用户配置单元读取 MountPoints2 挂载痕迹。

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use crate::app::{SourceState, SourceStatus};
use crate::usb::model::{EvidenceAction, UsbEvidenceRecord};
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

/// 解析盘符和常见 `Volume{GUID}` MountPoints2 子键名。
pub fn parse_mountpoint_name(name: &str) -> Option<MountPointIdentity> {
    let bytes = name.as_bytes();
    if bytes.len() == 1 && bytes[0].is_ascii_alphabetic() {
        return Some(MountPointIdentity {
            volume_guid: None,
            drive_letter: Some(format!("{}:", (bytes[0] as char).to_ascii_uppercase())),
        });
    }

    let lowercase = name.to_ascii_lowercase();
    if name.starts_with("##") && !lowercase.starts_with("##?#volume{") {
        return None;
    }
    let guid_start = lowercase.find("volume{")? + "volume{".len();
    let guid_tail = &name[guid_start..];
    let guid_end = guid_tail.find('}')?;
    let guid = &guid_tail[..guid_end];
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
            scan.truncated = true;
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

/// 选择要扫描的用户：当前用户固定第一，其他用户按 SID、路径排序并去重。
pub fn select_user_profiles(
    include_all_users: bool,
    current: UserProfile,
    mut discovered: Vec<UserProfile>,
) -> Vec<UserProfile> {
    if !include_all_users {
        return vec![current];
    }

    discovered.sort_by(|left, right| {
        left.sid
            .to_ascii_uppercase()
            .cmp(&right.sid.to_ascii_uppercase())
            .then_with(|| {
                normalized_path(&left.profile_path).cmp(&normalized_path(&right.profile_path))
            })
    });
    let mut seen_sids = HashSet::new();
    let mut seen_paths = HashSet::new();
    if !current.sid.trim().is_empty() {
        seen_sids.insert(current.sid.to_ascii_uppercase());
    }
    seen_paths.insert(normalized_path(&current.profile_path));

    let mut selected = vec![current];
    for profile in discovered {
        let sid = profile.sid.to_ascii_uppercase();
        let path = normalized_path(&profile.profile_path);
        if (!sid.is_empty() && seen_sids.contains(&sid)) || seen_paths.contains(&path) {
            continue;
        }
        if !sid.is_empty() {
            seen_sids.insert(sid);
        }
        seen_paths.insert(path);
        selected.push(profile);
    }
    selected
}

/// 展开 ProfileList 中常见的 `%SystemDrive%` 占位符。
pub fn expand_profile_path(value: &str, system_drive: &str) -> PathBuf {
    PathBuf::from(replace_ascii_case_insensitive(
        value,
        "%SystemDrive%",
        system_drive,
    ))
}

/// 返回用户配置单元文件路径，不创建文件或目录。
pub fn ntuser_dat_path(user: &UserProfile) -> PathBuf {
    user.profile_path.join("NTUSER.DAT")
}

/// 读取当前用户；可选顺序读取其他用户现有 NTUSER.DAT 应用配置单元。
pub fn collect_user_mount_evidence(include_all_users: bool) -> UserArtifactScanReport {
    let current = current_user_profile();
    let discovered = if include_all_users {
        match discover_user_profiles() {
            Ok(profiles) => profiles,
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
        }
    } else {
        Vec::new()
    };
    let users = select_user_profiles(include_all_users, current, discovered);
    let mut report = UserArtifactScanReport::default();

    if let Some(current) = users.first() {
        append_current_user(current, &mut report);
    }
    for user in users.iter().skip(1) {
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
    let sid = find_sid_for_profile(&profile_path).unwrap_or_default();
    UserProfile {
        sid,
        name,
        profile_path,
    }
}

fn find_sid_for_profile(profile_path: &Path) -> Option<String> {
    if profile_path.as_os_str().is_empty() {
        return None;
    }
    discover_user_profiles()
        .ok()?
        .into_iter()
        .find_map(|profile| {
            (normalized_path(&profile.profile_path) == normalized_path(profile_path))
                .then_some(profile.sid)
        })
}

fn discover_user_profiles() -> io::Result<Vec<UserProfile>> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let root = hklm.open_subkey_with_flags(PROFILE_LIST_PATH, KEY_READ)?;
    let system_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
    let mut profiles = Vec::new();

    for sid in root.enum_keys() {
        let sid = sid?;
        if !sid.to_ascii_uppercase().starts_with("S-1-5-21-") {
            continue;
        }
        let key = match root.open_subkey_with_flags(&sid, KEY_READ) {
            Ok(key) => key,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => continue,
            Err(error) => return Err(error),
        };
        let raw_path: String = match key.get_value("ProfileImagePath") {
            Ok(path) => path,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let profile_path = expand_profile_path(raw_path.trim(), &system_drive);
        if profile_path.as_os_str().is_empty() {
            continue;
        }
        let name = profile_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| sid.clone());
        profiles.push(UserProfile {
            sid,
            name,
            profile_path,
        });
    }
    Ok(profiles)
}

fn normalized_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

fn replace_ascii_case_insensitive(value: &str, needle: &str, replacement: &str) -> String {
    let lowercase = value.to_ascii_lowercase();
    let needle = needle.to_ascii_lowercase();
    let Some(index) = lowercase.find(&needle) else {
        return value.to_string();
    };
    format!(
        "{}{}{}",
        &value[..index],
        replacement,
        &value[index + needle.len()..]
    )
}
