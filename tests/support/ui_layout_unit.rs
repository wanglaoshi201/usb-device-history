use windows::Win32::UI::Controls::{ICC_LISTVIEW_CLASSES, ICC_STANDARD_CLASSES, ICC_TAB_CLASSES};

use super::{common_control_classes, title_width};

#[test]
fn title_reserves_a_gap_before_admin_button_at_supported_widths() {
    for client_width in [800, 1024] {
        let content_x = 190;
        let content_width = client_width - content_x - 20;
        let title_right = content_x + title_width(content_width);
        let admin_left = client_width - 335;

        assert!(title_right <= admin_left - 10);
    }
}

#[test]
fn common_control_config_excludes_the_failing_standard_classes_flag() {
    let classes = common_control_classes();

    assert_eq!(classes.0, ICC_LISTVIEW_CLASSES.0 | ICC_TAB_CLASSES.0);
    assert_eq!(classes.0 & ICC_STANDARD_CLASSES.0, 0);
}
