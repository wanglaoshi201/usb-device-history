use std::io;

use chrono::{DateTime, Duration, Local, NaiveDate, TimeZone};
use serde::Deserialize;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::UpdateAgent::{IUpdateSession, UpdateSession};
use wmi::{COMLibrary, WMIConnection};

use crate::app::{SourceState, SourceStatus};

pub const MAX_UPDATE_HISTORY: i32 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateOperation {
    Installation,
    Uninstallation,
    Unknown(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateResult {
    NotStarted,
    InProgress,
    Succeeded,
    SucceededWithErrors,
    Failed,
    Aborted,
    Unknown(i32),
}

#[derive(Debug, Clone)]
pub struct WindowsUpdateEntry {
    pub time: Option<DateTime<Local>>,
    pub title: String,
    pub operation: UpdateOperation,
    pub result: UpdateResult,
    pub update_id: Option<String>,
    pub support_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct QuickFixEntry {
    pub hot_fix_id: String,
    pub description: String,
    pub installed_by: String,
    pub installed_on: String,
}

#[derive(Debug, Clone, Default)]
pub struct WindowsUpdateReport {
    pub history: Vec<WindowsUpdateEntry>,
    pub quick_fixes: Vec<QuickFixEntry>,
    pub sources: Vec<SourceStatus>,
    pub history_truncated: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct QuickFixRaw {
    hot_fix_id: Option<String>,
    description: Option<String>,
    installed_by: Option<String>,
    installed_on: Option<String>,
}

pub fn operation_from_code(code: i32) -> UpdateOperation {
    match code {
        1 => UpdateOperation::Installation,
        2 => UpdateOperation::Uninstallation,
        value => UpdateOperation::Unknown(value),
    }
}

pub fn result_from_code(code: i32) -> UpdateResult {
    match code {
        0 => UpdateResult::NotStarted,
        1 => UpdateResult::InProgress,
        2 => UpdateResult::Succeeded,
        3 => UpdateResult::SucceededWithErrors,
        4 => UpdateResult::Failed,
        5 => UpdateResult::Aborted,
        value => UpdateResult::Unknown(value),
    }
}

/// 将 Windows Update 使用的 OLE Automation DATE 转为本地时间。
pub fn ole_date_to_local(value: f64) -> Option<DateTime<Local>> {
    if !value.is_finite() {
        return None;
    }
    let base = NaiveDate::from_ymd_opt(1899, 12, 30)?.and_hms_opt(0, 0, 0)?;
    let micros = (value * 86_400_000_000.0).round();
    if !(i64::MIN as f64..=i64::MAX as f64).contains(&micros) {
        return None;
    }
    let local = base.checked_add_signed(Duration::microseconds(micros as i64))?;
    Local.from_local_datetime(&local).earliest()
}

/// 分别读取 WUA 更新历史和 QFE 补丁，单个来源失败不会丢弃另一个来源。
pub fn collect_windows_updates() -> WindowsUpdateReport {
    let (history, history_source, history_truncated) = collect_wua_history();
    let (quick_fixes, qfe_source) = collect_qfe();
    WindowsUpdateReport {
        history,
        quick_fixes,
        sources: vec![history_source, qfe_source],
        history_truncated,
    }
}

fn collect_wua_history() -> (Vec<WindowsUpdateEntry>, SourceStatus, bool) {
    let collected = (|| -> io::Result<(Vec<WindowsUpdateEntry>, bool, usize)> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(io::Error::other)?;
        let _apartment = ComApartment;
        let session: IUpdateSession = unsafe {
            CoCreateInstance(
                &UpdateSession,
                None::<&windows::core::IUnknown>,
                CLSCTX_INPROC_SERVER,
            )
        }
        .map_err(io::Error::other)?;
        let searcher = unsafe { session.CreateUpdateSearcher() }.map_err(io::Error::other)?;
        let total = unsafe { searcher.GetTotalHistoryCount() }.map_err(io::Error::other)?;
        let count = total.clamp(0, MAX_UPDATE_HISTORY);
        let entries = unsafe { searcher.QueryHistory(0, count) }.map_err(io::Error::other)?;
        let mut history = Vec::with_capacity(count as usize);
        let mut rejected = 0usize;
        for index in 0..count {
            let entry = match unsafe { entries.get_Item(index) } {
                Ok(entry) => entry,
                Err(_) => {
                    rejected += 1;
                    continue;
                }
            };
            let identity = unsafe { entry.UpdateIdentity() }
                .ok()
                .and_then(|value| unsafe { value.UpdateID() }.ok())
                .map(|value| value.to_string());
            history.push(WindowsUpdateEntry {
                time: unsafe { entry.Date() }.ok().and_then(ole_date_to_local),
                title: unsafe { entry.Title() }
                    .map(|value| value.to_string())
                    .unwrap_or_else(|_| "未提供".to_string()),
                operation: operation_from_code(
                    unsafe { entry.Operation() }
                        .map(|value| value.0)
                        .unwrap_or(-1),
                ),
                result: result_from_code(
                    unsafe { entry.ResultCode() }
                        .map(|value| value.0)
                        .unwrap_or(-1),
                ),
                update_id: identity,
                support_url: unsafe { entry.SupportUrl() }
                    .ok()
                    .map(|value| value.to_string())
                    .filter(|value| !value.trim().is_empty()),
            });
        }
        history.sort_by(|left, right| right.time.cmp(&left.time));
        Ok((history, total > count, rejected))
    })();

    match collected {
        Ok((history, truncated, rejected)) => {
            let source = if rejected > 0 {
                SourceStatus {
                    name: "Windows Update 本地历史",
                    state: SourceState::Failed,
                    detail: Some(format!(
                        "保留：{}；拒绝：{}；截断：{}",
                        history.len(),
                        rejected,
                        if truncated { "是" } else { "否" }
                    )),
                }
            } else if truncated {
                SourceStatus {
                    name: "Windows Update 本地历史",
                    state: SourceState::Truncated,
                    detail: Some(format!(
                        "总数超过读取上限 {MAX_UPDATE_HISTORY}，已保留最近记录"
                    )),
                }
            } else {
                SourceStatus::new(
                    "Windows Update 本地历史",
                    if history.is_empty() {
                        SourceState::Empty
                    } else {
                        SourceState::Available
                    },
                )
            };
            (history, source, truncated)
        }
        Err(error) => (
            Vec::new(),
            SourceStatus::from_io_error("Windows Update 本地历史", &error),
            false,
        ),
    }
}

fn collect_qfe() -> (Vec<QuickFixEntry>, SourceStatus) {
    let result = (|| -> io::Result<Vec<QuickFixEntry>> {
        let com = COMLibrary::new().map_err(io::Error::other)?;
        let connection = WMIConnection::new(com).map_err(io::Error::other)?;
        let rows = connection
            .raw_query::<QuickFixRaw>(
                "SELECT HotFixID, Description, InstalledBy, InstalledOn FROM Win32_QuickFixEngineering",
            )
            .map_err(io::Error::other)?;
        Ok(rows
            .into_iter()
            .map(|row| QuickFixEntry {
                hot_fix_id: normalize(row.hot_fix_id),
                description: normalize(row.description),
                installed_by: normalize(row.installed_by),
                installed_on: normalize(row.installed_on),
            })
            .collect())
    })();
    match result {
        Ok(entries) => {
            let state = if entries.is_empty() {
                SourceState::Empty
            } else {
                SourceState::Available
            };
            (entries, SourceStatus::new("WMI QFE 补丁", state))
        }
        Err(error) => (
            Vec::new(),
            SourceStatus::from_io_error("WMI QFE 补丁", &error),
        ),
    }
}

fn normalize(value: Option<String>) -> String {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "未提供".to_string())
}

struct ComApartment;

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}
