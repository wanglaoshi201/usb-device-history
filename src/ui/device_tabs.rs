use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::HFONT;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, PWSTR, Result};

use super::tables::handle_list_custom_draw;
use super::{
    Page, UiLayout, WindowState, create_control, move_control, set_control_font, set_list_font,
    wide,
};

pub(super) const ID_DEVICE_TABS: i32 = 320;
pub(super) const ID_DEVICE_LIST: i32 = 321;

/// 手机与蓝牙页复用一套 Windows 7 原生 Tab/ListView，避免维护重复窗口状态。
pub(super) struct DeviceTabControls {
    pub tab: HWND,
    pub list: HWND,
}

impl DeviceTabControls {
    pub(super) unsafe fn create(parent: HWND) -> Result<Self> {
        let tab = unsafe {
            create_control(
                WINDOW_EX_STYLE::default(),
                WC_TABCONTROLW,
                PCWSTR::null(),
                WINDOW_STYLE(WS_CHILD.0 | WS_TABSTOP.0 | WS_CLIPSIBLINGS.0),
                parent,
                ID_DEVICE_TABS,
            )?
        };
        let list = unsafe {
            create_control(
                WS_EX_CLIENTEDGE,
                WC_LISTVIEWW,
                PCWSTR::null(),
                WINDOW_STYLE(
                    WS_CHILD.0 | WS_TABSTOP.0 | LVS_REPORT | LVS_SHOWSELALWAYS | LVS_SINGLESEL,
                ),
                parent,
                ID_DEVICE_LIST,
            )?
        };
        unsafe {
            SendMessageW(
                list,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                WPARAM(0),
                LPARAM((LVS_EX_FULLROWSELECT | LVS_EX_GRIDLINES | LVS_EX_DOUBLEBUFFER) as isize),
            );
            let _ = SetWindowTheme(list, windows::core::w!("Explorer"), PCWSTR::null());
        }
        Ok(Self { tab, list })
    }

    pub(super) unsafe fn selected(&self) -> usize {
        unsafe { SendMessageW(self.tab, TCM_GETCURSEL, WPARAM(0), LPARAM(0)) }
            .0
            .max(0) as usize
    }

    pub(super) unsafe fn set_labels(&self, first: &str, second: &str) {
        while unsafe { SendMessageW(self.tab, TCM_DELETEITEM, WPARAM(0), LPARAM(0)) }.0 != 0 {}
        for (index, label) in [first, second].into_iter().enumerate() {
            let mut text = wide(label);
            let item = TCITEMW {
                mask: TCIF_TEXT,
                pszText: PWSTR(text.as_mut_ptr()),
                ..Default::default()
            };
            unsafe {
                SendMessageW(
                    self.tab,
                    TCM_INSERTITEMW,
                    WPARAM(index),
                    LPARAM((&item as *const TCITEMW) as isize),
                );
            }
        }
        unsafe {
            SendMessageW(self.tab, TCM_SETCURSEL, WPARAM(0), LPARAM(0));
        }
    }

    pub(super) unsafe fn set_visible(&self, visible: bool) {
        let command = if visible { SW_SHOW } else { SW_HIDE };
        let _ = unsafe { ShowWindow(self.tab, command) };
        let _ = unsafe { ShowWindow(self.list, command) };
    }

    pub(super) unsafe fn layout(&self, layout: &UiLayout) {
        unsafe {
            move_control(self.tab, layout.usb_tabs);
            move_control(self.list, layout.usb_list);
        }
    }

    pub(super) unsafe fn apply_font(&self, font: HFONT) {
        unsafe {
            set_control_font(self.tab, font);
            set_list_font(self.list, font);
        }
    }
}

/// 共享控件只在手机或蓝牙页接管通知，避免影响 USB 和历史表格。
pub(super) unsafe fn handle_notify(state: &mut WindowState, lparam: LPARAM) -> Option<LRESULT> {
    if lparam.0 == 0 || !matches!(state.page, Page::Mobile | Page::Bluetooth) {
        return None;
    }
    let header = unsafe { &*(lparam.0 as *const NMHDR) };
    if header.hwndFrom == state.device_tabs.tab {
        if header.code == TCN_SELCHANGE {
            match state.page {
                Page::Mobile => unsafe { super::mobile::render(state) },
                Page::Bluetooth => unsafe { super::bluetooth::render(state) },
                _ => {}
            }
        }
        return Some(LRESULT(0));
    }
    if header.hwndFrom != state.device_tabs.list {
        return None;
    }
    match header.code {
        NM_CUSTOMDRAW => Some(unsafe { handle_list_custom_draw(lparam) }),
        LVN_ITEMCHANGED => {
            let notification = unsafe { &*(lparam.0 as *const NMLISTVIEW) };
            if notification.iItem >= 0 && notification.uNewState & LVIS_SELECTED.0 != 0 {
                let row = notification.iItem as usize;
                match state.page {
                    Page::Mobile => unsafe { super::mobile::show_selected_details(state, row) },
                    Page::Bluetooth => unsafe {
                        super::bluetooth::show_selected_details(state, row)
                    },
                    _ => {}
                }
            }
            Some(LRESULT(0))
        }
        _ => None,
    }
}
