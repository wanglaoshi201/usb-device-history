use crate::presentation::source_status_text;
use crate::system_info::SystemInfoReport;

use super::tables::{insert_list_row, set_list_columns};
use super::{WindowState, set_text};

const SYSTEM_COLUMNS: [(&str, i32); 3] = [("类别", 150), ("项目", 220), ("值", 560)];

/// 在共享 ListView 中显示系统清单，避免为单一页面创建第二套表格状态。
pub(super) unsafe fn render(state: &WindowState, report: &SystemInfoReport) {
    unsafe { set_list_columns(state.list, &SYSTEM_COLUMNS, state.theme.metrics) };
    for (row, item) in report.items.iter().enumerate() {
        let values = [
            item.group.to_string(),
            item.name.clone(),
            item.value.clone(),
        ];
        unsafe { insert_list_row(state.list, row, &values) };
    }
    let mut details = report
        .sources
        .iter()
        .map(source_status_text)
        .collect::<Vec<_>>();
    details.push(String::new());
    details.push("说明：“未提供”表示 Windows 未返回该字段，软件不会推测硬件身份。".to_string());
    let _ = set_text(state.details, &details.join("\r\n"));
    let _ = set_text(
        state.status,
        &format!("计算机与硬件信息：当前显示 {} 项。", report.items.len()),
    );
}
