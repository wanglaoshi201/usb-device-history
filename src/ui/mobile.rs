use crate::mobile::{MobileHistoryEntry, MobileProfile};
use crate::presentation::{mobile_profile_row_values, source_status_text};

use super::tables::{insert_list_row, set_list_columns};
use super::{WindowState, set_text};

const PROFILE_COLUMNS: [(&str, i32); 8] = [
    ("名称", 180),
    ("类型", 110),
    ("制造商", 130),
    ("VID:PID", 90),
    ("序列号", 150),
    ("首次证据", 145),
    ("最后证据", 145),
    ("当前状态", 95),
];
const HISTORY_COLUMNS: [(&str, i32); 5] = [
    ("时间", 145),
    ("动作", 90),
    ("设备", 190),
    ("来源", 220),
    ("证据号", 80),
];

pub(super) unsafe fn render(state: &WindowState) {
    let Some(report) = state.report.as_ref().map(|report| &report.mobile) else {
        return;
    };
    let history = unsafe { state.device_tabs.selected() } == 1;
    unsafe {
        set_list_columns(
            state.device_tabs.list,
            if history {
                &HISTORY_COLUMNS
            } else {
                &PROFILE_COLUMNS
            },
            state.theme.metrics,
        );
    }
    if history {
        for (row, entry) in report.history.iter().enumerate() {
            let profile = report
                .profiles
                .iter()
                .find(|profile| profile.usb_profile_id == entry.usb_profile_id);
            unsafe {
                insert_list_row(
                    state.device_tabs.list,
                    row,
                    &mobile_history_row(entry, profile),
                )
            };
        }
    } else {
        for (row, profile) in report.profiles.iter().enumerate() {
            unsafe {
                insert_list_row(
                    state.device_tabs.list,
                    row,
                    &mobile_profile_row_values(profile),
                )
            };
        }
    }
    let details = report
        .sources
        .iter()
        .map(source_status_text)
        .collect::<Vec<_>>()
        .join("\r\n");
    let _ = set_text(state.details, &details);
    let _ = set_text(
        state.status,
        &format!(
            "手机设备 {} 个，关联历史证据 {} 条；手机视图由 USB/WPD 现有痕迹派生。",
            report.profiles.len(),
            report.history.len()
        ),
    );
}

pub(super) unsafe fn show_selected_details(state: &WindowState, row: usize) {
    let Some(report) = state.report.as_ref().map(|report| &report.mobile) else {
        return;
    };
    let text = if unsafe { state.device_tabs.selected() } == 1 {
        report.history.get(row).map(|entry| {
            let profile = report
                .profiles
                .iter()
                .find(|profile| profile.usb_profile_id == entry.usb_profile_id);
            let values = mobile_history_row(entry, profile);
            format!(
                "时间：{}\r\n动作：{}\r\n设备：{}\r\n来源：{}\r\n证据号：{}\r\n\r\n证据边界：该行来自既有 USB/WPD 证据，不代表完整手机插拔流水。",
                values[0], values[1], values[2], values[3], values[4]
            )
        })
    } else {
        report.profiles.get(row).map(|profile| {
            let values = mobile_profile_row_values(profile);
            format!(
                "名称：{}\r\n类型：{}\r\n制造商：{}\r\n型号：{}\r\nVID:PID：{}\r\n序列号：{}\r\n首次证据：{}\r\n最后证据：{}\r\n当前状态：{}\r\n关联证据号：{}\r\n\r\n证据边界：库存无可靠时间时保持“未记录”。",
                values[0],
                values[1],
                values[2],
                profile.model.as_deref().unwrap_or("—"),
                values[3],
                values[4],
                values[5],
                values[6],
                values[7],
                profile
                    .evidence_ids
                    .iter()
                    .map(u64::to_string)
                    .collect::<Vec<_>>()
                    .join("、")
            )
        })
    };
    if let Some(text) = text {
        let _ = set_text(state.details, &text);
    }
}

fn mobile_history_row(entry: &MobileHistoryEntry, profile: Option<&MobileProfile>) -> [String; 5] {
    [
        entry
            .time
            .map(|value| {
                value
                    .with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|| "未记录".to_string()),
        entry.action.as_str().to_string(),
        profile
            .map(|value| value.display_name.clone())
            .unwrap_or_else(|| "未知手机设备".to_string()),
        entry.source.clone(),
        entry.evidence_id.to_string(),
    ]
}
