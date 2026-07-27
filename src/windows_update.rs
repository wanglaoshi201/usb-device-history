use chrono::{DateTime, Duration, Local, NaiveDate, TimeZone};

use crate::app::SourceStatus;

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
