use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, COLOR_GRAYTEXT, COLOR_WINDOW, DT_CENTER, DT_SINGLELINE, DT_VCENTER,
    DrawFocusRect, DrawTextW, FillRect, GetSysColor, GetSysColorBrush, HBRUSH, HDC, HFONT, HGDIOBJ,
    InvalidateRect, RestoreDC, SaveDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemServices::SS_ICON;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, PCWSTR, PWSTR, Result, w};

use crate::app::{ScanMessage, scan_message_from_result};
use crate::filter::HistoryFilter;
use crate::presentation::{
    browser_scan_summary, network_scan_summary, source_status_text, usb_scan_summary,
};
use crate::{ScanReport, WM_EXPORT_COMPLETE, WM_SCAN_COMPLETE, WM_SCAN_PROGRESS};

mod about;
mod bluetooth;
mod device_tabs;
mod mobile;
mod system;
mod tables;
#[allow(dead_code)]
mod theme;
mod usb;
use tables::{
    BROWSER_COLUMNS, handle_notify, render_browser_report, render_network_report,
    render_source_details, set_list_columns,
};
use theme::{COLOR_SURFACE, COLOR_TEXT, ThemeResources, UiMetrics, nav_is_selected};

const WINDOW_CLASS: PCWSTR = w!("LocalHistoryViewerWindow");

const ID_NAV_OVERVIEW: i32 = 100;
const ID_NAV_USB: i32 = 101;
const ID_NAV_NETWORK: i32 = 102;
const ID_NAV_BROWSER: i32 = 103;
const ID_NAV_SOURCES: i32 = 104;
const ID_NAV_ABOUT: i32 = 105;
const ID_NAV_SYSTEM: i32 = 106;
const ID_NAV_MOBILE: i32 = 107;
const ID_NAV_BLUETOOTH: i32 = 108;
const ID_REFRESH: i32 = 200;
const ID_EXPORT_PDF: i32 = 201;
const ID_APPLY_FILTER: i32 = 202;
const ID_CLEAR_FILTER: i32 = 203;
const ID_SEARCH: i32 = 210;
const ID_DATE_FROM: i32 = 211;
const ID_DATE_TO: i32 = 212;

/// 客户区中的物理像素矩形；所有边界均由同一个纯布局函数计算。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct UiRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl UiRect {
    fn width(self) -> i32 {
        self.right - self.left
    }

    fn height(self) -> i32 {
        self.bottom - self.top
    }
}

/// 主窗口全部固定控件的位置。
///
/// `calculate_layout` 接收真实客户区物理像素，常量则统一按 96 DPI 逻辑像素缩放；
/// 这样 Win7 系统 DPI 模式下不会发生某些控件缩放、另一些仍使用裸坐标的问题。
#[derive(Clone, Debug, PartialEq, Eq)]
struct UiLayout {
    sidebar: UiRect,
    nav_buttons: [UiRect; 9],
    header_icon: UiRect,
    title: UiRect,
    export_pdf: UiRect,
    refresh: UiRect,
    common_filters: UiRect,
    filter_labels: [UiRect; 3],
    search: UiRect,
    date_from: UiRect,
    date_to: UiRect,
    apply_filter: UiRect,
    clear_filter: UiRect,
    usb_filters: UiRect,
    usb_action_label: UiRect,
    usb_action_filter: UiRect,
    usb_confidence_label: UiRect,
    usb_confidence_filter: UiRect,
    usb_tabs: UiRect,
    usb_list: UiRect,
    usb_details: UiRect,
    history_list: UiRect,
    history_details: UiRect,
    source_details: UiRect,
    placeholder: UiRect,
    about_icon: UiRect,
    about_text: UiRect,
    status: UiRect,
}

/// 最小化过程中 Windows 会发送 0×0 客户区；该状态没有可布局内容。
fn client_area_is_layoutable(width: i32, height: i32) -> bool {
    width > 0 && height > 0
}

/// `AdjustWindowRectEx` 失败时的保守回退值，仍保持原先的 DPI 缩放行为。
fn minimum_track_size_fallback(metrics: UiMetrics) -> (i32, i32) {
    (metrics.scale(1024), metrics.scale(720))
}

/// 把目标客户区换算成无菜单主窗口的外框尺寸。
///
/// Windows 7 提供 `AdjustWindowRectEx`，无需也不能使用较新的逐 DPI 版本。
fn minimum_track_size(metrics: UiMetrics) -> (i32, i32) {
    let fallback = minimum_track_size_fallback(metrics);
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: fallback.0,
        bottom: fallback.1,
    };
    if unsafe {
        AdjustWindowRectEx(
            &mut rect,
            WS_OVERLAPPEDWINDOW,
            false,
            WINDOW_EX_STYLE::default(),
        )
    }
    .is_ok()
    {
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width > 0 && height > 0 {
            return (width, height);
        }
    }
    fallback
}

/// 从系统 DPI 和客户区大小生成唯一布局。
fn calculate_layout(metrics: UiMetrics, width: i32, height: i32) -> UiLayout {
    let scale = |value| metrics.scale(value);
    let rect = |left, top, width, height| UiRect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    };

    let margin = scale(16);
    let content_left = margin + scale(184) + margin;
    let content_right = width - margin;
    let content_width = (content_right - content_left).max(1);
    let header_top = margin;
    let button_height = scale(36);
    let refresh = rect(
        content_right - scale(120),
        header_top,
        scale(120),
        button_height,
    );
    let export_pdf = rect(
        refresh.left - margin - scale(144),
        header_top,
        scale(144),
        button_height,
    );
    let header_icon = rect(content_left, header_top + scale(2), scale(32), scale(32));
    let title = UiRect {
        left: header_icon.right + scale(12),
        top: header_top,
        right: (export_pdf.left - margin).max(content_left + 1),
        bottom: header_top + scale(40),
    };

    let nav_buttons = std::array::from_fn(|index| {
        rect(margin, scale(72 + index as i32 * 42), scale(168), scale(34))
    });
    let sidebar = rect(0, 0, scale(200), height);

    let common_top = scale(72);
    let filter_height = scale(32);
    let common_filters = rect(content_left, common_top, content_width, filter_height);
    let label_top = common_top + scale(6);
    let label_height = scale(20);
    let filter_labels = [
        rect(content_left, label_top, scale(44), label_height),
        rect(
            content_left + scale(232),
            label_top,
            scale(44),
            label_height,
        ),
        rect(
            content_left + scale(400),
            label_top,
            scale(44),
            label_height,
        ),
    ];
    let search = rect(
        content_left + scale(48),
        common_top,
        scale(176),
        filter_height,
    );
    let date_from = rect(
        content_left + scale(280),
        common_top,
        scale(104),
        filter_height,
    );
    let date_to = rect(
        content_left + scale(448),
        common_top,
        scale(104),
        filter_height,
    );
    let apply_filter = rect(
        content_left + scale(560),
        common_top,
        scale(56),
        filter_height,
    );
    let clear_filter = rect(
        content_left + scale(624),
        common_top,
        scale(56),
        filter_height,
    );

    let usb_top = scale(112);
    let usb_filters = rect(content_left, usb_top, content_width, filter_height);
    let usb_action_label = rect(content_left, usb_top + scale(6), scale(48), label_height);
    // ComboBox 的窗口高度同时决定下拉列表高度；选择框本身仍由系统按字体绘制。
    let usb_action_filter = rect(content_left + scale(52), usb_top, scale(164), scale(180));
    let usb_confidence_label = rect(
        content_left + scale(232),
        usb_top + scale(6),
        scale(92),
        label_height,
    );
    let usb_confidence_filter = rect(content_left + scale(328), usb_top, scale(176), scale(180));

    let status = rect(
        content_left,
        height - margin - scale(42),
        content_width,
        scale(42),
    );
    let details_bottom = status.top - margin;
    let details_top = details_bottom - scale(136);
    let usb_details = UiRect {
        left: content_left,
        top: details_top,
        right: content_right,
        bottom: details_bottom,
    };
    let tabs_top = scale(152);
    let tabs_bottom = details_top - scale(8);
    let usb_tabs = UiRect {
        left: content_left,
        top: tabs_top,
        right: content_right,
        bottom: tabs_bottom,
    };
    let usb_list = UiRect {
        left: content_left + scale(8),
        top: tabs_top + scale(30),
        right: content_right - scale(8),
        bottom: tabs_bottom - scale(8),
    };
    let history_list = UiRect {
        left: content_left,
        top: usb_top,
        right: content_right,
        bottom: tabs_bottom,
    };
    let history_details = usb_details;
    let source_details = UiRect {
        left: content_left,
        top: common_top,
        right: content_right,
        bottom: details_bottom,
    };
    let about_icon = rect(content_left, common_top, scale(96), scale(96));
    let about_text = UiRect {
        left: about_icon.right + scale(24),
        top: common_top,
        right: content_right,
        bottom: details_bottom,
    };

    UiLayout {
        sidebar,
        nav_buttons,
        header_icon,
        title,
        export_pdf,
        refresh,
        common_filters,
        filter_labels,
        search,
        date_from,
        date_to,
        apply_filter,
        clear_filter,
        usb_filters,
        usb_action_label,
        usb_action_filter,
        usb_confidence_label,
        usb_confidence_filter,
        usb_tabs,
        usb_list,
        usb_details,
        history_list,
        history_details,
        source_details,
        placeholder: source_details,
        about_icon,
        about_text,
        status,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Overview,
    System,
    Usb,
    Mobile,
    Bluetooth,
    Network,
    Browser,
    Sources,
    About,
}

/// 主窗口持有的少量控件状态；采集任务通过标准库通道返回，避免阻塞消息循环。
struct WindowState {
    // 子窗口随父窗口先销毁，随后 `WindowState` 才释放其独占的 GDI 字体和画刷。
    theme: ThemeResources,
    page: Page,
    header_icon: HWND,
    title: HWND,
    list: HWND,
    browser_list: HWND,
    usb: usb::UsbControls,
    device_tabs: device_tabs::DeviceTabControls,
    details: HWND,
    placeholder: HWND,
    about_icon: HWND,
    about_text: HWND,
    about_icon_loaded: bool,
    status: HWND,
    refresh: HWND,
    export_pdf: HWND,
    search: HWND,
    date_from: HWND,
    date_to: HWND,
    apply_filter: HWND,
    clear_filter: HWND,
    filter_labels: [HWND; 3],
    nav_buttons: [HWND; 9],
    sender: Sender<ScanMessage>,
    receiver: Receiver<ScanMessage>,
    export_sender: Sender<ExportMessage>,
    export_receiver: Receiver<ExportMessage>,
    report: Option<ScanReport>,
    filter: HistoryFilter,
    browser_indices: RefCell<Vec<usize>>,
    sort_page: Option<Page>,
    sort_column: usize,
    sort_ascending: bool,
    scanning: bool,
    exporting: bool,
}

#[derive(Debug)]
enum ExportMessage {
    Complete(crate::pdf::PdfExport),
    Failed(String),
}

/// 资源 ID 1 由 build.rs 嵌入；`LR_SHARED` 句柄由系统管理，不调用 `DestroyIcon`。
fn load_shared_icon(instance: windows::Win32::Foundation::HINSTANCE, size: i32) -> Option<HICON> {
    let resource = PCWSTR(1usize as *const u16);
    unsafe {
        LoadImageW(instance, resource, IMAGE_ICON, size, size, LR_SHARED)
            .ok()
            .map(|handle| HICON(handle.0))
    }
}

/// 初始化 Win32 控件并运行主窗口消息循环。
pub fn run() -> Result<()> {
    unsafe {
        // Windows 7 已支持系统 DPI 感知；失败时仍可使用系统默认缩放运行。
        let _ = SetProcessDPIAware();
        let metrics = UiMetrics::new(theme::system_dpi(HWND::default()));
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: common_control_classes(),
        })
        .ok()?;

        let module = GetModuleHandleW(None)?;
        let instance = module.into();
        let large_icon = load_shared_icon(instance, metrics.scale(32));
        let small_icon = load_shared_icon(instance, metrics.scale(16));
        let window_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: large_icon.unwrap_or_default(),
            hIconSm: small_icon.unwrap_or_default(),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            lpszClassName: WINDOW_CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&window_class) == 0 {
            return Err(Error::from_win32());
        }

        let title = wide(&about::window_title());
        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            WINDOW_CLASS,
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            metrics.scale(1280),
            metrics.scale(800),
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

/// 仅初始化本程序实际使用的 common-controls 类。
///
/// Button、Edit、Static 属于 User32 基础类，不需要 `ICC_STANDARD_CLASSES`。实机上把
/// 该标志与 ListView/Tab 组合会令 `InitCommonControlsEx` 返回 FALSE，且
/// `GetLastError` 仍可能是 0；FALSE 依然是初始化失败，不能当作成功继续启动。
fn common_control_classes() -> INITCOMMONCONTROLSEX_ICC {
    INITCOMMONCONTROLSEX_ICC(ICC_LISTVIEW_CLASSES.0 | ICC_TAB_CLASSES.0)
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
        WM_GETMINMAXINFO => {
            if lparam.0 != 0 {
                let limits = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
                // `ptMinTrackSize` 是外窗尺寸；先缩放目标客户区，再加上当前系统非客户区。
                let metrics = UiMetrics::new(theme::system_dpi(HWND::default()));
                let (width, height) = minimum_track_size(metrics);
                limits.ptMinTrackSize.x = width;
                limits.ptMinTrackSize.y = height;
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            if let Some(state) = unsafe { window_state(window) } {
                let id = (wparam.0 & 0xffff) as i32;
                let notification = ((wparam.0 >> 16) & 0xffff) as u16;
                unsafe { handle_command(window, state, id, notification) };
            }
            LRESULT(0)
        }
        WM_DRAWITEM => {
            if let Some(state) = unsafe { window_state(window) }
                && unsafe { draw_navigation_button(state, lparam) }
            {
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_ERASEBKGND => {
            if let Some(state) = unsafe { window_state(window) }
                && unsafe { erase_window_background(window, state, wparam) }
            {
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_CTLCOLORSTATIC => {
            if let Some(state) = unsafe { window_state(window) }
                && let Some(brush) = unsafe { static_control_background(state, wparam, lparam) }
            {
                return LRESULT(brush.0 as isize);
            }
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_NOTIFY => {
            if let Some(state) = unsafe { window_state(window) } {
                if let Some(result) = unsafe { usb::handle_notify(state, lparam) } {
                    return result;
                }
                if let Some(result) = unsafe { device_tabs::handle_notify(state, lparam) } {
                    return result;
                }
                if let Some(result) = unsafe { handle_notify(state, lparam) } {
                    return result;
                }
            }
            LRESULT(0)
        }
        WM_SCAN_COMPLETE => {
            if let Some(state) = unsafe { window_state(window) } {
                match state.receiver.try_recv() {
                    Ok(ScanMessage::Complete(mut report)) => {
                        report
                            .usb
                            .devices
                            .sort_by(|left, right| right.install_time.cmp(&left.install_time));
                        state.scanning = false;
                        let _ = unsafe { EnableWindow(state.refresh, true) };
                        state.report = Some(report);
                        let _ = unsafe { EnableWindow(state.export_pdf, !state.exporting) };
                        unsafe { show_page(window, state, state.page) };
                    }
                    Ok(ScanMessage::Failed(message)) => {
                        state.scanning = false;
                        let _ = unsafe { EnableWindow(state.refresh, true) };
                        let _ = unsafe {
                            EnableWindow(
                                state.export_pdf,
                                state.report.is_some() && !state.exporting,
                            )
                        };
                        let message = if state.page == Page::Usb {
                            format!("{message} {}", usb::USB_FIXED_WARNING)
                        } else {
                            message.to_string()
                        };
                        let _ = set_text(state.status, &message);
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_EXPORT_COMPLETE => {
            if let Some(state) = unsafe { window_state(window) } {
                match state.export_receiver.try_recv() {
                    Ok(ExportMessage::Complete(exported)) => {
                        state.exporting = false;
                        let _ = unsafe { EnableWindow(state.export_pdf, !state.scanning) };
                        let message = format!(
                            "PDF 报告与 SHA-256 校验文件已生成。\r\n\r\n校验文件：{}\r\nSHA-256：{}",
                            exported.checksum_path.display(),
                            exported.sha256
                        );
                        let _ = set_text(state.status, "PDF 报告导出完成。");
                        let message = wide(&message);
                        let _ = unsafe {
                            MessageBoxW(
                                window,
                                PCWSTR(message.as_ptr()),
                                w!("导出完成"),
                                MB_OK | MB_ICONINFORMATION,
                            )
                        };
                    }
                    Ok(ExportMessage::Failed(error)) => {
                        state.exporting = false;
                        let _ = unsafe { EnableWindow(state.export_pdf, !state.scanning) };
                        let _ = set_text(state.status, &format!("PDF 导出失败：{error}"));
                        let error = wide(&error);
                        let _ = unsafe {
                            MessageBoxW(
                                window,
                                PCWSTR(error.as_ptr()),
                                w!("PDF 导出失败"),
                                MB_OK | MB_ICONERROR,
                            )
                        };
                    }
                    Err(_) => {}
                }
            }
            LRESULT(0)
        }
        WM_SCAN_PROGRESS => {
            if let Some(state) = unsafe { window_state(window) }
                && let Ok(ScanMessage::Progress(progress)) = state.receiver.try_recv()
            {
                let text = if state.page == Page::Usb {
                    format!("{progress} {}", usb::USB_FIXED_WARNING)
                } else {
                    progress.to_string()
                };
                let _ = set_text(state.status, &text);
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

/// 绘制左侧导航按钮，并保留系统提供的焦点矩形和键盘点击语义。
///
/// owner-draw 只改变视觉：选中页面还有一条独立的亮蓝指示条，不能仅靠颜色辨识；
/// `SaveDC`/`RestoreDC` 确保字体、文字色和透明背景不会泄漏到后续 GDI 绘制。
unsafe fn draw_navigation_button(state: &WindowState, lparam: LPARAM) -> bool {
    if lparam.0 == 0 {
        return false;
    }
    let item = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
    let Ok(command_id) = i32::try_from(item.CtlID) else {
        return false;
    };
    if item.CtlType != ODT_BUTTON
        || !matches!(
            command_id,
            ID_NAV_OVERVIEW
                | ID_NAV_SYSTEM
                | ID_NAV_USB
                | ID_NAV_MOBILE
                | ID_NAV_BLUETOOTH
                | ID_NAV_NETWORK
                | ID_NAV_BROWSER
                | ID_NAV_SOURCES
                | ID_NAV_ABOUT
        )
        || item.hDC.0.is_null()
    {
        return false;
    }

    let saved_dc = unsafe { SaveDC(item.hDC) };
    if saved_dc == 0 {
        return false;
    }
    let disabled = item.itemState.0 & (ODS_DISABLED.0 | ODS_GRAYED.0) != 0;
    let pressed = item.itemState.0 & ODS_SELECTED.0 != 0;
    let selected = nav_is_selected(state.page, command_id);
    let background = if disabled {
        unsafe { GetSysColorBrush(COLOR_BTNFACE) }
    } else if selected {
        state.theme.primary_brush
    } else if pressed {
        state.theme.accent_brush
    } else {
        state.theme.sidebar_brush
    };
    let background = if background.0.is_null() {
        unsafe { GetSysColorBrush(COLOR_BTNFACE) }
    } else {
        background
    };
    let _ = unsafe { FillRect(item.hDC, &item.rcItem, background) };

    if selected && !disabled {
        let indicator = RECT {
            left: item.rcItem.left,
            top: item.rcItem.top,
            right: item.rcItem.left + state.theme.metrics.scale(4),
            bottom: item.rcItem.bottom,
        };
        let accent = if state.theme.accent_brush.0.is_null() {
            unsafe { GetSysColorBrush(COLOR_BTNFACE) }
        } else {
            state.theme.accent_brush
        };
        let _ = unsafe { FillRect(item.hDC, &indicator, accent) };
    }

    if !state.theme.nav_font.0.is_null() {
        unsafe { SelectObject(item.hDC, HGDIOBJ(state.theme.nav_font.0)) };
    }
    unsafe {
        SetBkMode(item.hDC, TRANSPARENT);
        SetTextColor(
            item.hDC,
            if disabled {
                windows::Win32::Foundation::COLORREF(GetSysColor(COLOR_GRAYTEXT))
            } else if selected || pressed {
                COLOR_SURFACE
            } else {
                COLOR_TEXT
            },
        );
    }
    let mut text = [0u16; 128];
    let copied = unsafe { GetWindowTextW(item.hwndItem, &mut text) }.max(0) as usize;
    if copied > 0 {
        let copied = copied.min(text.len());
        let mut text_rect = item.rcItem;
        unsafe {
            DrawTextW(
                item.hDC,
                &mut text[..copied],
                &mut text_rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
    }
    if item.itemState.0 & ODS_FOCUS.0 != 0 || pressed {
        let focus = RECT {
            left: item.rcItem.left + state.theme.metrics.scale(3),
            top: item.rcItem.top + state.theme.metrics.scale(3),
            right: item.rcItem.right - state.theme.metrics.scale(3),
            bottom: item.rcItem.bottom - state.theme.metrics.scale(3),
        };
        if focus.right > focus.left && focus.bottom > focus.top {
            let _ = unsafe { DrawFocusRect(item.hDC, &focus) };
        }
    }
    let _ = unsafe { RestoreDC(item.hDC, saved_dc) };
    true
}

/// 擦除时先铺满内容背景，再覆盖左侧导航区域，避免窗口缩放时出现白色闪烁。
unsafe fn erase_window_background(window: HWND, state: &WindowState, wparam: WPARAM) -> bool {
    let dc = HDC(wparam.0 as *mut c_void);
    if dc.0.is_null() {
        return false;
    }
    let mut client = RECT::default();
    if unsafe { GetClientRect(window, &mut client) }.is_err() {
        return false;
    }
    let background = valid_brush(state.theme.background_brush, COLOR_WINDOW);
    let sidebar = valid_brush(state.theme.sidebar_brush, COLOR_WINDOW);
    let layout = calculate_layout(
        state.theme.metrics,
        client.right - client.left,
        client.bottom - client.top,
    );
    let sidebar_rect = RECT {
        left: layout.sidebar.left,
        top: layout.sidebar.top,
        right: layout.sidebar.right,
        bottom: layout.sidebar.bottom,
    };
    unsafe { FillRect(dc, &client, background) != 0 && FillRect(dc, &sidebar_rect, sidebar) != 0 }
}

/// STATIC 控件使用透明文字背景；Edit、ListView 和 ComboBox 不经过这里，保持系统配色。
unsafe fn static_control_background(
    state: &WindowState,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<HBRUSH> {
    let dc = HDC(wparam.0 as *mut c_void);
    let control = HWND(lparam.0 as *mut c_void);
    let known_static = control == state.title
        || control == state.header_icon
        || control == state.status
        || control == state.placeholder
        || control == state.about_icon
        || state.filter_labels.contains(&control)
        || control == state.usb.action_label
        || control == state.usb.confidence_label;
    if dc.0.is_null() || !known_static {
        return None;
    }
    unsafe {
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLOR_TEXT);
    }
    Some(valid_brush(state.theme.background_brush, COLOR_WINDOW))
}

fn valid_brush(brush: HBRUSH, fallback: windows::Win32::Graphics::Gdi::SYS_COLOR_INDEX) -> HBRUSH {
    if brush.0.is_null() {
        unsafe { GetSysColorBrush(fallback) }
    } else {
        brush
    }
}

/// 创建全部固定控件；后续页面复用同一内容区，减少窗口和状态数量。
unsafe fn create_window_state(parent: HWND) -> Result<WindowState> {
    let theme = ThemeResources::create(parent);
    let nav_buttons = [
        unsafe { create_nav_button(parent, ID_NAV_OVERVIEW, w!("概览"))? },
        unsafe { create_nav_button(parent, ID_NAV_SYSTEM, w!("计算机信息"))? },
        unsafe { create_nav_button(parent, ID_NAV_USB, w!("USB 设备"))? },
        unsafe { create_nav_button(parent, ID_NAV_MOBILE, w!("手机设备"))? },
        unsafe { create_nav_button(parent, ID_NAV_BLUETOOTH, w!("蓝牙设备"))? },
        unsafe { create_nav_button(parent, ID_NAV_NETWORK, w!("网络记录"))? },
        unsafe { create_nav_button(parent, ID_NAV_BROWSER, w!("浏览器记录"))? },
        unsafe { create_nav_button(parent, ID_NAV_SOURCES, w!("数据源说明"))? },
        unsafe { create_nav_button(parent, ID_NAV_ABOUT, w!("关于软件"))? },
    ];
    let instance = unsafe { GetModuleHandleW(None)? }.into();
    let header_image = load_shared_icon(instance, theme.metrics.scale(32));
    let about_image = load_shared_icon(instance, theme.metrics.scale(96));
    let header_icon = unsafe { create_icon_static(parent)? };
    let about_icon = unsafe { create_icon_static(parent)? };
    unsafe {
        set_static_icon(header_icon, header_image);
        set_static_icon(about_icon, about_image);
    }
    if header_image.is_none() {
        let _ = unsafe { ShowWindow(header_icon, SW_HIDE) };
    }
    let _ = unsafe { ShowWindow(about_icon, SW_HIDE) };
    let title = unsafe { create_static(parent, w!("USB 设备历史"))? };
    let refresh = unsafe { create_button(parent, ID_REFRESH, w!("重新扫描"))? };
    let export_pdf = unsafe { create_button(parent, ID_EXPORT_PDF, w!("导出 PDF 报告"))? };
    let _ = unsafe { EnableWindow(export_pdf, false) };
    let filter_labels = [
        unsafe { create_static(parent, w!("搜索："))? },
        unsafe { create_static(parent, w!("开始："))? },
        unsafe { create_static(parent, w!("结束："))? },
    ];
    let search = unsafe { create_edit(parent, ID_SEARCH)? };
    let date_from = unsafe { create_edit(parent, ID_DATE_FROM)? };
    let date_to = unsafe { create_edit(parent, ID_DATE_TO)? };
    let apply_filter = unsafe { create_button(parent, ID_APPLY_FILTER, w!("筛选"))? };
    let clear_filter = unsafe { create_button(parent, ID_CLEAR_FILTER, w!("清除"))? };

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
        let _ = SetWindowTheme(list, w!("Explorer"), PCWSTR::null());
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
        let _ = SetWindowTheme(browser_list, w!("Explorer"), PCWSTR::null());
        set_list_columns(browser_list, &BROWSER_COLUMNS, theme.metrics);
    }
    let usb = unsafe { usb::UsbControls::create(parent, theme.metrics)? };
    let device_tabs = unsafe { device_tabs::DeviceTabControls::create(parent)? };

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
    let about_text = unsafe {
        create_control(
            WS_EX_CLIENTEDGE,
            w!("EDIT"),
            PCWSTR::null(),
            WINDOW_STYLE(
                WS_CHILD.0
                    | WS_VSCROLL.0
                    | ES_MULTILINE as u32
                    | ES_READONLY as u32
                    | ES_AUTOVSCROLL as u32,
            ),
            parent,
            303,
        )?
    };
    let _ = set_text(about_text, &about::about_text());
    let status = unsafe { create_static(parent, w!("准备扫描本机 USB 历史……"))? };
    let (sender, receiver) = mpsc::channel();
    let (export_sender, export_receiver) = mpsc::channel();

    let state = WindowState {
        theme,
        page: Page::Usb,
        header_icon,
        title,
        list,
        browser_list,
        usb,
        device_tabs,
        details,
        placeholder,
        about_icon,
        about_text,
        about_icon_loaded: about_image.is_some(),
        status,
        refresh,
        export_pdf,
        search,
        date_from,
        date_to,
        apply_filter,
        clear_filter,
        filter_labels,
        nav_buttons,
        sender,
        receiver,
        export_sender,
        export_receiver,
        report: None,
        filter: HistoryFilter::default(),
        browser_indices: RefCell::new(Vec::new()),
        sort_page: None,
        sort_column: 0,
        sort_ascending: true,
        scanning: false,
        exporting: false,
    };
    unsafe { apply_fonts(&state) };
    Ok(state)
}

/// 仅向非空 GDI 字体句柄发送 `WM_SETFONT`；资源不足时沿用控件默认字体。
unsafe fn set_control_font(control: HWND, font: HFONT) {
    if !font.0.is_null() {
        unsafe {
            SendMessageW(control, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
        }
    }
}

/// ListView 表头是独立子窗口，必须和列表本身一起设置字体。
unsafe fn set_list_font(list: HWND, font: HFONT) {
    unsafe { set_control_font(list, font) };
    let header = unsafe { SendMessageW(list, LVM_GETHEADER, WPARAM(0), LPARAM(0)) };
    if header.0 != 0 {
        unsafe { set_control_font(HWND(header.0 as *mut c_void), font) };
    }
}

/// 字体只影响显示；任何空句柄都会被忽略，不影响扫描、筛选和消息通知。
unsafe fn apply_fonts(state: &WindowState) {
    unsafe { set_control_font(state.title, state.theme.title_font) };
    for button in state.nav_buttons {
        unsafe { set_control_font(button, state.theme.nav_font) };
    }
    unsafe { set_control_font(state.status, state.theme.small_font) };

    for control in [
        state.refresh,
        state.export_pdf,
        state.search,
        state.date_from,
        state.date_to,
        state.apply_filter,
        state.clear_filter,
        state.filter_labels[0],
        state.filter_labels[1],
        state.filter_labels[2],
        state.details,
        state.placeholder,
        state.about_text,
    ] {
        unsafe { set_control_font(control, state.theme.body_font) };
    }
    unsafe {
        set_list_font(state.list, state.theme.body_font);
        set_list_font(state.browser_list, state.theme.body_font);
        state.usb.apply_font(state.theme.body_font);
        state.device_tabs.apply_font(state.theme.body_font);
    }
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

/// 只有左侧导航使用 owner-draw；扫描和筛选按钮继续采用系统主题与键盘行为。
unsafe fn create_nav_button(parent: HWND, id: i32, text: PCWSTR) -> Result<HWND> {
    unsafe {
        create_control(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            text,
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_OWNERDRAW as u32),
            parent,
            id,
        )
    }
}

/// 图标静态控件只引用共享资源；设置失败时调用方隐藏控件，主窗口仍可运行。
unsafe fn create_icon_static(parent: HWND) -> Result<HWND> {
    unsafe {
        create_control(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | SS_ICON.0),
            parent,
            0,
        )
    }
}

unsafe fn set_static_icon(control: HWND, icon: Option<HICON>) {
    if let Some(icon) = icon {
        unsafe {
            SendMessageW(control, STM_SETICON, WPARAM(icon.0 as usize), LPARAM(0));
        }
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

unsafe fn create_edit(parent: HWND, id: i32) -> Result<HWND> {
    unsafe {
        create_control(
            WS_EX_CLIENTEDGE,
            w!("EDIT"),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32),
            parent,
            id,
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

unsafe fn handle_command(window: HWND, state: &mut WindowState, id: i32, notification: u16) {
    match id {
        ID_NAV_OVERVIEW => unsafe { show_page(window, state, Page::Overview) },
        ID_NAV_SYSTEM => unsafe { show_page(window, state, Page::System) },
        ID_NAV_USB => unsafe { show_page(window, state, Page::Usb) },
        ID_NAV_MOBILE => unsafe { show_page(window, state, Page::Mobile) },
        ID_NAV_BLUETOOTH => unsafe { show_page(window, state, Page::Bluetooth) },
        ID_NAV_NETWORK => unsafe { show_page(window, state, Page::Network) },
        ID_NAV_BROWSER => unsafe { show_page(window, state, Page::Browser) },
        ID_NAV_SOURCES => unsafe { show_page(window, state, Page::Sources) },
        ID_NAV_ABOUT => unsafe { show_page(window, state, Page::About) },
        ID_REFRESH => unsafe { start_scan(window, state) },
        ID_EXPORT_PDF => unsafe { choose_and_start_export(window, state) },
        ID_APPLY_FILTER => unsafe { apply_filter(window, state, true) },
        ID_CLEAR_FILTER => unsafe { clear_filter(window, state) },
        usb::ID_USB_ACTION_FILTER | usb::ID_USB_CONFIDENCE_FILTER
            if notification == CBN_SELCHANGE as u16 && state.page == Page::Usb =>
        unsafe { apply_filter(window, state, false) },
        ID_SEARCH | ID_DATE_FROM | ID_DATE_TO
            if notification == EN_CHANGE as u16 && state.page == Page::Usb =>
        {
            // 编辑日期时中间文本可能暂时无效；静默保留上一次有效筛选，按钮提交时再提示。
            unsafe { apply_filter(window, state, false) }
        }
        _ => {}
    }
}

unsafe fn apply_filter(window: HWND, state: &mut WindowState, show_error: bool) {
    let query = unsafe { get_text(state.search) };
    let from = unsafe { get_text(state.date_from) };
    let to = unsafe { get_text(state.date_to) };
    let result = if state.page == Page::Usb {
        unsafe { usb::apply_filter(state, &query, &from, &to) }
    } else {
        HistoryFilter::parse(&query, &from, &to).map(|filter| {
            state.filter = filter;
            unsafe { show_page(window, state, state.page) };
        })
    };
    if let Err(message) = result
        && show_error
    {
        let message = wide(&message);
        let _ = unsafe {
            MessageBoxW(
                window,
                PCWSTR(message.as_ptr()),
                w!("筛选条件有误"),
                MB_OK | MB_ICONWARNING,
            )
        };
    }
}

unsafe fn clear_filter(window: HWND, state: &mut WindowState) {
    for control in [state.search, state.date_from, state.date_to] {
        let _ = unsafe { SetWindowTextW(control, PCWSTR::null()) };
    }
    state.filter = HistoryFilter::default();
    unsafe { usb::clear_filter_controls(state) };
    if state.page == Page::Usb {
        let _ = unsafe { usb::apply_filter(state, "", "", "") };
    } else {
        unsafe { show_page(window, state, state.page) };
    }
}

/// 后台读取 Windows 数据源，完成后只向窗口投递一个轻量通知消息。
unsafe fn start_scan(window: HWND, state: &mut WindowState) {
    if state.scanning {
        return;
    }
    state.scanning = true;
    let _ = unsafe { EnableWindow(state.refresh, false) };
    let _ = unsafe { EnableWindow(state.export_pdf, false) };
    let status = if state.page == Page::Usb {
        format!(
            "正在读取系统、USB、手机、蓝牙、网络和浏览器信息；窗口可继续操作…… {}",
            usb::USB_FIXED_WARNING
        )
    } else {
        "正在读取系统、USB、手机、蓝牙、网络和浏览器信息；窗口可继续操作……".to_string()
    };
    let _ = set_text(state.status, &status);
    let sender = state.sender.clone();
    let window_handle = window.0 as usize;

    thread::spawn(move || {
        let result = catch_unwind(AssertUnwindSafe(|| {
            crate::collect_scan_report_with_options(true, |progress| {
                let window = HWND(window_handle as *mut c_void);
                if sender.send(ScanMessage::Progress(progress)).is_ok() {
                    let _ = unsafe { PostMessageW(window, WM_SCAN_PROGRESS, WPARAM(0), LPARAM(0)) };
                }
            })
        }));
        if sender.send(scan_message_from_result(result)).is_ok() {
            let window = HWND(window_handle as *mut c_void);
            let _ = unsafe { PostMessageW(window, WM_SCAN_COMPLETE, WPARAM(0), LPARAM(0)) };
        }
    });
}

unsafe fn show_page(window: HWND, state: &mut WindowState, page: Page) {
    state.page = page;
    // owner-draw 按钮没有系统自动选中态，切页后显式重绘即可保持鼠标和键盘行为不变。
    for button in state.nav_buttons {
        let _ = unsafe { InvalidateRect(button, None, true) };
    }
    let show_standard_list = matches!(page, Page::System | Page::Network);
    let show_browser_list = page == Page::Browser;
    let show_device_tabs = matches!(page, Page::Mobile | Page::Bluetooth);
    let show_about = page == Page::About;
    let show_details = page == Page::Usb
        || show_standard_list
        || show_browser_list
        || show_device_tabs
        || page == Page::Sources;
    let show_placeholder = page == Page::Overview;
    let show_filters = matches!(page, Page::Usb | Page::Network | Page::Browser);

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
    unsafe { state.usb.set_visible(page == Page::Usb) };
    unsafe { state.device_tabs.set_visible(show_device_tabs) };
    let _ = unsafe { ShowWindow(state.details, if show_details { SW_SHOW } else { SW_HIDE }) };
    let _ = unsafe {
        ShowWindow(
            state.placeholder,
            if show_placeholder { SW_SHOW } else { SW_HIDE },
        )
    };
    let _ = unsafe {
        ShowWindow(
            state.about_icon,
            if show_about && state.about_icon_loaded {
                SW_SHOW
            } else {
                SW_HIDE
            },
        )
    };
    let _ = unsafe { ShowWindow(state.about_text, if show_about { SW_SHOW } else { SW_HIDE }) };
    let _ = unsafe { ShowWindow(state.refresh, SW_SHOW) };
    let _ = unsafe { ShowWindow(state.export_pdf, SW_SHOW) };
    for control in [
        state.search,
        state.date_from,
        state.date_to,
        state.apply_filter,
        state.clear_filter,
        state.filter_labels[0],
        state.filter_labels[1],
        state.filter_labels[2],
    ] {
        let _ = unsafe { ShowWindow(control, if show_filters { SW_SHOW } else { SW_HIDE }) };
    }
    if matches!(page, Page::Network | Page::Browser) {
        let query = unsafe { get_text(state.search) };
        let from = unsafe { get_text(state.date_from) };
        let to = unsafe { get_text(state.date_to) };
        if let Ok(filter) = HistoryFilter::parse(&query, &from, &to) {
            state.filter = filter;
        }
    }

    match page {
        Page::Overview => {
            let _ = set_text(state.title, "概览");
            let text = state
                .report
                .as_ref()
                .map(|report| {
                    let source_lines = report
                        .system
                        .sources
                        .iter()
                        .chain(report.updates.sources.iter())
                        .chain(report.usb.sources.iter())
                        .chain(report.mobile.sources.iter())
                        .chain(report.bluetooth.sources.iter())
                        .chain(report.network.sources.iter())
                        .chain(report.browser.sources.iter())
                        .map(source_status_text)
                        .collect::<Vec<_>>()
                        .join("\r\n");
                    format!(
                        "{}\r\n{}\r\n{}\r\n\r\n本次总扫描完成时间：{}\r\n\r\n数据源状态\r\n{}",
                        usb_scan_summary(&report.usb),
                        network_scan_summary(&report.network),
                        browser_scan_summary(&report.browser),
                        report.scanned_at.format("%Y-%m-%d %H:%M:%S"),
                        source_lines
                    )
                })
                .unwrap_or_else(|| "正在读取本机历史数据……".to_string());
            let _ = set_text(state.placeholder, &text);
        }
        Page::System => {
            let _ = set_text(state.title, "计算机与硬件信息");
            if let Some(report) = state.report.as_ref() {
                unsafe { system::render(state, &report.system, &report.updates) };
            }
        }
        Page::Usb => {
            let _ = set_text(state.title, "USB 设备历史（非完整插拔日志）");
            let query = unsafe { get_text(state.search) };
            let from = unsafe { get_text(state.date_from) };
            let to = unsafe { get_text(state.date_to) };
            if unsafe { usb::apply_filter(state, &query, &from, &to) }.is_err() {
                unsafe { usb::render(state) };
            }
        }
        Page::Mobile => {
            let _ = set_text(state.title, "手机设备");
            unsafe {
                state.device_tabs.set_labels("设备档案", "历史证据");
                mobile::render(state);
            }
        }
        Page::Bluetooth => {
            let _ = set_text(state.title, "蓝牙设备");
            unsafe {
                state.device_tabs.set_labels("设备状态", "历史证据");
                bluetooth::render(state);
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
        Page::About => {
            let _ = set_text(state.title, "关于软件");
        }
    }
    unsafe { layout_controls(window, state) };
}

unsafe fn layout_controls(window: HWND, state: &WindowState) {
    let mut client = RECT::default();
    if unsafe { GetClientRect(window, &mut client) }.is_err() {
        return;
    }
    let width = client.right - client.left;
    let height = client.bottom - client.top;
    // 最小化的 0×0 客户区不应生成负矩形；恢复后的 WM_SIZE 会重新正常布局。
    if !client_area_is_layoutable(width, height) {
        return;
    }
    let layout = calculate_layout(state.theme.metrics, width, height);
    debug_assert!(layout.common_filters.bottom < layout.usb_filters.top);
    for (index, button) in state.nav_buttons.iter().enumerate() {
        unsafe { move_control(*button, layout.nav_buttons[index]) };
    }
    unsafe {
        move_control(state.header_icon, layout.header_icon);
        move_control(state.title, layout.title);
        move_control(state.export_pdf, layout.export_pdf);
        move_control(state.refresh, layout.refresh);
        move_control(state.filter_labels[0], layout.filter_labels[0]);
        move_control(state.filter_labels[1], layout.filter_labels[1]);
        move_control(state.filter_labels[2], layout.filter_labels[2]);
        move_control(state.search, layout.search);
        move_control(state.date_from, layout.date_from);
        move_control(state.date_to, layout.date_to);
        move_control(state.apply_filter, layout.apply_filter);
        move_control(state.clear_filter, layout.clear_filter);
        move_control(state.status, layout.status);
    }

    if state.page == Page::Usb {
        unsafe {
            state.usb.layout(&layout);
            move_control(state.details, layout.usb_details);
        }
    } else if matches!(state.page, Page::Mobile | Page::Bluetooth) {
        unsafe {
            state.device_tabs.layout(&layout);
            move_control(state.details, layout.usb_details);
        }
    } else if matches!(state.page, Page::System | Page::Network | Page::Browser) {
        let active_list = if state.page == Page::Browser {
            state.browser_list
        } else {
            state.list
        };
        unsafe {
            move_control(active_list, layout.history_list);
            move_control(state.details, layout.history_details);
        }
    } else if state.page == Page::About {
        unsafe {
            move_control(state.about_icon, layout.about_icon);
            move_control(state.about_text, layout.about_text);
        }
    } else {
        unsafe {
            move_control(state.details, layout.source_details);
            move_control(state.placeholder, layout.placeholder);
        }
    }
}

unsafe fn move_control(control: HWND, rect: UiRect) {
    let width = rect.width();
    let height = rect.height();
    debug_assert!(width >= 0 && height >= 0, "negative control rectangle");
    if width < 0 || height < 0 {
        return;
    }
    let _ = unsafe { MoveWindow(control, rect.left, rect.top, width, height, true) };
}

/// 选择新文件名后在后台生成报告；已有文件由导出层拒绝覆盖。
unsafe fn choose_and_start_export(window: HWND, state: &mut WindowState) {
    if state.exporting {
        return;
    }
    let Some(report) = state.report.as_ref() else {
        let _ = unsafe {
            MessageBoxW(
                window,
                w!("请等待本次扫描完成后再导出报告。"),
                w!("尚无可导出报告"),
                MB_OK | MB_ICONINFORMATION,
            )
        };
        return;
    };
    let Some(target) = (unsafe { choose_pdf_path(window, report) }) else {
        return;
    };

    let report = report.clone();
    let sender = state.export_sender.clone();
    let window_handle = window.0 as usize;
    state.exporting = true;
    let _ = unsafe { EnableWindow(state.export_pdf, false) };
    let _ = set_text(state.status, "正在生成完整 PDF 报告与 SHA-256 校验文件……");
    thread::spawn(move || {
        let result = catch_unwind(AssertUnwindSafe(|| {
            let font = crate::pdf::discover_system_font()?;
            let lines = crate::report::build_report_lines(&report);
            crate::pdf::export_pdf(&target, &lines, &[font.path])
        }));
        let message = match result {
            Ok(Ok(exported)) => ExportMessage::Complete(exported),
            Ok(Err(error)) => ExportMessage::Failed(error.to_string()),
            Err(_) => ExportMessage::Failed("PDF 导出线程异常中止。".to_string()),
        };
        if sender.send(message).is_ok() {
            let window = HWND(window_handle as *mut c_void);
            let _ = unsafe { PostMessageW(window, WM_EXPORT_COMPLETE, WPARAM(0), LPARAM(0)) };
        }
    });
}

/// 使用 Windows 7 自带的“另存为”对话框，仅返回用户选定的新 PDF 路径。
unsafe fn choose_pdf_path(window: HWND, report: &ScanReport) -> Option<PathBuf> {
    let mut file = [0u16; 32_768];
    let suggested = format!(
        "本机历史记录查看器-{}.pdf",
        report.scanned_at.format("%Y%m%d-%H%M%S")
    );
    let suggested = suggested.encode_utf16().collect::<Vec<_>>();
    let length = suggested.len().min(file.len().saturating_sub(1));
    file[..length].copy_from_slice(&suggested[..length]);
    let filter = "PDF 报告 (*.pdf)\0*.pdf\0所有文件 (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect::<Vec<_>>();
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: window,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: w!("导出只读 PDF 报告"),
        Flags: OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        lpstrDefExt: w!("pdf"),
        ..Default::default()
    };
    if !unsafe { GetSaveFileNameW(&mut dialog) }.as_bool() {
        let error = unsafe { CommDlgExtendedError() };
        if error.0 != 0 {
            let message = wide(&format!("无法打开保存对话框，错误代码：{}", error.0));
            let _ = unsafe {
                MessageBoxW(
                    window,
                    PCWSTR(message.as_ptr()),
                    w!("选择保存位置失败"),
                    MB_OK | MB_ICONERROR,
                )
            };
        }
        return None;
    }
    let end = file
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(file.len());
    Some(PathBuf::from(String::from_utf16_lossy(&file[..end])))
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

unsafe fn get_text(control: HWND) -> String {
    let length = unsafe { SendMessageW(control, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0)) }.0;
    if length <= 0 {
        return String::new();
    }
    let mut buffer = vec![0u16; length as usize + 1];
    let copied = unsafe {
        SendMessageW(
            control,
            WM_GETTEXT,
            WPARAM(buffer.len()),
            LPARAM(buffer.as_mut_ptr() as isize),
        )
    }
    .0;
    String::from_utf16_lossy(&buffer[..copied.max(0) as usize])
}

fn set_text(control: HWND, value: &str) -> Result<()> {
    let value = wide(value);
    unsafe { SetWindowTextW(control, PCWSTR(value.as_ptr())) }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
#[path = "../tests/support/ui_layout_unit.rs"]
mod ui_layout_unit;
