use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
use windows::core::PWSTR;

use crate::ScanReport;
use crate::app::UsbScanReport;
use crate::browser::BrowserScanReport;
use crate::network::NetworkScanReport;
use crate::presentation::{
    browser_row_values, browser_scan_summary, network_row_values, network_scan_summary,
    source_status_text, usb_row_values, usb_scan_summary,
};

use super::{Page, WindowState, set_text, wide};

pub(super) const USB_COLUMNS: [(&str, i32); 7] = [
    ("类别", 85),
    ("设备名称", 205),
    ("VID:PID", 90),
    ("序列号", 155),
    ("厂商", 120),
    ("安装时间", 145),
    ("来源", 125),
];
pub(super) const NETWORK_COLUMNS: [(&str, i32); 7] = [
    ("时间", 145),
    ("类型", 105),
    ("状态", 80),
    ("网络名称 / SSID", 155),
    ("网卡 / 说明", 175),
    ("失败或断开原因", 200),
    ("来源 / 接口 GUID", 240),
];
pub(super) const BROWSER_COLUMNS: [(&str, i32); 7] = [
    ("访问时间", 145),
    ("浏览器", 105),
    ("配置", 100),
    ("页面标题", 180),
    ("域名", 145),
    ("完整 URL", 280),
    ("来源", 200),
];

pub(super) unsafe fn set_list_columns(list: HWND, columns: &[(&str, i32); 7]) {
    unsafe {
        SendMessageW(list, LVM_DELETEALLITEMS, WPARAM(0), LPARAM(0));
    }
    while unsafe { SendMessageW(list, LVM_DELETECOLUMN, WPARAM(0), LPARAM(0)) }.0 != 0 {}
    for (index, (name, width)) in columns.iter().enumerate() {
        let mut text = wide(name);
        let column = LVCOLUMNW {
            mask: LVCF_TEXT | LVCF_WIDTH,
            cx: *width,
            pszText: PWSTR(text.as_mut_ptr()),
            ..Default::default()
        };
        unsafe {
            SendMessageW(
                list,
                LVM_INSERTCOLUMNW,
                WPARAM(index),
                LPARAM((&column as *const LVCOLUMNW) as isize),
            );
        }
    }
}

/// 按需向浏览器虚拟列表提供当前可见单元格文本，并处理三类列表的表头排序。
pub(super) unsafe fn handle_notify(state: &mut WindowState, lparam: LPARAM) {
    if lparam.0 == 0 {
        return;
    }
    let header = unsafe { &*(lparam.0 as *const NMHDR) };
    if header.code == LVN_COLUMNCLICK
        && (header.hwndFrom == state.list || header.hwndFrom == state.browser_list)
    {
        let notification = unsafe { &*(lparam.0 as *const NMLISTVIEW) };
        if notification.iSubItem >= 0 {
            unsafe { sort_current_page(state, notification.iSubItem as usize) };
        }
        return;
    }
    if header.code == LVN_ITEMCHANGED
        && (header.hwndFrom == state.list || header.hwndFrom == state.browser_list)
    {
        let notification = unsafe { &*(lparam.0 as *const NMLISTVIEW) };
        if notification.iItem >= 0 && notification.uNewState & LVIS_SELECTED.0 != 0 {
            unsafe { show_selected_details(state, notification.iItem as usize) };
        }
        return;
    }
    if header.hwndFrom != state.browser_list || header.code != LVN_GETDISPINFOW {
        return;
    }
    let display = unsafe { &mut *(lparam.0 as *mut NMLVDISPINFOW) };
    if display.item.iItem < 0 || display.item.iSubItem < 0 {
        return;
    }
    let indices = state.browser_indices.borrow();
    let Some(visit) = indices.get(display.item.iItem as usize).and_then(|index| {
        state
            .report
            .as_ref()
            .and_then(|report| report.browser.visits.get(*index))
    }) else {
        return;
    };
    let values = browser_row_values(visit);
    let Some(value) = values.get(display.item.iSubItem as usize) else {
        return;
    };
    unsafe { copy_to_list_buffer(&display.item, value) };
}

/// 选择记录后显示未截断的关键字段、原始来源和对应判读提示。
unsafe fn show_selected_details(state: &WindowState, row: usize) {
    let Some(report) = state.report.as_ref() else {
        return;
    };
    let text = match state.page {
        Page::Usb => report
            .usb
            .devices
            .iter()
            .filter(|device| state.filter.matches_usb(device))
            .nth(row)
            .map(|device| {
                let values = usb_row_values(device);
                format!(
                    "设备名称：{}\r\n类别：{}\r\nVID:PID：{}\r\n序列号：{}\r\n厂商：{}\r\n安装时间：{}\r\n时间来源：{}\r\n注册表设备标识：{}\r\n\r\n判读提示：这是设备库存和可归属的安装时间，不代表系统完整保存了每次插入或拔出。",
                    values[1],
                    values[0],
                    values[2],
                    values[3],
                    values[4],
                    values[5],
                    values[6],
                    device.vendor_product
                )
            }),
        Page::Network => report
            .network
            .events
            .iter()
            .filter(|event| state.filter.matches_network(event))
            .nth(row)
            .map(|event| {
                let values = network_row_values(event);
                format!(
                    "时间：{}\r\n类型：{}\r\n状态：{}\r\n网络名称 / SSID：{}\r\n网卡 / 说明：{}\r\n原因：{}\r\n接口 GUID：{}\r\n事件通道：{}\r\n事件 ID：{}\r\n\r\n判读提示：NetworkProfile 不能可靠区分有线、无线或 VPN，因此统一标为“有线/系统网络”。",
                    values[0],
                    values[1],
                    values[2],
                    values[3],
                    values[4],
                    values[5],
                    event.interface_guid.as_deref().unwrap_or("—"),
                    event.channel,
                    event.event_id
                )
            }),
        Page::Browser => state
            .browser_indices
            .borrow()
            .get(row)
            .and_then(|index| report.browser.visits.get(*index))
            .map(|visit| {
                let values = browser_row_values(visit);
                format!(
                    "访问时间：{}\r\n浏览器：{}\r\n配置：{}\r\n页面标题：{}\r\n域名：{}\r\n完整 URL：{}\r\n来源：{}\r\n\r\n判读提示：浏览器记录不能证明网页已成功加载；断网或加载失败时可能留痕，也可能不留痕。",
                    values[0], values[1], values[2], values[3], values[4], values[5], values[6]
                )
            }),
        _ => None,
    };
    if let Some(text) = text {
        let _ = set_text(state.details, &text);
    }
}

unsafe fn sort_current_page(state: &mut WindowState, column: usize) {
    if !matches!(state.page, Page::Usb | Page::Network | Page::Browser) || column >= 7 {
        return;
    }
    if state.sort_page == Some(state.page) && state.sort_column == column {
        state.sort_ascending = !state.sort_ascending;
    } else {
        state.sort_page = Some(state.page);
        state.sort_column = column;
        state.sort_ascending = true;
    }
    let ascending = state.sort_ascending;
    if let Some(report) = state.report.as_mut() {
        match state.page {
            Page::Usb => {
                report
                    .usb
                    .devices
                    .sort_by_cached_key(|device| usb_row_values(device)[column].to_lowercase());
                if !ascending {
                    report.usb.devices.reverse();
                }
            }
            Page::Network => {
                report
                    .network
                    .events
                    .sort_by_cached_key(|event| network_row_values(event)[column].to_lowercase());
                if !ascending {
                    report.network.events.reverse();
                }
            }
            Page::Browser => {
                report
                    .browser
                    .visits
                    .sort_by_cached_key(|visit| browser_row_values(visit)[column].to_lowercase());
                if !ascending {
                    report.browser.visits.reverse();
                }
            }
            _ => {}
        }
    }
    if let Some(report) = state.report.as_ref() {
        match state.page {
            Page::Usb => unsafe { render_usb_report(state, &report.usb) },
            Page::Network => unsafe { render_network_report(state, &report.network) },
            Page::Browser => unsafe { render_browser_report(state, &report.browser) },
            _ => {}
        }
    }
}

unsafe fn copy_to_list_buffer(item: &LVITEMW, value: &str) {
    if item.pszText.0.is_null() || item.cchTextMax <= 0 {
        return;
    }
    let buffer =
        unsafe { std::slice::from_raw_parts_mut(item.pszText.0, item.cchTextMax as usize) };
    let text = value.encode_utf16().collect::<Vec<_>>();
    let length = text.len().min(buffer.len().saturating_sub(1));
    buffer[..length].copy_from_slice(&text[..length]);
    buffer[length] = 0;
}

pub(super) unsafe fn render_usb_report(state: &WindowState, report: &UsbScanReport) {
    unsafe { set_list_columns(state.list, &USB_COLUMNS) };
    let mut row_index = 0;
    for device in report
        .devices
        .iter()
        .filter(|device| state.filter.matches_usb(device))
    {
        let values = usb_row_values(device);
        unsafe { insert_list_row(state.list, row_index, &values) };
        row_index += 1;
    }

    let mut details = report
        .sources
        .iter()
        .map(source_status_text)
        .collect::<Vec<_>>();
    if report.current_removable_drives.is_empty() {
        details.push("当前可移动盘：未检测到".to_string());
    } else {
        let drives = report
            .current_removable_drives
            .iter()
            .map(|(letter, label, file_system)| {
                format!(
                    "{} {} {}",
                    letter,
                    label.as_deref().unwrap_or(""),
                    file_system.as_deref().unwrap_or("")
                )
                .trim()
                .to_string()
            })
            .collect::<Vec<_>>()
            .join("；");
        details.push(format!("当前可移动盘：{drives}"));
    }
    let _ = set_text(state.details, &details.join("\r\n"));
    let _ = set_text(
        state.status,
        &format!(
            "{}；当前筛选显示 {} 条。",
            usb_scan_summary(report),
            row_index
        ),
    );
}

pub(super) unsafe fn render_network_report(state: &WindowState, report: &NetworkScanReport) {
    unsafe { set_list_columns(state.list, &NETWORK_COLUMNS) };
    let mut row_index = 0;
    for event in report
        .events
        .iter()
        .filter(|event| state.filter.matches_network(event))
    {
        let values = network_row_values(event);
        unsafe { insert_list_row(state.list, row_index, &values) };
        row_index += 1;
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
            "{} 当前筛选显示 {} 条。",
            network_scan_summary(report),
            row_index
        ),
    );
}

pub(super) unsafe fn render_browser_report(state: &WindowState, report: &BrowserScanReport) {
    let indices = report
        .visits
        .iter()
        .enumerate()
        .filter_map(|(index, visit)| state.filter.matches_browser(visit).then_some(index))
        .collect::<Vec<_>>();
    let visible_count = indices.len();
    *state.browser_indices.borrow_mut() = indices;
    unsafe {
        SendMessageW(
            state.browser_list,
            LVM_SETITEMCOUNT,
            WPARAM(visible_count),
            LPARAM(0),
        );
    }
    let mut details = report
        .sources
        .iter()
        .map(source_status_text)
        .collect::<Vec<_>>();
    details.push(String::new());
    details.push(
        "判读提示：该记录表示浏览器曾把地址写入历史；断网、加载失败或跳转中断时是否留痕取决于浏览器和失败阶段。"
            .to_string(),
    );
    details.push(
        "读取提示：浏览器运行时会复制数据库及 WAL/SHM 辅助文件；这不是原子取证快照，极近期记录可能发生变化。"
            .to_string(),
    );
    let _ = set_text(state.details, &details.join("\r\n"));
    let _ = set_text(
        state.status,
        &format!(
            "{} 当前筛选显示 {} 条。",
            browser_scan_summary(report),
            visible_count
        ),
    );
}

pub(super) unsafe fn render_source_details(state: &WindowState, report: &ScanReport) {
    let mut lines = vec![
        format!(
            "本次扫描完成时间：{}",
            report.scanned_at.format("%Y-%m-%d %H:%M:%S")
        ),
        String::new(),
        "USB 数据源".to_string(),
    ];
    lines.extend(report.usb.sources.iter().map(source_status_text));
    lines.push(String::new());
    lines.push("网络数据源".to_string());
    lines.extend(report.network.sources.iter().map(source_status_text));
    lines.push(String::new());
    lines.push("浏览器数据源".to_string());
    lines.extend(report.browser.sources.iter().map(source_status_text));
    let _ = set_text(state.details, &lines.join("\r\n"));
    let _ = set_text(
        state.status,
        "数据源彼此独立；“系统未提供”“无记录”和“读取失败”会分别显示。",
    );
}

unsafe fn insert_list_row(list: HWND, row_index: usize, values: &[String; 7]) {
    for (column_index, value) in values.iter().enumerate() {
        let mut text = wide(value);
        let item = LVITEMW {
            mask: LVIF_TEXT,
            iItem: row_index as i32,
            iSubItem: column_index as i32,
            pszText: PWSTR(text.as_mut_ptr()),
            ..Default::default()
        };
        unsafe {
            SendMessageW(
                list,
                if column_index == 0 {
                    LVM_INSERTITEMW
                } else {
                    LVM_SETITEMTEXTW
                },
                WPARAM(row_index),
                LPARAM((&item as *const LVITEMW) as isize),
            );
        }
    }
}
