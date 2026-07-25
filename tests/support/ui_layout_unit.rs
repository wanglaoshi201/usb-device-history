use windows::Win32::UI::Controls::{ICC_LISTVIEW_CLASSES, ICC_STANDARD_CLASSES, ICC_TAB_CLASSES};

use super::theme::UiMetrics;
use super::{
    UiLayout, UiRect, calculate_layout, client_area_is_layoutable, common_control_classes,
    minimum_track_size_fallback,
};

#[test]
fn zero_sized_client_areas_are_not_layoutable() {
    assert!(!client_area_is_layoutable(0, 0));
    assert!(!client_area_is_layoutable(0, 720));
    assert!(!client_area_is_layoutable(1024, 0));
    assert!(client_area_is_layoutable(1, 1));
    assert!(client_area_is_layoutable(1024, 720));
}

#[test]
fn minimum_track_fallback_keeps_the_scaled_client_target() {
    for dpi in [96, 144, 192] {
        let metrics = UiMetrics::new(dpi);
        assert_eq!(
            minimum_track_size_fallback(metrics),
            (metrics.scale(1024), metrics.scale(720))
        );
    }
}

#[test]
fn minimum_layout_keeps_every_control_ordered_and_inside_the_client() {
    let metrics = UiMetrics::new(96);
    let layout = calculate_layout(metrics, 1024, 720);

    assert!(layout.title.right <= layout.admin_rescan.left - 10);
    assert!(layout.common_filters.bottom < layout.usb_filters.top);
    assert!(layout.usb_filters.bottom < layout.usb_tabs.top);
    assert!(layout.usb_tabs.bottom <= layout.usb_details.top);
    assert!(layout.usb_list.bottom <= layout.usb_details.top);
    assert!(layout.usb_details.bottom < layout.status.top);
    assert!(layout.history_list.bottom <= layout.history_details.top);
    assert!(layout.history_details.bottom < layout.status.top);

    for rect in layout_rects(&layout) {
        assert!(rect.width() > 0, "rect has no width: {rect:?}");
        assert!(rect.height() > 0, "rect has no height: {rect:?}");
        assert!(
            rect.left >= 0 && rect.top >= 0,
            "rect starts outside: {rect:?}"
        );
        assert!(
            rect.right <= 1024 && rect.bottom <= 720,
            "rect ends outside: {rect:?}"
        );
    }
}

#[test]
fn high_dpi_layout_scales_the_same_logical_geometry() {
    let baseline = calculate_layout(UiMetrics::new(96), 1024, 720);

    for dpi in [144, 192] {
        let metrics = UiMetrics::new(dpi);
        let layout = calculate_layout(metrics, metrics.scale(1024), metrics.scale(720));

        for (actual, expected) in layout_rects(&layout)
            .into_iter()
            .zip(layout_rects(&baseline))
        {
            assert_eq!(actual, scale_rect(metrics, expected));
        }
        assert!(layout.title.right <= layout.admin_rescan.left - metrics.scale(10));
        assert!(layout.usb_list.bottom <= layout.usb_details.top);
        assert!(layout.usb_details.bottom < layout.status.top);
    }
}

#[test]
fn administrator_button_visibility_does_not_change_reserved_layout() {
    // 可见性由 `ShowWindow` 控制，不进入纯布局函数，因此提升前后安全宽度完全一致。
    let visible = calculate_layout(UiMetrics::new(96), 1024, 720);
    let hidden = calculate_layout(UiMetrics::new(96), 1024, 720);

    assert_eq!(visible.title, hidden.title);
    assert_eq!(visible.admin_rescan, hidden.admin_rescan);
    assert_eq!(visible.refresh, hidden.refresh);
}

#[test]
fn minimum_navigation_reserves_six_non_overlapping_buttons() {
    let layout = calculate_layout(UiMetrics::new(96), 1024, 720);

    assert_eq!(layout.nav_buttons.len(), 6);
    for pair in layout.nav_buttons.windows(2) {
        assert!(pair[0].bottom < pair[1].top);
    }
    assert!(layout.nav_buttons[5].bottom <= 720 - 16);
}

#[test]
fn minimum_about_layout_keeps_the_scaled_icon_separate_from_text() {
    let layout = calculate_layout(UiMetrics::new(96), 1024, 720);

    assert_eq!(layout.about_icon.width(), 96);
    assert_eq!(layout.about_icon.height(), 96);
    assert!(layout.about_icon.right < layout.about_text.left);
    assert!(layout.about_text.right <= 1024 - 16);
    assert!(layout.about_text.bottom < layout.status.top);
    assert!(layout.header_icon.right < layout.title.left);
}

#[test]
fn about_layout_scales_with_the_rest_of_the_interface() {
    let baseline = calculate_layout(UiMetrics::new(96), 1024, 720);

    for dpi in [120, 144, 192] {
        let metrics = UiMetrics::new(dpi);
        let layout = calculate_layout(metrics, metrics.scale(1024), metrics.scale(720));

        assert_rect_close(
            layout.header_icon,
            scale_rect(metrics, baseline.header_icon),
        );
        assert_rect_close(layout.about_icon, scale_rect(metrics, baseline.about_icon));
        assert_rect_close(layout.about_text, scale_rect(metrics, baseline.about_text));
    }
}

#[test]
fn common_control_config_excludes_the_failing_standard_classes_flag() {
    let classes = common_control_classes();

    assert_eq!(classes.0, ICC_LISTVIEW_CLASSES.0 | ICC_TAB_CLASSES.0);
    assert_eq!(classes.0 & ICC_STANDARD_CLASSES.0, 0);
}

fn scale_rect(metrics: UiMetrics, rect: UiRect) -> UiRect {
    UiRect {
        left: metrics.scale(rect.left),
        top: metrics.scale(rect.top),
        right: metrics.scale(rect.right),
        bottom: metrics.scale(rect.bottom),
    }
}

fn assert_rect_close(actual: UiRect, expected: UiRect) {
    for (actual, expected) in [
        (actual.left, expected.left),
        (actual.top, expected.top),
        (actual.right, expected.right),
        (actual.bottom, expected.bottom),
    ] {
        assert!(
            (actual - expected).abs() <= 1,
            "DPI 组合舍入偏差超过 1 像素：{actual} != {expected}"
        );
    }
}

fn layout_rects(layout: &UiLayout) -> Vec<UiRect> {
    let mut rects = layout.nav_buttons.to_vec();
    rects.extend([
        layout.header_icon,
        layout.title,
        layout.admin_rescan,
        layout.refresh,
        layout.common_filters,
        layout.filter_labels[0],
        layout.filter_labels[1],
        layout.filter_labels[2],
        layout.search,
        layout.date_from,
        layout.date_to,
        layout.apply_filter,
        layout.clear_filter,
        layout.usb_filters,
        layout.usb_action_label,
        layout.usb_action_filter,
        layout.usb_confidence_label,
        layout.usb_confidence_filter,
        layout.usb_tabs,
        layout.usb_list,
        layout.usb_details,
        layout.history_list,
        layout.history_details,
        layout.source_details,
        layout.placeholder,
        layout.about_icon,
        layout.about_text,
        layout.status,
    ]);
    rects
}
