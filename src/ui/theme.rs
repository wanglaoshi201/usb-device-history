use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET, DeleteObject, GetDC,
    GetDeviceCaps, HBRUSH, HFONT, HGDIOBJ, LOGPIXELSX, ReleaseDC,
};
use windows::core::w;

use super::{
    ID_NAV_ABOUT, ID_NAV_BLUETOOTH, ID_NAV_BROWSER, ID_NAV_MOBILE, ID_NAV_NETWORK, ID_NAV_OVERVIEW,
    ID_NAV_SOURCES, ID_NAV_SYSTEM, ID_NAV_USB, Page,
};

/// Win32 传统桌面布局的逻辑 DPI 基准；Windows 7 不提供逐窗口 DPI API。
pub(super) const BASE_DPI: u32 = 96;

// `COLORREF` 的字节顺序是 0x00BBGGRR，而不是常见网页颜色的 0xRRGGBB。
// 常量在此直接保存换算后的 BGR 值，避免绘制时重复转换。
pub(super) const COLOR_BACKGROUND: COLORREF = COLORREF(0x00fc_faf8); // #F8FAFC
pub(super) const COLOR_SIDEBAR: COLORREF = COLORREF(0x00f6_eee9); // #E9EEF6
pub(super) const COLOR_SURFACE: COLORREF = COLORREF(0x00ff_ffff); // #FFFFFF
pub(super) const COLOR_ROW_ALT: COLORREF = COLORREF(0x00fc_faf8); // #F8FAFC
pub(super) const COLOR_PRIMARY: COLORREF = COLORREF(0x00af_401e); // #1E40AF
pub(super) const COLOR_ACCENT: COLORREF = COLORREF(0x00f6_823b); // #3B82F6
pub(super) const COLOR_TEXT: COLORREF = COLORREF(0x0037_291f); // #1F2937

/// 把 96 DPI 下的逻辑尺寸转换为当前系统 DPI 下的像素尺寸。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct UiMetrics {
    dpi: u32,
}

impl UiMetrics {
    /// 无法取得系统 DPI 时使用 96，保证布局仍可用且行为确定。
    pub(super) fn new(dpi: u32) -> Self {
        Self {
            dpi: if dpi == 0 { BASE_DPI } else { dpi },
        }
    }

    pub(super) fn dpi(self) -> u32 {
        self.dpi
    }

    /// 用 64 位中间值对称地四舍五入，并饱和到 `i32`，避免小尺寸偏差和溢出。
    pub(super) fn scale(self, logical: i32) -> i32 {
        let product = logical as i64 * self.dpi as i64;
        let rounded = if product >= 0 {
            product + (BASE_DPI / 2) as i64
        } else {
            product - (BASE_DPI / 2) as i64
        };
        let scaled = rounded / BASE_DPI as i64;
        scaled.clamp(i32::MIN as i64, i32::MAX as i64) as i32
    }
}

/// 返回列表行的确定性背景色，便于大表格逐行阅读。
pub(super) fn row_background(index: usize) -> COLORREF {
    if index.is_multiple_of(2) {
        COLOR_SURFACE
    } else {
        COLOR_ROW_ALT
    }
}

/// 导航选中态只由当前页面与固定命令 ID 决定，未知命令永不被误标为选中。
pub(super) fn nav_is_selected(page: Page, command_id: i32) -> bool {
    matches!(
        (page, command_id),
        (Page::Overview, ID_NAV_OVERVIEW)
            | (Page::System, ID_NAV_SYSTEM)
            | (Page::Usb, ID_NAV_USB)
            | (Page::Mobile, ID_NAV_MOBILE)
            | (Page::Bluetooth, ID_NAV_BLUETOOTH)
            | (Page::Network, ID_NAV_NETWORK)
            | (Page::Browser, ID_NAV_BROWSER)
            | (Page::Sources, ID_NAV_SOURCES)
            | (Page::About, ID_NAV_ABOUT)
    )
}

/// 已选中行保留系统选择色；其余行才使用应用的浅色交替背景。
pub(super) fn list_row_color(index: usize, selected: bool) -> Option<COLORREF> {
    (!selected).then(|| row_background(index))
}

/// 本模块创建并独占这些 GDI 对象；窗口只借用句柄，释放统一由 `Drop` 完成。
///
/// 字体或画刷对象创建失败会留下空句柄，调用方仍可退回控件默认资源，不阻止程序启动。
pub(super) struct ThemeResources {
    pub(super) metrics: UiMetrics,
    pub(super) body_font: HFONT,
    pub(super) nav_font: HFONT,
    pub(super) title_font: HFONT,
    pub(super) small_font: HFONT,
    pub(super) background_brush: HBRUSH,
    pub(super) sidebar_brush: HBRUSH,
    pub(super) surface_brush: HBRUSH,
    pub(super) primary_brush: HBRUSH,
    pub(super) accent_brush: HBRUSH,
}

impl ThemeResources {
    /// 使用 Windows 7 可用的系统 DPI 和 GDI API 创建最小主题资源集合。
    pub(super) fn create(window: HWND) -> Self {
        let metrics = UiMetrics::new(system_dpi(window));
        let dpi = metrics.dpi();

        Self {
            metrics,
            body_font: create_font(10, 400, dpi),
            nav_font: create_font(10, 600, dpi),
            title_font: create_font(15, 600, dpi),
            small_font: create_font(9, 400, dpi),
            background_brush: unsafe { CreateSolidBrush(COLOR_BACKGROUND) },
            sidebar_brush: unsafe { CreateSolidBrush(COLOR_SIDEBAR) },
            surface_brush: unsafe { CreateSolidBrush(COLOR_SURFACE) },
            primary_brush: unsafe { CreateSolidBrush(COLOR_PRIMARY) },
            accent_brush: unsafe { CreateSolidBrush(COLOR_ACCENT) },
        }
    }
}

impl Drop for ThemeResources {
    fn drop(&mut self) {
        // 句柄为 null 代表创建失败；只释放本结构实际拥有的非空 GDI 对象。
        for handle in [
            self.body_font.0,
            self.nav_font.0,
            self.title_font.0,
            self.small_font.0,
            self.background_brush.0,
            self.sidebar_brush.0,
            self.surface_brush.0,
            self.primary_brush.0,
            self.accent_brush.0,
        ] {
            if !handle.is_null() {
                let _ = unsafe { DeleteObject(HGDIOBJ(handle)) };
            }
        }
    }
}

/// Windows 7 只有系统级 DPI；获取窗口 DC 后必须在所有路径成对调用 `ReleaseDC`。
pub(super) fn system_dpi(window: HWND) -> u32 {
    let dc = unsafe { GetDC(window) };
    if dc.0.is_null() {
        return BASE_DPI;
    }

    let dpi = unsafe { GetDeviceCaps(dc, LOGPIXELSX) };
    let _ = unsafe { ReleaseDC(window, dc) };
    if dpi > 0 { dpi as u32 } else { BASE_DPI }
}

fn create_font(points: u32, weight: i32, dpi: u32) -> HFONT {
    // Windows 可能把请求的字体族映射到可用字体；只有空句柄表示 GDI 对象创建失败，
    // 不能用返回句柄判断指定字体族是否存在。
    unsafe {
        CreateFontW(
            font_height(points, dpi),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            0,
            0,
            CLEARTYPE_QUALITY.0 as u32,
            0,
            w!("Microsoft YaHei"),
        )
    }
}

/// GDI 以负高度表示字符高度；按 `MulDiv(point, dpi, 72)` 语义四舍五入并饱和。
fn font_height(points: u32, dpi: u32) -> i32 {
    let product = i64::from(points).saturating_mul(i64::from(dpi));
    let pixels = product.saturating_add(36) / 72;
    -(pixels.min(i64::from(i32::MAX)) as i32)
}

#[cfg(test)]
#[path = "../../tests/support/ui_theme_unit.rs"]
mod ui_theme_unit;
