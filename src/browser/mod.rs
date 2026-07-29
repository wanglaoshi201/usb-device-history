//! 当前 Windows 用户可访问的浏览器访问历史聚合。

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use windows::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::app::{SourceState, SourceStatus};

pub mod chromium;
pub mod firefox;
pub mod ie;

const WINDOWS_TO_UNIX_MICROS: i64 = 11_644_473_600_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserRecordState {
    HistoryRecorded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheEvidence {
    Present,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisitOutcome {
    Unknown,
}

#[derive(Debug, Clone)]
pub struct BrowserVisit {
    pub time: DateTime<Utc>,
    pub browser: &'static str,
    pub profile: String,
    pub title: Option<String>,
    pub domain: Option<String>,
    pub url: String,
    pub record_state: BrowserRecordState,
    pub cache_evidence: CacheEvidence,
    pub outcome: VisitOutcome,
    pub source_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct BrowserScanReport {
    pub visits: Vec<BrowserVisit>,
    pub sources: Vec<SourceStatus>,
}

/// 聚合当前登录用户的 IE、Chromium 系和 Firefox 历史。
pub fn collect_browser_report() -> BrowserScanReport {
    let mut visits = Vec::new();
    let mut sources = Vec::new();

    match ie::collect() {
        Ok(ie_visits) => {
            sources.push(status_from_result(
                "Internet Explorer 历史（URL History COM）",
                true,
                ie_visits.len(),
                Vec::new(),
            ));
            visits.extend(ie_visits);
        }
        Err(error) => sources.push(SourceStatus::from_io_error(
            "Internet Explorer 历史（URL History COM）",
            &error,
        )),
    }

    match ScanTempDir::new() {
        Ok(mut temporary) => {
            let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
            let app_data = std::env::var_os("APPDATA").map(PathBuf::from);
            collect_chromium_source(
                r"Chrome 历史（%LOCALAPPDATA%\Google\Chrome\User Data）",
                "Chrome",
                local_app_data
                    .as_ref()
                    .map(|root| root.join(r"Google\Chrome\User Data")),
                &mut temporary,
                &mut visits,
                &mut sources,
            );
            collect_chromium_source(
                r"Edge 历史（%LOCALAPPDATA%\Microsoft\Edge\User Data）",
                "Edge",
                local_app_data
                    .as_ref()
                    .map(|root| root.join(r"Microsoft\Edge\User Data")),
                &mut temporary,
                &mut visits,
                &mut sources,
            );
            // 360安全浏览器和360极速浏览器均沿用 Chromium History 数据库格式。
            // 只检查官方普通安装目录；自定义 --user-data-dir 不在此处推测。
            collect_chromium_source(
                r"360安全浏览器历史（%APPDATA%\360se6\User Data）",
                "360安全浏览器",
                app_data.as_ref().map(|root| root.join(r"360se6\User Data")),
                &mut temporary,
                &mut visits,
                &mut sources,
            );
            collect_chromium_source(
                r"360极速浏览器历史（%APPDATA%\360Chrome\Chrome\User Data）",
                "360极速浏览器",
                app_data
                    .as_ref()
                    .map(|root| root.join(r"360Chrome\Chrome\User Data")),
                &mut temporary,
                &mut visits,
                &mut sources,
            );
            collect_firefox_source(
                app_data.map(|root| root.join(r"Mozilla\Firefox\Profiles")),
                &mut temporary,
                &mut visits,
                &mut sources,
            );
            if let Err(error) = temporary.cleanup() {
                sources.push(SourceStatus::from_io_error("浏览器临时副本清理", &error));
            }
        }
        Err(error) => {
            for name in [
                r"Chrome 历史（%LOCALAPPDATA%\Google\Chrome\User Data）",
                r"Edge 历史（%LOCALAPPDATA%\Microsoft\Edge\User Data）",
                r"360安全浏览器历史（%APPDATA%\360se6\User Data）",
                r"360极速浏览器历史（%APPDATA%\360Chrome\Chrome\User Data）",
                r"Firefox 历史（%APPDATA%\Mozilla\Firefox\Profiles）",
            ] {
                sources.push(SourceStatus::from_io_error(name, &error));
            }
        }
    }

    visits.sort_by(|left, right| right.time.cmp(&left.time));
    BrowserScanReport { visits, sources }
}

impl BrowserScanReport {
    pub fn is_partial(&self) -> bool {
        self.sources.iter().any(SourceStatus::is_partial)
    }
}

/// Chromium 使用自 1601-01-01 起的微秒数。
pub fn chromium_time_to_utc(value: i64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_micros(value.checked_sub(WINDOWS_TO_UNIX_MICROS)?)
}

/// Firefox 使用 Unix 纪元起的微秒数。
pub fn firefox_time_to_utc(value: i64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_micros(value)
}

/// 提取 URL 权威部分中的主机名；本地文件和无主机方案返回空值。
pub fn host_from_url(url: &str) -> Option<String> {
    let (_, remainder) = url.split_once("://")?;
    let authority = remainder
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default();
    if authority.is_empty() {
        return None;
    }
    if let Some(ipv6) = authority.strip_prefix('[') {
        return ipv6
            .split_once(']')
            .map(|(host, _)| host.to_string())
            .filter(|host| !host.is_empty());
    }
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') && port.chars().all(|ch| ch.is_ascii_digit()) => {
            host
        }
        _ => authority,
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

fn status_from_result(
    name: &'static str,
    found: bool,
    count: usize,
    errors: Vec<String>,
) -> SourceStatus {
    if !errors.is_empty() {
        SourceStatus {
            name,
            state: SourceState::Failed,
            detail: Some(errors.join("；")),
        }
    } else if !found {
        SourceStatus::new(name, SourceState::Unavailable)
    } else if count == 0 {
        SourceStatus::new(name, SourceState::Empty)
    } else {
        SourceStatus::new(name, SourceState::Available)
    }
}

fn collect_chromium_source(
    source_name: &'static str,
    browser_name: &'static str,
    root: Option<PathBuf>,
    temporary: &mut ScanTempDir,
    visits: &mut Vec<BrowserVisit>,
    sources: &mut Vec<SourceStatus>,
) {
    let Some(root) = root else {
        sources.push(SourceStatus::new(source_name, SourceState::Unavailable));
        return;
    };
    let files = match profile_databases(&root, "History") {
        Ok(files) => files,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            sources.push(SourceStatus::new(source_name, SourceState::Unavailable));
            return;
        }
        Err(error) => {
            sources.push(SourceStatus::from_io_error(source_name, &error));
            return;
        }
    };
    let found = !files.is_empty();
    let initial_count = visits.len();
    let mut errors = Vec::new();
    for (profile, source) in files {
        match temporary
            .copy_database(&source)
            .map_err(|error| error.to_string())
            .and_then(|copy| {
                chromium::read_history_file(&copy, browser_name, &profile)
                    .map_err(|error| error.to_string())
            }) {
            Ok(mut profile_visits) => {
                for visit in &mut profile_visits {
                    visit.source_path = Some(source.clone());
                }
                visits.extend(profile_visits);
            }
            Err(error) => errors.push(format!("{profile}: {error}")),
        }
    }
    sources.push(status_from_result(
        source_name,
        found,
        visits.len() - initial_count,
        errors,
    ));
}

fn collect_firefox_source(
    root: Option<PathBuf>,
    temporary: &mut ScanTempDir,
    visits: &mut Vec<BrowserVisit>,
    sources: &mut Vec<SourceStatus>,
) {
    const SOURCE_NAME: &str = r"Firefox 历史（%APPDATA%\Mozilla\Firefox\Profiles）";
    let Some(root) = root else {
        sources.push(SourceStatus::new(SOURCE_NAME, SourceState::Unavailable));
        return;
    };
    let files = match profile_databases(&root, "places.sqlite") {
        Ok(files) => files,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            sources.push(SourceStatus::new(SOURCE_NAME, SourceState::Unavailable));
            return;
        }
        Err(error) => {
            sources.push(SourceStatus::from_io_error(SOURCE_NAME, &error));
            return;
        }
    };
    let found = !files.is_empty();
    let initial_count = visits.len();
    let mut errors = Vec::new();
    for (profile, source) in files {
        match temporary
            .copy_database(&source)
            .map_err(|error| error.to_string())
            .and_then(|copy| {
                firefox::read_history_file(&copy, &profile).map_err(|error| error.to_string())
            }) {
            Ok(mut profile_visits) => {
                for visit in &mut profile_visits {
                    visit.source_path = Some(source.clone());
                }
                visits.extend(profile_visits);
            }
            Err(error) => errors.push(format!("{profile}: {error}")),
        }
    }
    sources.push(status_from_result(
        SOURCE_NAME,
        found,
        visits.len() - initial_count,
        errors,
    ));
}

fn profile_databases(root: &Path, file_name: &str) -> io::Result<Vec<(String, PathBuf)>> {
    fs::read_dir(root)?
        .map(|entry| {
            let entry = entry?;
            let path = entry.path();
            let database = path.join(file_name);
            match fs::metadata(&database) {
                Ok(metadata) if metadata.is_file() => {}
                Ok(_) => return Ok(None),
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            }
            Ok(Some((
                entry.file_name().to_string_lossy().into_owned(),
                database,
            )))
        })
        .filter_map(|result| match result {
            Ok(Some(value)) => Some(Ok(value)),
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        })
        .collect()
}

/// 浏览器运行时数据库可能被锁定，因此只在本进程专属目录读取副本。
struct ScanTempDir {
    root: PathBuf,
    next_copy: usize,
}

impl ScanTempDir {
    fn new() -> io::Result<Self> {
        cleanup_abandoned_temp_dirs()?;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let root = std::env::temp_dir().join(format!(
            "local-history-viewer-browser-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&root)?;
        Ok(Self { root, next_copy: 0 })
    }

    fn copy_database(&mut self, source: &Path) -> io::Result<PathBuf> {
        self.next_copy += 1;
        let directory = self.root.join(self.next_copy.to_string());
        fs::create_dir(&directory)?;
        let file_name = source
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "数据库路径没有文件名"))?;
        let destination = directory.join(file_name);
        fs::copy(source, &destination)?;

        // WAL/SHM/回滚日志与主库保持同名，SQLite 打开副本时会自动识别。
        for suffix in ["-wal", "-shm", "-journal"] {
            let sidecar = append_suffix(source, suffix);
            match fs::metadata(&sidecar) {
                Ok(metadata) if metadata.is_file() => {
                    fs::copy(
                        &sidecar,
                        directory.join(sidecar.file_name().unwrap_or_default()),
                    )?;
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(destination)
    }

    /// 显式清理可让调用方把失败显示出来；Drop 仍会在异常路径上再尝试一次。
    fn cleanup(&mut self) -> io::Result<()> {
        match fs::remove_dir_all(&self.root) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

impl Drop for ScanTempDir {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut value: OsString = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

/// 仅删除本程序前次异常退出且进程已不存在的专属目录。
fn cleanup_abandoned_temp_dirs() -> io::Result<()> {
    const PREFIX: &str = "local-history-viewer-browser-";
    let entries = fs::read_dir(std::env::temp_dir())?;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(pid) = name
            .strip_prefix(PREFIX)
            .and_then(|rest| rest.split('-').next())
            .and_then(|value| value.parse::<u32>().ok())
        else {
            continue;
        };
        if !process_is_running(pid) {
            fs::remove_dir_all(entry.path())?;
        }
    }
    Ok(())
}

fn process_is_running(pid: u32) -> bool {
    match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(handle) => {
            unsafe {
                let _ = CloseHandle(handle);
            }
            true
        }
        // 只有系统明确表示 PID 不存在时才清理；权限错误等不确定状态一律保留。
        Err(error) => error.code() != ERROR_INVALID_PARAMETER.to_hresult(),
    }
}
