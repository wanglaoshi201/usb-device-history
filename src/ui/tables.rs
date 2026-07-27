use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
use windows::core::PWSTR;

use crate::ScanReport;
use crate::browser::BrowserScanReport;
use crate::network::NetworkScanReport;
use crate::presentation::{
    browser_row_values, browser_scan_summary, network_row_values, network_scan_summary,
    source_status_text,
};

use super::theme::{UiMetrics, list_row_color};
use super::{Page, WindowState, set_text, wide};

pub(super) const NETWORK_COLUMNS: [(&str, i32); 7] = [
    ("时间", 145),
    ("类型", 105),
    ("状态", 80),
    ("网络名称 / SSID", 155),
    ("网卡 / 说明", 175),
    ("失败或断开原因", 200),
    ("来源 / 接口 GUID", 240),
];
pub(super) const BROWSER_COLUMNS: [(&str, i32); 10] = [
    ("访问时间", 145),
    ("浏览器", 100),
    ("配置", 90),
    ("页面标题", 170),
    ("域名", 140),
    ("完整 URL", 260),
    ("记录状态", 125),
    ("缓存证据", 110),
    ("访问结果", 100),
    ("来源", 190),
];

pub(super) unsafe fn set_list_columns(list: HWND, columns: &[(&str, i32)], metrics: UiMetrics) {
    unsafe {
        SendMessageW(list, LVM_DELETEALLITEMS, WPARAM(0), LPARAM(0));
    }
    while unsafe { SendMessageW(list, LVM_DELETECOLUMN, WPARAM(0), LPARAM(0)) }.0 != 0 {}
    for (index, (name, width)) in columns.iter().enumerate() {
        let mut text = wide(name);
        let column = LVCOLUMNW {
            mask: LVCF_TEXT | LVCF_WIDTH,
            // 列宽常量均为 96 DPI 逻辑像素；每次重建都从原值缩放，避免重复放大。
            cx: metrics.scale(*width),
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

/// 按需向浏览器虚拟列表提供当前可见单元格文本，并处理网络和浏览器排序。
///
/// USB 专用虚拟列表由 `ui::usb` 在进入本函数前处理，避免共享列表与深度视图
/// 同时响应同一条通知。
pub(super) unsafe fn handle_notify(state: &mut WindowState, lparam: LPARAM) -> Option<LRESULT> {
    if lparam.0 == 0 {
        return None;
    }
    let header = unsafe { &*(lparam.0 as *const NMHDR) };
    let system_list = state.page == Page::System && header.hwndFrom == state.list;
    let network_list = state.page == Page::Network && header.hwndFrom == state.list;
    let browser_list = state.page == Page::Browser && header.hwndFrom == state.browser_list;
    if header.code == NM_CUSTOMDRAW && (system_list || network_list || browser_list) {
        return Some(unsafe { handle_list_custom_draw(lparam) });
    }
    if header.code == LVN_COLUMNCLICK && (network_list || browser_list) {
        let notification = unsafe { &*(lparam.0 as *const NMLISTVIEW) };
        if notification.iSubItem >= 0 {
            unsafe { sort_current_page(state, notification.iSubItem as usize) };
        }
        return Some(LRESULT(0));
    }
    if header.code == LVN_ITEMCHANGED && (system_list || network_list || browser_list) {
        let notification = unsafe { &*(lparam.0 as *const NMLISTVIEW) };
        if notification.iItem >= 0 && notification.uNewState & LVIS_SELECTED.0 != 0 {
            unsafe { show_selected_details(state, notification.iItem as usize) };
        }
        return Some(LRESULT(0));
    }
    if !browser_list || header.code != LVN_GETDISPINFOW {
        return None;
    }
    let display = unsafe { &mut *(lparam.0 as *mut NMLVDISPINFOW) };
    if display.item.iItem < 0 || display.item.iSubItem < 0 {
        return Some(LRESULT(0));
    }
    let indices = state.browser_indices.borrow();
    let Some(visit) = indices.get(display.item.iItem as usize).and_then(|index| {
        state
            .report
            .as_ref()
            .and_then(|report| report.browser.visits.get(*index))
    }) else {
        return Some(LRESULT(0));
    };
    let values = browser_row_values(visit);
    let Some(value) = values.get(display.item.iSubItem as usize) else {
        return Some(LRESULT(0));
    };
    unsafe { copy_to_list_buffer(&display.item, value) };
    Some(LRESULT(0))
}

/// 只为未选中、未悬停、未聚焦的行设置交替底色，系统选择视觉始终优先。
pub(super) unsafe fn handle_list_custom_draw(lparam: LPARAM) -> LRESULT {
    let draw = unsafe { &mut *(lparam.0 as *mut NMLVCUSTOMDRAW) };
    match draw.nmcd.dwDrawStage {
        CDDS_PREPAINT => LRESULT(CDRF_NOTIFYITEMDRAW as isize),
        CDDS_ITEMPREPAINT => {
            let system_state = draw.nmcd.uItemState.contains(CDIS_SELECTED)
                || draw.nmcd.uItemState.contains(CDIS_HOT)
                || draw.nmcd.uItemState.contains(CDIS_FOCUS);
            if let Some(color) = list_row_color(draw.nmcd.dwItemSpec, system_state) {
                draw.clrTextBk = color;
            }
            LRESULT(CDRF_DODEFAULT as isize)
        }
        _ => LRESULT(CDRF_DODEFAULT as isize),
    }
}

/// 选择记录后显示未截断的关键字段、原始来源和对应判读提示。
unsafe fn show_selected_details(state: &WindowState, row: usize) {
    let Some(report) = state.report.as_ref() else {
        return;
    };
    let text = match state.page {
        Page::System => report.system.items.get(row).map(|item| {
            format!(
                "类别：{}\r\n项目：{}\r\n值：{}\r\n\r\n说明：该值由本机 WMI 只读查询取得；“未提供”表示系统未返回该字段。",
                item.group, item.name, item.value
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
                    "访问时间：{}\r\n浏览器：{}\r\n配置：{}\r\n页面标题：{}\r\n域名：{}\r\n完整 URL：{}\r\n记录状态：{}\r\n缓存证据：{}\r\n访问结果：{}\r\n来源：{}\r\n\r\n判读提示：浏览器记录不能证明网页已成功加载；断网或加载失败时可能留痕，也可能不留痕。",
                    values[0], values[1], values[2], values[3], values[4], values[5], values[6], values[7], values[8], values[9]
                )
            }),
        _ => None,
    };
    if let Some(text) = text {
        let _ = set_text(state.details, &text);
    }
}

unsafe fn sort_current_page(state: &mut WindowState, column: usize) {
    let column_count = match state.page {
        Page::Network => NETWORK_COLUMNS.len(),
        Page::Browser => BROWSER_COLUMNS.len(),
        _ => return,
    };
    if column >= column_count {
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

pub(super) unsafe fn render_network_report(state: &WindowState, report: &NetworkScanReport) {
    unsafe { set_list_columns(state.list, &NETWORK_COLUMNS, state.theme.metrics) };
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
        "系统与硬件信息数据源".to_string(),
    ];
    lines.extend(report.system.sources.iter().map(source_status_text));
    lines.extend(report.updates.sources.iter().map(source_status_text));
    lines.extend([String::new(), "USB 数据源".to_string()]);
    lines.extend(report.usb.sources.iter().map(source_status_text));
    lines.push(String::new());
    lines.push("手机设备数据源".to_string());
    lines.extend(report.mobile.sources.iter().map(source_status_text));
    lines.push(String::new());
    lines.push("蓝牙设备数据源".to_string());
    lines.extend(report.bluetooth.sources.iter().map(source_status_text));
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

pub(super) unsafe fn insert_list_row(list: HWND, row_index: usize, values: &[String]) {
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
