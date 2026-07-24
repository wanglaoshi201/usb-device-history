/// 单个数据源本次扫描的可用状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceState {
    Available,
    Empty,
    Unavailable,
    AccessDenied,
    Corrupt,
    ClearedOrRotated,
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
            SourceState::AccessDenied | SourceState::Corrupt | SourceState::Failed
        )
    }
}
