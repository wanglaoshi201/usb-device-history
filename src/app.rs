use chrono::{DateTime, Local};

use crate::ScanReport;
use crate::device::UsbDevice;
use crate::usb::model::UsbDeepReport;

/// 后台扫描线程发给窗口的消息；只传不可变进度文本或最终报告。
#[derive(Debug, Clone)]
pub enum ScanMessage {
    Progress(&'static str),
    Complete(ScanReport),
    Failed(&'static str),
}

/// 把扫描线程的正常返回或 panic 统一转换为一个且仅一个终止消息。
pub fn scan_message_from_result(result: std::thread::Result<ScanReport>) -> ScanMessage {
    match result {
        Ok(report) => ScanMessage::Complete(report),
        Err(_) => ScanMessage::Failed("扫描线程异常中止，未生成完整报告。"),
    }
}

/// 单个数据源本次扫描的可用状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceState {
    Available,
    Empty,
    Unavailable,
    AccessDenied,
    Corrupt,
    ClearedOrRotated,
    Truncated,
    Failed,
}

/// 提供给界面展示的数据源状态及可选错误说明。
#[derive(Debug, Clone)]
pub struct SourceStatus {
    pub name: &'static str,
    pub state: SourceState,
    pub detail: Option<String>,
}

impl SourceStatus {
    pub fn new(name: &'static str, state: SourceState) -> Self {
        Self {
            name,
            state,
            detail: None,
        }
    }

    /// 只有实际读取异常才表示结果不完整。
    ///
    /// 数据源不存在或本身没有记录属于正常状态，不应误导用户去提权。
    pub fn is_partial(&self) -> bool {
        matches!(
            self.state,
            SourceState::AccessDenied
                | SourceState::Corrupt
                | SourceState::Truncated
                | SourceState::Failed
        )
    }

    /// 将标准 I/O 错误转换为用户可理解的数据源状态，同时保留原始说明。
    pub fn from_io_error(name: &'static str, error: &std::io::Error) -> Self {
        let state = match error.kind() {
            std::io::ErrorKind::PermissionDenied => SourceState::AccessDenied,
            std::io::ErrorKind::NotFound => SourceState::Unavailable,
            _ => SourceState::Failed,
        };
        Self {
            name,
            state,
            detail: Some(error.to_string()),
        }
    }
}

/// 一次 USB 扫描的完整、不可变结果。
#[derive(Debug, Clone)]
pub struct UsbScanReport {
    pub scanned_at: DateTime<Local>,
    pub devices: Vec<UsbDevice>,
    pub current_removable_drives: Vec<(String, Option<String>, Option<String>)>,
    pub deep: UsbDeepReport,
    pub sources: Vec<SourceStatus>,
}

impl UsbScanReport {
    pub fn is_partial(&self) -> bool {
        self.sources.iter().any(SourceStatus::is_partial)
    }
}
