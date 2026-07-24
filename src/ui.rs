use std::ffi::c_void;
use std::mem::size_of;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, GetSysColorBrush};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, PCWSTR, PWSTR, Result, w};

use crate::ScanReport;
use crate::app::{SourceState, UsbScanReport};
use crate::browser::BrowserScanReport;
use crate::network::NetworkScanReport;
use crate::presentation::{
    browser_row_values, browser_scan_summary, network_row_values, network_scan_summary,
    source_status_text, usb_row_values, usb_scan_summary,
};

const WINDOW_CLASS: PCWSTR = w!("LocalHistoryViewerWindow");
const WM_SCAN_COMPLETE: u32 = WM_APP + 1;

const ID_NAV_OVERVIEW: i32 = 100;
const ID_NAV_USB: i32 = 101;
const ID_NAV_NETWORK: i32 = 102;
const ID_NAV_BROWSER: i32 = 103;
const ID_NAV_SOURCES: i32 = 104;
const ID_REFRESH: i32 = 200;
const ID_ADMIN_RESCAN: i32 = 201;

const USB_COLUMNS: [(&str, i32); 7] = [
    ("类别", 85),
    ("设备名称", 205),
    ("VID:PID", 90),
    ("序列号", 155),
    ("厂商", 120),
    ("安装时间", 145),
    ("来源", 125),
];
const NETWORK_COLUMNS: [(&str, i32); 7] = [
    ("时间", 145),
    ("类型", 105),
    ("状态", 80),
    ("网络名称 / SSID", 155),
    ("网卡 / 说明", 175),
    ("失败或断开原因", 200),
    ("来源", 145),
];
const BROWSER_COLUMNS: [(&str, i32); 7] = [
    ("访问时间", 145),
    ("浏览器", 105),
    ("配置", 100),
    ("页面标题", 180),
    ("域名", 145),
    ("完整 URL", 280),
    ("来源", 200),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Overview,
    Usb,
    Network,
    Browser,
    Sources,
}

/// 主窗口持有的少量控件状态；采集任务通过标准库通道返回，避免阻塞消息循环。
struct WindowState {
    page: Page,
    title: HWND,
    list: HWND,
    browser_list: HWND,
    details: HWND,
    placeholder: HWND,
    status: HWND,
    refresh: HWND,
    admin_rescan: HWND,
    nav_buttons: [HWND; 5],
    sender: Sender<ScanReport>,
    receiver: Receiver<ScanReport>,
    report: Option<ScanReport>,
    scanning: bool,
}

/// 初始化 Win32 控件并运行主窗口消息循环。
pub fn run() -> Result<()> {
    unsafe {
        // Windows 7 已支持系统 DPI 感知；失败时仍可使用系统默认缩放运行。
        let _ = SetProcessDPIAware();
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES,
        })
        .ok()?;

        let module = GetModuleHandleW(None)?;
        let instance = module.into();
        let window_class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            lpszClassName: WINDOW_CLASS,
            ..Default::default()
        };
        if RegisterClassW(&window_class) == 0 {
            return Err(Error::from_win32());
        }

        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            WINDOW_CLASS,
            w!("本机历史记录查看器"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1060,
            680,
            None,
            None,
            instance,
            None,
        )?;
        let _ = ShowWindow(window, SW_SHOW);

        let mut message = MSG::default();
        loop {
            let result = GetMessageW(&mut message, None, 0, 0);
            if result.0 == -1 {
                return Err(Error::from_win32());
            }
            if result.0 == 0 {
                break;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    Ok(())
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CREATE => match unsafe { create_window_state(window) } {
            Ok(state) => {
                let state = Box::into_raw(Box::new(state));
                unsafe { store_window_state(window, state) };
                unsafe { show_page(window, &mut *state, Page::Usb) };
                unsafe { start_scan(window, &mut *state) };
                LRESULT(0)
            }
            Err(_) => LRESULT(-1),
        },
        WM_SIZE => {
            if let Some(state) = unsafe { window_state(window) } {
                unsafe { layout_controls(window, state) };
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            if let Some(state) = unsafe { window_state(window) } {
                let id = (wparam.0 & 0xffff) as i32;
                unsafe { handle_command(window, state, id) };
            }
            LRESULT(0)
        }
        WM_NOTIFY => {
            if let Some(state) = unsafe { window_state(window) } {
                unsafe { handle_notify(state, lparam) };
            }
            LRESULT(0)
        }
        WM_SCAN_COMPLETE => {
            if let Some(state) = unsafe { window_state(window) } {
                if let Ok(mut report) = state.receiver.try_recv() {
                    report
                        .usb
                        .devices
                        .sort_by(|left, right| right.install_time.cmp(&left.install_time));
                    state.scanning = false;
                    let _ = unsafe { EnableWindow(state.refresh, true) };
                    state.report = Some(report);
                    unsafe { update_admin_button(state) };
                    unsafe { show_page(window, state, state.page) };
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let pointer =
                unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, 0) } as *mut WindowState;
            if !pointer.is_null() {
                drop(unsafe { Box::from_raw(pointer) });
            }
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// 创建全部固定控件；后续页面复用同一内容区，减少窗口和状态数量。
unsafe fn create_window_state(parent: HWND) -> Result<WindowState> {
    let nav_buttons = [
        unsafe { create_button(parent, ID_NAV_OVERVIEW, w!("概览"))? },
        unsafe { create_button(parent, ID_NAV_USB, w!("USB 记录"))? },
        unsafe { create_button(parent, ID_NAV_NETWORK, w!("网络记录"))? },
        unsafe { create_button(parent, ID_NAV_BROWSER, w!("浏览器记录"))? },
        unsafe { create_button(parent, ID_NAV_SOURCES, w!("数据源说明"))? },
    ];
    let title = unsafe { create_static(parent, w!("USB 插拔历史"))? };
    let refresh = unsafe { create_button(parent, ID_REFRESH, w!("重新扫描"))? };
    let admin_rescan = unsafe { create_button(parent, ID_ADMIN_RESCAN, w!("管理员重扫"))? };
    let _ = unsafe { ShowWindow(admin_rescan, SW_HIDE) };

    let list = unsafe {
        create_control(
            WS_EX_CLIENTEDGE,
            WC_LISTVIEWW,
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | LVS_REPORT | LVS_SHOWSELALWAYS),
            parent,
            300,
        )?
    };
    unsafe {
        SendMessageW(
            list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            WPARAM(0),
            LPARAM((LVS_EX_FULLROWSELECT | LVS_EX_GRIDLINES | LVS_EX_DOUBLEBUFFER) as isize),
        );
    }
    let browser_list = unsafe {
        create_control(
            WS_EX_CLIENTEDGE,
            WC_LISTVIEWW,
            PCWSTR::null(),
            WINDOW_STYLE(
                WS_CHILD.0 | LVS_REPORT | LVS_SHOWSELALWAYS | LVS_OWNERDATA | LVS_SINGLESEL,
            ),
            parent,
            302,
        )?
    };
    unsafe {
        SendMessageW(
            browser_list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            WPARAM(0),
            LPARAM((LVS_EX_FULLROWSELECT | LVS_EX_GRIDLINES | LVS_EX_DOUBLEBUFFER) as isize),
        );
        set_list_columns(browser_list, &BROWSER_COLUMNS);
    }

    let details = unsafe {
        create_control(
            WS_EX_CLIENTEDGE,
            w!("EDIT"),
            PCWSTR::null(),
            WINDOW_STYLE(
                WS_CHILD.0
                    | WS_VISIBLE.0
                    | WS_VSCROLL.0
                    | ES_MULTILINE as u32
                    | ES_READONLY as u32
                    | ES_AUTOVSCROLL as u32,
            ),
            parent,
            301,
        )?
    };
    let placeholder = unsafe { create_static(parent, w!("正在准备页面……"))? };
    let _ = unsafe { ShowWindow(placeholder, SW_HIDE) };
    let status = unsafe { create_static(parent, w!("准备扫描本机 USB 历史……"))? };
    let (sender, receiver) = mpsc::channel();

    Ok(WindowState {
        page: Page::Usb,
        title,
        list,
        browser_list,
        details,
        placeholder,
        status,
        refresh,
        admin_rescan,
        nav_buttons,
        sender,
        receiver,
        report: None,
        scanning: false,
    })
}

unsafe fn create_button(parent: HWND, id: i32, text: PCWSTR) -> Result<HWND> {
    unsafe {
        create_control(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            text,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            parent,
            id,
        )
    }
}

unsafe fn create_static(parent: HWND, text: PCWSTR) -> Result<HWND> {
    unsafe {
        create_control(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            text,
            WS_CHILD | WS_VISIBLE,
            parent,
            0,
        )
    }
}

unsafe fn create_control(
    ex_style: WINDOW_EX_STYLE,
    class: PCWSTR,
    text: PCWSTR,
    style: WINDOW_STYLE,
    parent: HWND,
    id: i32,
) -> Result<HWND> {
    let instance = unsafe { GetModuleHandleW(None)? };
    unsafe {
        CreateWindowExW(
            ex_style,
            class,
            text,
            style,
            0,
            0,
            0,
            0,
            parent,
            HMENU(id as isize as *mut c_void),
            instance,
            None,
        )
    }
}

unsafe fn set_list_columns(list: HWND, columns: &[(&str, i32); 7]) {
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

unsafe fn handle_command(window: HWND, state: &mut WindowState, id: i32) {
    match id {
        ID_NAV_OVERVIEW => unsafe { show_page(window, state, Page::Overview) },
        ID_NAV_USB => unsafe { show_page(window, state, Page::Usb) },
        ID_NAV_NETWORK => unsafe { show_page(window, state, Page::Network) },
        ID_NAV_BROWSER => unsafe { show_page(window, state, Page::Browser) },
        ID_NAV_SOURCES => unsafe { show_page(window, state, Page::Sources) },
        ID_REFRESH => unsafe { start_scan(window, state) },
        ID_ADMIN_RESCAN => unsafe { launch_elevated_copy(window) },
        _ => {}
    }
}

/// 按需向浏览器虚拟列表提供当前可见单元格文本，避免一次创建数万行控件数据。
unsafe fn handle_notify(state: &WindowState, lparam: LPARAM) {
    if lparam.0 == 0 {
        return;
    }
    let header = unsafe { &*(lparam.0 as *const NMHDR) };
    if header.hwndFrom != state.browser_list || header.code != LVN_GETDISPINFOW {
        return;
    }
    let display = unsafe { &mut *(lparam.0 as *mut NMLVDISPINFOW) };
    if display.item.iItem < 0 || display.item.iSubItem < 0 {
        return;
    }
    let Some(visit) = state
        .report
        .as_ref()
        .and_then(|report| report.browser.visits.get(display.item.iItem as usize))
    else {
        return;
    };
    let values = browser_row_values(visit);
    let Some(value) = values.get(display.item.iSubItem as usize) else {
        return;
    };
    unsafe { copy_to_list_buffer(&display.item, value) };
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

/// 后台读取 Windows 数据源，完成后只向窗口投递一个轻量通知消息。
unsafe fn start_scan(window: HWND, state: &mut WindowState) {
    if state.scanning {
        return;
    }
    state.scanning = true;
    let _ = unsafe { EnableWindow(state.refresh, false) };
    let _ = set_text(
        state.status,
        "正在读取 USB、网络和浏览器历史；窗口可继续操作……",
    );
    let sender = state.sender.clone();
    let window_handle = window.0 as usize;

    thread::spawn(move || {
        let report = crate::collect_scan_report();
        if sender.send(report).is_ok() {
            let window = HWND(window_handle as *mut c_void);
            let _ = unsafe { PostMessageW(window, WM_SCAN_COMPLETE, WPARAM(0), LPARAM(0)) };
        }
    });
}

unsafe fn render_usb_report(state: &WindowState, report: &UsbScanReport) {
    unsafe { set_list_columns(state.list, &USB_COLUMNS) };
    for (row_index, device) in report.devices.iter().enumerate() {
        let values = usb_row_values(device);
        unsafe { insert_list_row(state.list, row_index, &values) };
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
    let _ = set_text(state.status, &usb_scan_summary(report));
}

unsafe fn render_network_report(state: &WindowState, report: &NetworkScanReport) {
    unsafe { set_list_columns(state.list, &NETWORK_COLUMNS) };
    for (row_index, event) in report.events.iter().enumerate() {
        let values = network_row_values(event);
        unsafe { insert_list_row(state.list, row_index, &values) };
    }
    let details = report
        .sources
        .iter()
        .map(source_status_text)
        .collect::<Vec<_>>()
        .join("\r\n");
    let _ = set_text(state.details, &details);
    let _ = set_text(state.status, &network_scan_summary(report));
}

unsafe fn render_browser_report(state: &WindowState, report: &BrowserScanReport) {
    unsafe {
        SendMessageW(
            state.browser_list,
            LVM_SETITEMCOUNT,
            WPARAM(report.visits.len()),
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
    let _ = set_text(state.details, &details.join("\r\n"));
    let _ = set_text(state.status, &browser_scan_summary(report));
}

unsafe fn render_source_details(state: &WindowState, report: &ScanReport) {
    let mut lines = vec!["USB 数据源".to_string()];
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

unsafe fn update_admin_button(state: &WindowState) {
    let Some(report) = state.report.as_ref() else {
        return;
    };
    let needs_admin = report
        .usb
        .sources
        .iter()
        .chain(report.network.sources.iter())
        .chain(report.browser.sources.iter())
        .any(|source| source.state == SourceState::AccessDenied);
    let _ = unsafe {
        ShowWindow(
            state.admin_rescan,
            if needs_admin { SW_SHOW } else { SW_HIDE },
        )
    };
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

unsafe fn show_page(window: HWND, state: &mut WindowState, page: Page) {
    state.page = page;
    let show_standard_list = matches!(page, Page::Usb | Page::Network);
    let show_browser_list = page == Page::Browser;
    let show_details = show_standard_list || show_browser_list || page == Page::Sources;
    let show_placeholder = !show_details;

    let _ = unsafe {
        ShowWindow(
            state.list,
            if show_standard_list { SW_SHOW } else { SW_HIDE },
        )
    };
    let _ = unsafe {
        ShowWindow(
            state.browser_list,
            if show_browser_list { SW_SHOW } else { SW_HIDE },
        )
    };
    let _ = unsafe { ShowWindow(state.details, if show_details { SW_SHOW } else { SW_HIDE }) };
    let _ = unsafe {
        ShowWindow(
            state.placeholder,
            if show_placeholder { SW_SHOW } else { SW_HIDE },
        )
    };
    let _ = unsafe { ShowWindow(state.refresh, SW_SHOW) };

    match page {
        Page::Overview => {
            let _ = set_text(state.title, "概览");
            let text = state
                .report
                .as_ref()
                .map(|report| {
                    format!(
                        "{}\r\n{}\r\n{}",
                        usb_scan_summary(&report.usb),
                        network_scan_summary(&report.network),
                        browser_scan_summary(&report.browser)
                    )
                })
                .unwrap_or_else(|| "正在读取本机历史数据……".to_string());
            let _ = set_text(state.placeholder, &text);
        }
        Page::Usb => {
            let _ = set_text(state.title, "USB 插拔历史");
            if let Some(report) = state.report.as_ref() {
                unsafe { render_usb_report(state, &report.usb) };
            }
        }
        Page::Network => {
            let _ = set_text(state.title, "有线与无线网络记录");
            if let Some(report) = state.report.as_ref() {
                unsafe { render_network_report(state, &report.network) };
            }
        }
        Page::Browser => {
            let _ = set_text(state.title, "浏览器访问记录");
            if let Some(report) = state.report.as_ref() {
                unsafe { render_browser_report(state, &report.browser) };
            }
        }
        Page::Sources => {
            let _ = set_text(state.title, "数据源说明");
            if let Some(report) = state.report.as_ref() {
                unsafe { render_source_details(state, report) };
            }
        }
    }
    unsafe { layout_controls(window, state) };
}

unsafe fn layout_controls(window: HWND, state: &WindowState) {
    let mut client = RECT::default();
    if unsafe { GetClientRect(window, &mut client) }.is_err() {
        return;
    }
    let width = (client.right - client.left).max(640);
    let height = (client.bottom - client.top).max(420);
    let nav_width = 170;
    let content_x = nav_width + 20;
    let content_width = width - content_x - 20;

    for (index, button) in state.nav_buttons.iter().enumerate() {
        let _ = unsafe { MoveWindow(*button, 12, 24 + index as i32 * 44, 145, 34, true) };
    }
    let _ = unsafe { MoveWindow(state.title, content_x, 20, content_width - 250, 32, true) };
    let _ = unsafe { MoveWindow(state.refresh, width - 135, 18, 115, 32, true) };
    let _ = unsafe { MoveWindow(state.admin_rescan, width - 265, 18, 120, 32, true) };
    let _ = unsafe {
        MoveWindow(
            state.status,
            content_x,
            height - 34,
            content_width,
            22,
            true,
        )
    };

    if matches!(state.page, Page::Usb | Page::Network | Page::Browser) {
        let list_height = (height - 255).max(170);
        let active_list = if state.page == Page::Browser {
            state.browser_list
        } else {
            state.list
        };
        let _ = unsafe { MoveWindow(active_list, content_x, 65, content_width, list_height, true) };
        let _ = unsafe {
            MoveWindow(
                state.details,
                content_x,
                75 + list_height,
                content_width,
                height - list_height - 120,
                true,
            )
        };
    } else {
        let _ = unsafe {
            MoveWindow(
                state.details,
                content_x,
                65,
                content_width,
                height - 115,
                true,
            )
        };
        let _ = unsafe {
            MoveWindow(
                state.placeholder,
                content_x,
                75,
                content_width,
                height - 125,
                true,
            )
        };
    }
}

/// 只有用户主动点击后才通过 UAC 启动同一程序；原窗口和数据不会被修改。
unsafe fn launch_elevated_copy(parent: HWND) {
    let Ok(executable) = std::env::current_exe() else {
        let _ = unsafe {
            MessageBoxW(
                parent,
                w!("无法定位当前程序。"),
                w!("管理员重扫失败"),
                MB_OK | MB_ICONERROR,
            )
        };
        return;
    };
    let executable = wide(&executable.to_string_lossy());
    let result = unsafe {
        ShellExecuteW(
            parent,
            w!("runas"),
            PCWSTR(executable.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        let _ = unsafe {
            MessageBoxW(
                parent,
                w!("未能启动管理员扫描；当前普通权限结果仍然可用。"),
                w!("管理员重扫"),
                MB_OK | MB_ICONWARNING,
            )
        };
    }
}

unsafe fn window_state(window: HWND) -> Option<&'static mut WindowState> {
    let pointer = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *mut WindowState;
    unsafe { pointer.as_mut() }
}

/// `SetWindowLongPtrW` 在 32 位目标上由系统头文件映射为 `SetWindowLongW`。
#[cfg(target_pointer_width = "64")]
unsafe fn store_window_state(window: HWND, state: *mut WindowState) {
    unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, state as isize) };
}

#[cfg(target_pointer_width = "32")]
unsafe fn store_window_state(window: HWND, state: *mut WindowState) {
    unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, state as i32) };
}

fn set_text(control: HWND, value: &str) -> Result<()> {
    let value = wide(value);
    unsafe { SetWindowTextW(control, PCWSTR(value.as_ptr())) }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
