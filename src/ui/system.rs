use crate::presentation::{source_status_text, update_operation_text, update_result_text};
use crate::system_info::{SystemInfoReport, format_uptime};
use crate::windows_update::WindowsUpdateReport;

use super::tables::{insert_list_row, set_list_columns};
use super::{WindowState, set_text};

const SYSTEM_COLUMNS: [(&str, i32); 3] = [("类别", 150), ("项目", 220), ("值", 560)];

/// 在共享 ListView 中依次显示系统时间线、硬件、更新历史与 QFE 补丁。
pub(super) unsafe fn render(
    state: &WindowState,
    report: &SystemInfoReport,
    updates: &WindowsUpdateReport,
) {
    unsafe { set_list_columns(state.list, &SYSTEM_COLUMNS, state.theme.metrics) };
    let rows = system_rows(report, updates);
    for (row, values) in rows.iter().enumerate() {
        unsafe { insert_list_row(state.list, row, values) };
    }
    let mut details = report
        .sources
        .iter()
        .map(source_status_text)
        .collect::<Vec<_>>();
    details.extend(updates.sources.iter().map(source_status_text));
    details.push(String::new());
    details.push(
        "说明：系统安装时间采用 Windows 报告的 InstallDate；QFE 不是全部更新列表；“未提供”表示 Windows 未返回该字段。"
            .to_string(),
    );
    let _ = set_text(state.details, &details.join("\r\n"));
    let _ = set_text(
        state.status,
        &format!("计算机、硬件与更新信息：当前显示 {} 项。", rows.len()),
    );
}

pub(super) fn selected_details(
    report: &SystemInfoReport,
    updates: &WindowsUpdateReport,
    row: usize,
) -> Option<String> {
    let values = system_rows(report, updates).into_iter().nth(row)?;
    let limit = match values[0].as_str() {
        "系统时间线" => {
            "安装时间是 Windows WMI InstallDate 报告值，启动时间用于计算扫描时运行时长。"
        }
        "Windows Update" => "该记录来自 Windows Update Agent 本地历史。",
        "QFE 补丁" => "QFE/HotFix 清单不代表全部 Windows 更新。",
        _ => "该值由本机 WMI 只读查询取得；“未提供”表示系统未返回该字段。",
    };
    Some(format!(
        "类别：{}\r\n项目：{}\r\n值：{}\r\n\r\n说明：{}",
        values[0], values[1], values[2], limit
    ))
}

fn system_rows(report: &SystemInfoReport, updates: &WindowsUpdateReport) -> Vec<[String; 3]> {
    let time = |value: Option<&chrono::DateTime<chrono::FixedOffset>>| {
        value
            .map(|value| value.format("%Y-%m-%d %H:%M:%S %:z").to_string())
            .unwrap_or_else(|| "未记录".to_string())
    };
    let mut rows = vec![
        [
            "系统时间线".to_string(),
            "Windows 报告的安装时间".to_string(),
            time(report.timeline.install_time.as_ref()),
        ],
        [
            "系统时间线".to_string(),
            "最近启动时间".to_string(),
            time(report.timeline.last_boot_time.as_ref()),
        ],
        [
            "系统时间线".to_string(),
            "截至扫描时运行时长".to_string(),
            format_uptime(report.timeline.uptime_seconds),
        ],
    ];
    rows.extend(report.items.iter().map(|item| {
        [
            item.group.to_string(),
            item.name.clone(),
            item.value.clone(),
        ]
    }));
    rows.extend(updates.history.iter().map(|update| {
        [
            "Windows Update".to_string(),
            update.title.clone(),
            format!(
                "{}；{}；{}",
                update
                    .time
                    .as_ref()
                    .map(|value| value.format("%Y-%m-%d %H:%M:%S").to_string())
                    .unwrap_or_else(|| "未记录".to_string()),
                update_operation_text(update.operation),
                update_result_text(update.result)
            ),
        ]
    }));
    rows.extend(updates.quick_fixes.iter().map(|fix| {
        [
            "QFE 补丁".to_string(),
            fix.hot_fix_id.clone(),
            format!("{}；安装日期：{}", fix.description, fix.installed_on),
        ]
    }));
    rows
}
