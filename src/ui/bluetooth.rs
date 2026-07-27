use crate::bluetooth::BluetoothDevice;
use crate::presentation::{bluetooth_row_values, source_status_text};

use super::tables::{insert_list_row, set_list_columns};
use super::{WindowState, set_text};

const DEVICE_COLUMNS: [(&str, i32); 8] = [
    ("名称", 170),
    ("地址", 130),
    ("类型", 110),
    ("当前连接", 90),
    ("已记忆", 80),
    ("已配对", 80),
    ("最后发现", 145),
    ("最后使用", 145),
];
const HISTORY_COLUMNS: [(&str, i32); 5] = [
    ("最后发现", 145),
    ("最后使用", 145),
    ("设备", 180),
    ("地址", 130),
    ("来源", 220),
];

pub(super) unsafe fn render(state: &WindowState) {
    let Some(report) = state.report.as_ref().map(|report| &report.bluetooth) else {
        return;
    };
    let history = unsafe { state.device_tabs.selected() } == 1;
    unsafe {
        set_list_columns(
            state.device_tabs.list,
            if history {
                &HISTORY_COLUMNS
            } else {
                &DEVICE_COLUMNS
            },
            state.theme.metrics,
        );
    }
    for (row, device) in report.devices.iter().enumerate() {
        let values = if history {
            bluetooth_history_row(device).to_vec()
        } else {
            bluetooth_row_values(device).to_vec()
        };
        unsafe { insert_list_row(state.device_tabs.list, row, &values) };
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
            "蓝牙设备 {} 个；“当前连接”是本次扫描快照，BTHPORT 只证明系统曾记忆设备。",
            report.devices.len()
        ),
    );
}

pub(super) unsafe fn show_selected_details(state: &WindowState, row: usize) {
    let Some(device) = state
        .report
        .as_ref()
        .and_then(|report| report.bluetooth.devices.get(row))
    else {
        return;
    };
    let values = bluetooth_row_values(device);
    let text = format!(
        "名称：{}\r\n地址：{}\r\n类型：{}\r\nClass of Device：0x{:06X}\r\n当前连接：{}\r\n已记忆：{}\r\n已配对/认证：{}\r\n最后发现：{}\r\n最后使用：{}\r\n本机蓝牙无线电：{}\r\n来源：{}\r\n\r\n证据边界：连接状态是扫描时快照；历史注册表项不包含完整连接流水。",
        values[0],
        values[1],
        values[2],
        device.class_of_device,
        values[3],
        values[4],
        values[5],
        values[6],
        values[7],
        device.radio_name.as_deref().unwrap_or("—"),
        device.source
    );
    let _ = set_text(state.details, &text);
}

fn bluetooth_history_row(device: &BluetoothDevice) -> [String; 5] {
    let values = bluetooth_row_values(device);
    [
        values[6].clone(),
        values[7].clone(),
        values[0].clone(),
        values[1].clone(),
        device.source.clone(),
    ]
}
