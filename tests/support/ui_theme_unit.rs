use super::super::{
    ID_NAV_ABOUT, ID_NAV_BLUETOOTH, ID_NAV_BROWSER, ID_NAV_MOBILE, ID_NAV_NETWORK, ID_NAV_OVERVIEW,
    ID_NAV_SOURCES, ID_NAV_SYSTEM, ID_NAV_USB, Page,
};
use super::{
    BASE_DPI, COLOR_ACCENT, COLOR_BACKGROUND, COLOR_PRIMARY, COLOR_ROW_ALT, COLOR_SIDEBAR,
    COLOR_SURFACE, COLOR_TEXT, ThemeResources, UiMetrics, font_height, list_row_color,
    nav_is_selected, row_background,
};
use windows::Win32::Foundation::HWND;

#[test]
fn metrics_scale_from_the_96_dpi_logical_baseline() {
    for (dpi, expected) in [(96, 100), (120, 125), (144, 150), (192, 200)] {
        assert_eq!(UiMetrics::new(dpi).scale(100), expected);
    }
}

#[test]
fn metrics_round_small_values_symmetrically_at_common_dpi_levels() {
    for (dpi, logical, expected) in [
        (96, 1, 1),
        (96, -1, -1),
        (120, 2, 3),
        (120, -2, -3),
        (144, 1, 2),
        (144, -1, -2),
        (192, 1, 2),
        (192, -1, -2),
    ] {
        assert_eq!(UiMetrics::new(dpi).scale(logical), expected);
    }
}

#[test]
fn zero_dpi_falls_back_to_the_windows_7_logical_baseline() {
    let metrics = UiMetrics::new(0);

    assert_eq!(metrics.dpi(), BASE_DPI);
    assert_eq!(metrics.scale(100), 100);
}

#[test]
fn scaling_handles_negative_margins_and_extreme_values_without_overflow() {
    let metrics = UiMetrics::new(120);

    assert_eq!(metrics.scale(-100), -125);
    assert_eq!(metrics.scale(8), 10);
    assert_eq!(metrics.scale(12), 15);
    assert_eq!(UiMetrics::new(u32::MAX).scale(i32::MAX), i32::MAX);
    assert_eq!(UiMetrics::new(u32::MAX).scale(i32::MIN), i32::MIN);
}

#[test]
fn row_background_alternates_deterministically() {
    assert_eq!(row_background(0), COLOR_SURFACE);
    assert_eq!(row_background(1), COLOR_ROW_ALT);
    assert_eq!(row_background(2), COLOR_SURFACE);
    assert_eq!(row_background(3), COLOR_ROW_ALT);
    assert_eq!(row_background(1), row_background(1));
}

#[test]
fn navigation_selection_matches_each_page_and_only_its_button() {
    for (page, selected_id) in [
        (Page::Overview, ID_NAV_OVERVIEW),
        (Page::System, ID_NAV_SYSTEM),
        (Page::Usb, ID_NAV_USB),
        (Page::Mobile, ID_NAV_MOBILE),
        (Page::Bluetooth, ID_NAV_BLUETOOTH),
        (Page::Network, ID_NAV_NETWORK),
        (Page::Browser, ID_NAV_BROWSER),
        (Page::Sources, ID_NAV_SOURCES),
        (Page::About, ID_NAV_ABOUT),
    ] {
        for id in [
            ID_NAV_OVERVIEW,
            ID_NAV_SYSTEM,
            ID_NAV_USB,
            ID_NAV_MOBILE,
            ID_NAV_BLUETOOTH,
            ID_NAV_NETWORK,
            ID_NAV_BROWSER,
            ID_NAV_SOURCES,
            ID_NAV_ABOUT,
        ] {
            assert_eq!(nav_is_selected(page, id), id == selected_id);
        }
        assert!(!nav_is_selected(page, -1));
    }
}

#[test]
fn unselected_list_rows_alternate_but_selected_rows_keep_system_colors() {
    assert_eq!(list_row_color(0, false), Some(COLOR_SURFACE));
    assert_eq!(list_row_color(1, false), Some(COLOR_ROW_ALT));
    assert_eq!(list_row_color(2, false), Some(COLOR_SURFACE));
    assert_eq!(list_row_color(0, true), None);
    assert_eq!(list_row_color(1, true), None);
}

#[test]
fn color_constants_use_win32_bgr_colorref_encoding() {
    assert_eq!(COLOR_BACKGROUND.0, 0x00fc_faf8);
    assert_eq!(COLOR_SIDEBAR.0, 0x00f6_eee9);
    assert_eq!(COLOR_SURFACE.0, 0x00ff_ffff);
    assert_eq!(COLOR_ROW_ALT.0, 0x00fc_faf8);
    assert_eq!(COLOR_PRIMARY.0, 0x00af_401e);
    assert_eq!(COLOR_ACCENT.0, 0x00f6_823b);
    assert_eq!(COLOR_TEXT.0, 0x0037_291f);
}

#[test]
fn font_height_converts_points_to_negative_logical_pixels() {
    assert_eq!(font_height(10, 96), -13);
    assert_eq!(font_height(10, 120), -17);
    assert_eq!(font_height(10, 192), -27);
    assert_eq!(font_height(15, 96), -20);
    assert_eq!(font_height(15, 144), -30);
    assert_eq!(font_height(9, 96), -12);
    assert_eq!(font_height(u32::MAX, u32::MAX), -i32::MAX);
}

#[test]
fn theme_resources_are_infallible_for_the_screen_dc_fallback() {
    let resources = ThemeResources::create(HWND::default());

    assert!(resources.metrics.dpi() > 0);
}
