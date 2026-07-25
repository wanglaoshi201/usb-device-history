//! 只读解析用户 `Recent` 目录中的 Windows 快捷方式。

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::{IShellLinkW, SLGP_RAWPATH, ShellLink};
use windows::core::{Interface, PCWSTR};

use crate::app::{SourceState, SourceStatus};

use super::model::{EvidenceAction, UsbEvidenceRecord};
use super::user_artifacts::{UserProfile, select_user_profiles};

const SOURCE_NAME: &str = "近期快捷方式";
const RECENT_RELATIVE_PATH: &str = r"AppData\Roaming\Microsoft\Windows\Recent";
const MAX_RECENT_LINKS: usize = 10_000;
const MAX_TARGET_PATH_UNITS: usize = 32_768;
const SHELL_ACCESS_WARNING: &str =
    "快捷方式修改时间只能证明该快捷方式元数据曾更新，不能单独证明文件已成功打开";

/// 候选快捷方式筛选结果；逐项错误不会清空已经取得的候选。
#[derive(Debug, Default)]
pub struct RecentCandidateScan {
    pub candidates: Vec<(PathBuf, SystemTime)>,
    pub truncated: bool,
    pub errors: Vec<io::Error>,
}

/// 单用户快捷方式扫描结果；错误和截断会独立反映在数据源状态。
#[derive(Debug, Default)]
pub struct ShellLinkUserScan {
    pub evidence: Vec<UsbEvidenceRecord>,
    pub truncated: bool,
    pub errors: Vec<io::Error>,
}

/// 所有选定用户的快捷方式证据及逐用户来源状态。
#[derive(Debug, Default)]
pub struct ShellLinkScanReport {
    pub evidence: Vec<UsbEvidenceRecord>,
    pub sources: Vec<SourceStatus>,
}

impl ShellLinkUserScan {
    /// 按现有数据源模型的严重性生成单用户状态。
    pub fn source_status(&self, user: &UserProfile) -> SourceStatus {
        let denied = self
            .errors
            .iter()
            .filter(|error| error.kind() == io::ErrorKind::PermissionDenied)
            .count();
        let missing = self
            .errors
            .iter()
            .filter(|error| error.kind() == io::ErrorKind::NotFound)
            .count();
        let failed = self.errors.len() - denied - missing;
        let state = if failed > 0 {
            SourceState::Failed
        } else if denied > 0 {
            SourceState::AccessDenied
        } else if self.truncated {
            SourceState::Truncated
        } else if self.evidence.is_empty() {
            SourceState::Empty
        } else {
            SourceState::Available
        };
        let mut detail = format!(
            "用户 {}（{}）；{}；已保留 {} 条；错误 {}（权限不足 {denied}，已消失 {missing}，读取失败 {failed}）；{}",
            user.name,
            if user.sid.trim().is_empty() {
                "SID未知"
            } else {
                &user.sid
            },
            user.profile_path.join(RECENT_RELATIVE_PATH).display(),
            self.evidence.len(),
            self.errors.len(),
            if self.truncated {
                "已截断"
            } else {
                "未截断"
            }
        );
        if let Some(error) = self
            .errors
            .iter()
            .find(|error| error.kind() != io::ErrorKind::PermissionDenied)
            .or_else(|| self.errors.first())
        {
            detail.push_str(&format!("；代表错误：{error}"));
        }
        SourceStatus {
            name: SOURCE_NAME,
            state,
            detail: Some(detail),
        }
    }
}

/// 仅从盘符绝对路径提取规范化盘符；UNC、相对路径和畸形路径均不接受。
pub fn drive_letter_from_target(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/'))
    .then(|| format!("{}:", (bytes[0] as char).to_ascii_uppercase()))
}

/// 按 Windows 路径语义验证用户资料路径，不依赖当前宿主的 `Path::is_absolute`。
pub fn is_absolute_windows_profile_path(path: &Path) -> bool {
    let normalized = path.to_string_lossy().replace('/', "\\");
    if is_drive_absolute(&normalized) {
        return true;
    }
    if let Some(extended) = normalized.strip_prefix(r"\\?\") {
        if is_drive_absolute(extended) {
            return true;
        }
        return extended
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("UNC\\"))
            && has_unc_server_and_share(&extended[4..]);
    }
    normalized
        .strip_prefix(r"\\")
        .is_some_and(has_unc_server_and_share)
}

fn is_drive_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\'
}

fn has_unc_server_and_share(path: &str) -> bool {
    let mut parts = path.split('\\');
    parts.next().is_some_and(|server| !server.is_empty())
        && parts.next().is_some_and(|share| !share.is_empty())
}

/// 使用统一用户选择规则生成每个用户唯一、非递归的 `Recent` 目录。
pub fn recent_directories(
    include_all_users: bool,
    current: UserProfile,
    discovered: Vec<UserProfile>,
) -> Vec<(UserProfile, PathBuf)> {
    select_user_profiles(include_all_users, current, discovered)
        .into_iter()
        .map(|user| {
            let path = user.profile_path.join(RECENT_RELATIVE_PATH);
            (user, path)
        })
        .collect()
}

/// 流式保留最新的 `limit` 个候选，并准确标记是否存在第 `limit + 1` 项。
///
/// 最小堆将内存固定在上限内；枚举或元数据错误单独保存，后续项目仍会处理。
pub fn select_newest_candidates<I>(entries: I, limit: usize) -> RecentCandidateScan
where
    I: IntoIterator<Item = io::Result<(PathBuf, SystemTime)>>,
{
    let mut heap = BinaryHeap::<Reverse<(SystemTime, PathBuf)>>::new();
    let mut scan = RecentCandidateScan::default();
    for entry in entries {
        let candidate = match entry {
            Ok(candidate) => candidate,
            Err(error) => {
                scan.errors.push(error);
                continue;
            }
        };
        let candidate = (candidate.1, candidate.0);
        if heap.len() < limit {
            heap.push(Reverse(candidate));
        } else {
            scan.truncated = true;
            if limit > 0 && heap.peek().is_some_and(|oldest| candidate > oldest.0) {
                heap.pop();
                heap.push(Reverse(candidate));
            }
        }
    }
    scan.candidates = heap
        .into_iter()
        .map(|Reverse((modified, path))| (path, modified))
        .collect();
    scan.candidates
        .sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    scan
}

/// 只枚举指定 `Recent` 目录的直接子项，并保留最新的快捷方式候选。
pub fn read_recent_candidates(
    recent_directory: &Path,
    limit: usize,
) -> io::Result<RecentCandidateScan> {
    let entries = fs::read_dir(recent_directory)?;
    let candidates = entries.filter_map(|entry| {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => return Some(Err(error)),
        };
        let path = entry.path();
        if !path
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
        {
            return None;
        }
        match entry.metadata() {
            Ok(metadata) if metadata.is_file() => {
                Some(metadata.modified().map(|time| (path, time)))
            }
            Ok(_) => None,
            Err(error) => Some(Err(error)),
        }
    });
    Ok(select_newest_candidates(candidates, limit))
}

/// 把本地盘符目标转换为保守的间接访问证据。
///
/// 时间仅取快捷方式文件修改时间，不能解释为目标文件已成功打开。
pub fn shell_target_to_evidence(
    user: &UserProfile,
    shortcut_path: &std::path::Path,
    target: &str,
    modified: SystemTime,
) -> Option<UsbEvidenceRecord> {
    let drive_letter = drive_letter_from_target(target)?;
    let mut evidence = UsbEvidenceRecord::new(
        EvidenceAction::ShellAccess,
        Some(DateTime::<Utc>::from(modified)),
        SOURCE_NAME,
        shortcut_path.to_string_lossy(),
    );
    evidence.drive_letter = Some(drive_letter);
    evidence.user_sid = (!user.sid.trim().is_empty()).then(|| user.sid.clone());
    evidence.user_name = (!user.name.trim().is_empty()).then(|| user.name.clone());
    evidence.raw_fields = vec![("目标路径".to_string(), target.to_string())];
    evidence.warning = Some(SHELL_ACCESS_WARNING.to_string());
    Some(evidence)
}

/// 只读扫描统一用户选择规则确定的 `Recent` 目录。
///
/// COM 初始化成功（包括兼容 apartment 已初始化返回的 `S_FALSE`）后必须恰好
/// 调用一次 `CoUninitialize`；初始化失败时不得反向调用。内部扫描结果先完整保存，
/// 再结束 COM apartment，因此任何单个快捷方式错误都不会跳过清理。
pub fn collect_recent_shell_evidence(
    include_all_users: bool,
    current: UserProfile,
    discovered: Vec<UserProfile>,
) -> ShellLinkScanReport {
    let directories = recent_directories(include_all_users, current, discovered);
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let mut report = ShellLinkScanReport::default();
    if let Err(error) = initialized.ok() {
        let error = windows_error("初始化快捷方式 COM 失败", error);
        for (user, directory) in directories {
            report.sources.push(error_status(&user, &directory, &error));
        }
        return report;
    }

    let result = collect_initialized(directories);
    unsafe { CoUninitialize() };
    result
}

fn collect_initialized(directories: Vec<(UserProfile, PathBuf)>) -> ShellLinkScanReport {
    let mut report = ShellLinkScanReport::default();
    for (user, directory) in directories {
        match scan_user(&user, &directory) {
            Ok(scan) => {
                report.sources.push(scan.source_status(&user));
                report.evidence.extend(scan.evidence);
            }
            Err(error) => report.sources.push(error_status(&user, &directory, &error)),
        }
    }
    report
}

fn scan_user(user: &UserProfile, directory: &Path) -> io::Result<ShellLinkUserScan> {
    if !is_absolute_windows_profile_path(&user.profile_path) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "用户资料路径不是绝对 Windows 路径：{}",
                user.profile_path.display()
            ),
        ));
    }
    let candidates = read_recent_candidates(directory, MAX_RECENT_LINKS)?;
    let mut scan = ShellLinkUserScan {
        evidence: Vec::new(),
        truncated: candidates.truncated,
        errors: candidates.errors,
    };
    for (shortcut, modified) in candidates.candidates {
        match load_shell_target(&shortcut) {
            Ok(target) => {
                if let Some(evidence) = shell_target_to_evidence(user, &shortcut, &target, modified)
                {
                    scan.evidence.push(evidence);
                }
            }
            Err(error) => scan.errors.push(io::Error::new(
                error.kind(),
                format!("{}：{error}", shortcut.display()),
            )),
        }
    }
    Ok(scan)
}

/// 使用 Shell Link COM 接口读取保存的原始目标；不会解析、保存或修改快捷方式。
fn load_shell_target(shortcut: &Path) -> io::Result<String> {
    let link: IShellLinkW = unsafe {
        CoCreateInstance(
            &ShellLink,
            None::<&windows::core::IUnknown>,
            CLSCTX_INPROC_SERVER,
        )
    }
    .map_err(|error| windows_error("创建 ShellLink 读取器失败", error))?;
    let persist: IPersistFile = link
        .cast()
        .map_err(|error| windows_error("取得 IPersistFile 失败", error))?;
    let shortcut_wide: Vec<u16> = shortcut
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe { persist.Load(PCWSTR(shortcut_wide.as_ptr()), STGM_READ) }
        .map_err(|error| windows_error("只读加载快捷方式失败", error))?;

    let mut target = vec![0u16; MAX_TARGET_PATH_UNITS];
    unsafe { link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32) }
        .map_err(|error| windows_error("读取快捷方式目标失败", error))?;
    let length = target
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(target.len());
    if length == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "快捷方式没有可读取的目标路径",
        ));
    }
    Ok(OsString::from_wide(&target[..length])
        .to_string_lossy()
        .into_owned())
}

fn error_status(user: &UserProfile, directory: &Path, error: &io::Error) -> SourceStatus {
    let mut status = SourceStatus::from_io_error(SOURCE_NAME, error);
    status.detail = Some(format!(
        "用户 {}（{}）；{}；读取失败：{error}",
        user.name,
        if user.sid.trim().is_empty() {
            "SID未知"
        } else {
            &user.sid
        },
        directory.display()
    ));
    status
}

fn windows_error(context: &str, error: windows::core::Error) -> io::Error {
    io::Error::new(
        io_error_kind_from_hresult(error.code().0 as u32),
        format!("{context}: {error}"),
    )
}

/// 将 Shell Storage 与 Win32 HRESULT 统一到现有数据源错误严重性。
pub fn io_error_kind_from_hresult(code: u32) -> io::ErrorKind {
    match code {
        0x8003_0002 | 0x8003_0003 | 0x8007_0002 | 0x8007_0003 => io::ErrorKind::NotFound,
        0x8003_0005 | 0x8007_0005 => io::ErrorKind::PermissionDenied,
        _ => io::ErrorKind::Other,
    }
}
