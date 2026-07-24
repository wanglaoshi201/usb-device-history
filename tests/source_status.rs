use usb_device_history::app::{SourceState, SourceStatus};

/// 缺少数据源不等于扫描失败；只有实际读取异常才标记为“部分数据”。
#[test]
fn only_problem_states_mark_a_scan_partial() {
    assert!(!SourceStatus::new("注册表", SourceState::Available).is_partial());
    assert!(!SourceStatus::new("安装日志", SourceState::Empty).is_partial());
    assert!(!SourceStatus::new("IE 历史", SourceState::Unavailable).is_partial());
    assert!(SourceStatus::new("事件日志", SourceState::AccessDenied).is_partial());
    assert!(SourceStatus::new("浏览器数据库", SourceState::Corrupt).is_partial());
    assert!(SourceStatus::new("WMI", SourceState::Failed).is_partial());
}
