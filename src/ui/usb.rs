use std::cell::RefCell;
use std::cmp::Ordering;

use chrono::{DateTime, Local, Utc};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, PWSTR, Result, w};

use crate::app::UsbScanReport;
use crate::presentation::{
    source_status_text, usb_profile_details, usb_profile_row_values, usb_timeline_details,
    usb_timeline_row_values, usb_unmatched_details, usb_unmatched_row_values,
};
use crate::usb::filter::UsbDeepFilter;
use crate::usb::model::{
    AssociationConfidence, EvidenceAction, UsbDeepReport, UsbDeviceProfile, UsbEvidenceRecord,
    UsbTimelineEvent,
};

use super::tables::set_list_columns;
use super::{WindowState, create_control, create_static, set_text, wide};

pub(super) const ID_USB_ACTION_FILTER: i32 = 220;
pub(super) const ID_USB_CONFIDENCE_FILTER: i32 = 221;

pub(super) const USB_FIXED_WARNING: &str =
    "系统现有痕迹不代表完整插拔流水；“安装”“出现”“挂载”和“文件访问”不会被冒充为连接或断开。";
const PROFILE_COLUMNS: [(&str, i32); 8] = [
    ("设备名称", 190),
    ("VID:PID", 90),
    ("序列号", 150),
    ("首次痕迹", 145),
    ("最后痕迹", 145),
    ("证据数", 65),
    ("当前状态", 80),
    ("可信度", 80),
];
const TIMELINE_COLUMNS: [(&str, i32); 7] = [
    ("时间", 145),
    ("动作", 85),
    ("设备 / 实例", 210),
    ("用户", 110),
    ("可信度", 80),
    ("来源", 180),
    ("关联依据", 230),
];
const UNMATCHED_COLUMNS: [(&str, i32); 6] = [
    ("时间", 145),
    ("动作", 90),
    ("原始标识", 240),
    ("用户", 110),
    ("来源", 190),
    ("未关联原因", 240),
];

/// USB 深度检查共享列表当前展示的数据集合。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum UsbView {
    Profiles,
    Timeline,
    Unmatched,
}

/// 只重排过滤后的索引，不改变扫描报告及其证据顺序。
fn sort_indices(
    indices: &mut [usize],
    view: UsbView,
    column: usize,
    ascending: bool,
    report: &UsbDeepReport,
) {
    indices.sort_by(|left, right| {
        let order = match (view, column) {
            (UsbView::Profiles, 3) => compare_optional(
                report.profiles.get(*left).and_then(|item| item.first_seen),
                report.profiles.get(*right).and_then(|item| item.first_seen),
                ascending,
            ),
            (UsbView::Profiles, 4) => compare_optional(
                report.profiles.get(*left).and_then(|item| item.last_seen),
                report.profiles.get(*right).and_then(|item| item.last_seen),
                ascending,
            ),
            (UsbView::Profiles, 5) => compare_optional(
                report
                    .profiles
                    .get(*left)
                    .map(|item| item.evidence_ids.len()),
                report
                    .profiles
                    .get(*right)
                    .map(|item| item.evidence_ids.len()),
                ascending,
            ),
            (UsbView::Timeline, 0) => compare_optional(
                report
                    .timeline
                    .get(*left)
                    .and_then(|event| evidence_for_event(report, event))
                    .and_then(|record| record.time),
                report
                    .timeline
                    .get(*right)
                    .and_then(|event| evidence_for_event(report, event))
                    .and_then(|record| record.time),
                ascending,
            ),
            _ => compare_optional(
                visible_text(report, view, *left, column).map(|value| value.to_lowercase()),
                visible_text(report, view, *right, column).map(|value| value.to_lowercase()),
                ascending,
            ),
        };
        order.then_with(|| left.cmp(right))
    });
}

/// 未匹配视图按计划保留 `u64` 时间线索引；转换失败或越界项固定排在末尾。
fn sort_unmatched_indices(
    indices: &mut [u64],
    column: usize,
    ascending: bool,
    report: &UsbDeepReport,
) {
    indices.sort_by(|left, right| {
        let left_index = usize::try_from(*left).ok();
        let right_index = usize::try_from(*right).ok();
        let order = if column == 0 {
            compare_optional(
                left_index
                    .and_then(|index| report.timeline.get(index))
                    .and_then(|event| evidence_for_event(report, event))
                    .and_then(|record| record.time),
                right_index
                    .and_then(|index| report.timeline.get(index))
                    .and_then(|event| evidence_for_event(report, event))
                    .and_then(|record| record.time),
                ascending,
            )
        } else {
            compare_optional(
                left_index
                    .and_then(|index| visible_text(report, UsbView::Unmatched, index, column))
                    .map(|value| value.to_lowercase()),
                right_index
                    .and_then(|index| visible_text(report, UsbView::Unmatched, index, column))
                    .map(|value| value.to_lowercase()),
                ascending,
            )
        };
        order.then_with(|| left.cmp(right))
    });
}

/// 缺失值无论升降序都固定放在末尾，避免“未记录”被当成真实时间参与排序。
fn compare_optional<T: Ord>(left: Option<T>, right: Option<T>, ascending: bool) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) if ascending => left.cmp(&right),
        (Some(left), Some(right)) => right.cmp(&left),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn visible_text(
    report: &UsbDeepReport,
    view: UsbView,
    index: usize,
    column: usize,
) -> Option<String> {
    match view {
        UsbView::Profiles => usb_profile_row_values(report.profiles.get(index)?)
            .into_iter()
            .nth(column),
        UsbView::Timeline => {
            let event = report.timeline.get(index)?;
            let evidence = evidence_for_event(report, event)?;
            usb_timeline_row_values(evidence, event)
                .into_iter()
                .nth(column)
        }
        UsbView::Unmatched => {
            let event = report.timeline.get(index)?;
            let evidence = evidence_for_event(report, event)?;
            usb_unmatched_row_values(evidence).into_iter().nth(column)
        }
    }
}

/// 只有具备直接关联、配对连接和持续秒数的断开事件才显示持续时间。
fn paired_duration_text(evidence: &UsbEvidenceRecord, event: &UsbTimelineEvent) -> Option<String> {
    if evidence.action != EvidenceAction::Disconnected
        || !matches!(
            event.confidence,
            Some(AssociationConfidence::High | AssociationConfidence::Confirmed)
        )
        || event.profile_id.is_none()
    {
        return None;
    }
    let paired = event.paired_evidence_id?;
    let seconds = event.duration_seconds?;
    let hours = seconds / 3600;
    let minutes = seconds % 3600 / 60;
    let seconds = seconds % 60;
    Some(format!(
        "配对连接证据 ID：{paired}\r\n持续时间：{hours}小时 {minutes}分 {seconds}秒"
    ))
}

fn evidence_for_event<'a>(
    report: &'a UsbDeepReport,
    event: &UsbTimelineEvent,
) -> Option<&'a UsbEvidenceRecord> {
    event
        .evidence_id
        .checked_sub(1)
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| report.evidence.get(index))
        .filter(|record| record.id == event.evidence_id)
        .or_else(|| {
            report
                .evidence
                .iter()
                .find(|record| record.id == event.evidence_id)
        })
}

/// USB 页专属原生控件和轻量视图状态。
///
/// 三组索引只引用不可变扫描报告，不复制档案或证据；列表按需向 Win32 提供文本。
pub(super) struct UsbControls {
    pub tabs: HWND,
    pub list: HWND,
    pub action_label: HWND,
    pub action_filter: HWND,
    pub confidence_label: HWND,
    pub confidence_filter: HWND,
    pub profile_indices: RefCell<Vec<usize>>,
    pub timeline_indices: RefCell<Vec<usize>>,
    pub unmatched_indices: RefCell<Vec<u64>>,
    pub view: UsbView,
    filter: UsbDeepFilter,
    sort_view: Option<UsbView>,
    sort_column: usize,
    sort_ascending: bool,
}

impl UsbControls {
    /// 创建 Windows 7 自带的 Tab、ComboBox 和 owner-data ListView。
    pub(super) unsafe fn create(parent: HWND) -> Result<Self> {
        let tabs = unsafe {
            create_control(
                WINDOW_EX_STYLE::default(),
                WC_TABCONTROLW,
                PCWSTR::null(),
                WINDOW_STYLE(WS_CHILD.0 | WS_TABSTOP.0 | WS_CLIPSIBLINGS.0),
                parent,
                310,
            )?
        };
        for (index, label) in ["设备档案", "使用时间线", "未关联证据"].iter().enumerate()
        {
            let mut text = wide(label);
            let item = TCITEMW {
                mask: TCIF_TEXT,
                pszText: PWSTR(text.as_mut_ptr()),
                ..Default::default()
            };
            unsafe {
                SendMessageW(
                    tabs,
                    TCM_INSERTITEMW,
                    WPARAM(index),
                    LPARAM((&item as *const TCITEMW) as isize),
                );
            }
        }

        let action_label = unsafe { create_static(parent, w!("动作："))? };
        let confidence_label = unsafe { create_static(parent, w!("最低可信度："))? };
        let action_filter =
            unsafe { create_combo(parent, ID_USB_ACTION_FILTER, &action_filter_items())? };
        let confidence_filter =
            unsafe { create_combo(parent, ID_USB_CONFIDENCE_FILTER, &confidence_filter_items())? };
        let list = unsafe {
            create_control(
                WS_EX_CLIENTEDGE,
                WC_LISTVIEWW,
                PCWSTR::null(),
                WINDOW_STYLE(
                    WS_CHILD.0
                        | WS_TABSTOP.0
                        | LVS_REPORT
                        | LVS_SHOWSELALWAYS
                        | LVS_OWNERDATA
                        | LVS_SINGLESEL,
                ),
                parent,
                311,
            )?
        };
        unsafe {
            SendMessageW(
                list,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                WPARAM(0),
                LPARAM((LVS_EX_FULLROWSELECT | LVS_EX_GRIDLINES | LVS_EX_DOUBLEBUFFER) as isize),
            );
            set_list_columns(list, &PROFILE_COLUMNS);
        }

        Ok(Self {
            tabs,
            list,
            action_label,
            action_filter,
            confidence_label,
            confidence_filter,
            profile_indices: RefCell::new(Vec::new()),
            timeline_indices: RefCell::new(Vec::new()),
            unmatched_indices: RefCell::new(Vec::new()),
            view: UsbView::Profiles,
            filter: UsbDeepFilter::default(),
            sort_view: None,
            sort_column: 0,
            sort_ascending: true,
        })
    }

    /// USB 页面之外必须隐藏全部专属控件，避免和网络/浏览器列表叠加。
    pub(super) unsafe fn set_visible(&self, visible: bool) {
        let command = if visible { SW_SHOW } else { SW_HIDE };
        for control in [
            self.tabs,
            self.list,
            self.action_label,
            self.action_filter,
            self.confidence_label,
            self.confidence_filter,
        ] {
            let _ = unsafe { ShowWindow(control, command) };
        }
    }

    /// 第二行筛选、Tab 和列表使用固定纵向节奏，详情框由主布局放在其下方。
    pub(super) unsafe fn layout(&self, content_x: i32, content_width: i32, details_top: i32) {
        let _ = unsafe { MoveWindow(self.action_label, content_x, 101, 48, 22, true) };
        let _ = unsafe { MoveWindow(self.action_filter, content_x + 50, 95, 165, 180, true) };
        let _ = unsafe { MoveWindow(self.confidence_label, content_x + 230, 101, 85, 22, true) };
        let _ = unsafe { MoveWindow(self.confidence_filter, content_x + 318, 95, 175, 180, true) };

        let tab_top = 130;
        let tab_height = (details_top - tab_top - 10).max(150);
        let _ = unsafe {
            MoveWindow(
                self.tabs,
                content_x,
                tab_top,
                content_width,
                tab_height,
                true,
            )
        };
        // ListView 是 Tab 的同级窗口，但严格放在其客户区内，避免额外子窗口转发。
        let _ = unsafe {
            MoveWindow(
                self.list,
                content_x + 8,
                tab_top + 30,
                (content_width - 16).max(1),
                (tab_height - 38).max(1),
                true,
            )
        };
    }

    fn visible_count(&self) -> usize {
        match self.view {
            UsbView::Profiles => self.profile_indices.borrow().len(),
            UsbView::Timeline => self.timeline_indices.borrow().len(),
            UsbView::Unmatched => self.unmatched_indices.borrow().len(),
        }
    }
}

unsafe fn create_combo(parent: HWND, id: i32, items: &[&str]) -> Result<HWND> {
    let combo = unsafe {
        create_control(
            WINDOW_EX_STYLE::default(),
            w!("COMBOBOX"),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_TABSTOP.0 | WS_VSCROLL.0 | CBS_DROPDOWNLIST as u32),
            parent,
            id,
        )?
    };
    for item in items {
        let text = wide(item);
        unsafe {
            SendMessageW(
                combo,
                CB_ADDSTRING,
                WPARAM(0),
                LPARAM(text.as_ptr() as isize),
            );
        }
    }
    unsafe {
        SendMessageW(combo, CB_SETCURSEL, WPARAM(0), LPARAM(0));
    }
    Ok(combo)
}

const fn action_filter_items() -> [&'static str; 7] {
    [
        "全部动作",
        "安装",
        "连接",
        "断开",
        "挂载",
        "文件访问痕迹",
        "设备出现痕迹",
    ]
}

const fn confidence_filter_items() -> [&'static str; 4] {
    ["全部可信度", "间接证据及以上", "高可信及以上", "已确认"]
}

/// 将五项筛选值映射到 Task 9 的共享规则；解析失败时保留上一次有效结果。
pub(super) unsafe fn apply_filter(
    state: &mut WindowState,
    query: &str,
    from: &str,
    to: &str,
) -> std::result::Result<(), String> {
    let filter = UsbDeepFilter::parse(
        query,
        from,
        to,
        unsafe { selected_action(state.usb.action_filter) },
        unsafe { selected_confidence(state.usb.confidence_filter) },
    )?;
    state.usb.filter = filter;
    unsafe { render(state) };
    Ok(())
}

pub(super) unsafe fn clear_filter_controls(state: &mut WindowState) {
    unsafe {
        SendMessageW(state.usb.action_filter, CB_SETCURSEL, WPARAM(0), LPARAM(0));
        SendMessageW(
            state.usb.confidence_filter,
            CB_SETCURSEL,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

fn combo_selection(combo: HWND) -> usize {
    let index = unsafe { SendMessageW(combo, CB_GETCURSEL, WPARAM(0), LPARAM(0)) }.0;
    if index < 0 { 0 } else { index as usize }
}

unsafe fn selected_action(combo: HWND) -> Option<EvidenceAction> {
    match combo_selection(combo) {
        1 => Some(EvidenceAction::Installed),
        2 => Some(EvidenceAction::Connected),
        3 => Some(EvidenceAction::Disconnected),
        4 => Some(EvidenceAction::Mounted),
        5 => Some(EvidenceAction::ShellAccess),
        6 => Some(EvidenceAction::Seen),
        _ => None,
    }
}

unsafe fn selected_confidence(combo: HWND) -> Option<AssociationConfidence> {
    match combo_selection(combo) {
        1 => Some(AssociationConfidence::Indirect),
        2 => Some(AssociationConfidence::High),
        3 => Some(AssociationConfidence::Confirmed),
        _ => None,
    }
}

/// 扫描完成或筛选改变后一次性重建三组索引，并保留当前视图的排序设置。
pub(super) unsafe fn render(state: &WindowState) {
    let Some(report) = state.report.as_ref().map(|report| &report.usb) else {
        state.usb.profile_indices.borrow_mut().clear();
        state.usb.timeline_indices.borrow_mut().clear();
        state.usb.unmatched_indices.borrow_mut().clear();
        unsafe { configure_list(&state.usb) };
        let _ = set_text(state.details, USB_FIXED_WARNING);
        let _ = set_text(
            state.status,
            &format!("正在读取 USB 历史……{USB_FIXED_WARNING}"),
        );
        return;
    };

    *state.usb.profile_indices.borrow_mut() = state.usb.filter.profile_indices(&report.deep);
    *state.usb.timeline_indices.borrow_mut() = state.usb.filter.timeline_indices(&report.deep);
    *state.usb.unmatched_indices.borrow_mut() = state
        .usb
        .filter
        .unmatched_indices(&report.deep)
        .into_iter()
        .filter_map(|index| u64::try_from(index).ok())
        .collect();

    if let Some(view) = state.usb.sort_view {
        unsafe { sort_view_indices(&state.usb, view, &report.deep) };
    }
    unsafe {
        configure_list(&state.usb);
        show_overview(state, report);
        update_status(state, report);
    }
}

unsafe fn configure_list(controls: &UsbControls) {
    let columns: &[(&str, i32)] = match controls.view {
        UsbView::Profiles => &PROFILE_COLUMNS,
        UsbView::Timeline => &TIMELINE_COLUMNS,
        UsbView::Unmatched => &UNMATCHED_COLUMNS,
    };
    unsafe {
        set_list_columns(controls.list, columns);
        SendMessageW(
            controls.list,
            LVM_SETITEMCOUNT,
            WPARAM(controls.visible_count()),
            LPARAM(0),
        );
        clear_selection(controls.list);
    }
}

unsafe fn clear_selection(list: HWND) {
    let state = LVITEMW {
        stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0),
        ..Default::default()
    };
    unsafe {
        SendMessageW(
            list,
            LVM_SETITEMSTATE,
            WPARAM(usize::MAX),
            LPARAM((&state as *const LVITEMW) as isize),
        );
    }
}

unsafe fn show_overview(state: &WindowState, report: &UsbScanReport) {
    let mut lines = report
        .sources
        .iter()
        .map(source_status_text)
        .collect::<Vec<_>>();
    lines.push(String::new());
    lines.push(format!("证据边界：{USB_FIXED_WARNING}"));
    let _ = set_text(state.details, &lines.join("\r\n"));
}

unsafe fn update_status(state: &WindowState, report: &UsbScanReport) {
    let profiles = state.usb.profile_indices.borrow().len();
    let timeline = state.usb.timeline_indices.borrow();
    let unmatched = state.usb.unmatched_indices.borrow().len();
    let indirect = timeline
        .iter()
        .filter(|index| {
            report
                .deep
                .timeline
                .get(**index)
                .is_some_and(|event| event.confidence == Some(AssociationConfidence::Indirect))
        })
        .count();
    let _ = set_text(
        state.status,
        &format!(
            "设备档案 {profiles} 个；已关联时间线 {} 条（间接证据 {indirect} 条）；未匹配证据 {unmatched} 条。{USB_FIXED_WARNING}",
            timeline.len()
        ),
    );
}

/// USB Tab 和虚拟列表通知必须先于共享表格处理，返回值表示是否已经消费。
pub(super) unsafe fn handle_notify(state: &mut WindowState, lparam: LPARAM) -> bool {
    if lparam.0 == 0 {
        return false;
    }
    let header = unsafe { &*(lparam.0 as *const NMHDR) };
    if header.hwndFrom == state.usb.tabs {
        if header.code == TCN_SELCHANGE {
            let index =
                unsafe { SendMessageW(state.usb.tabs, TCM_GETCURSEL, WPARAM(0), LPARAM(0)) }.0;
            state.usb.view = match index {
                1 => UsbView::Timeline,
                2 => UsbView::Unmatched,
                _ => UsbView::Profiles,
            };
            unsafe {
                configure_list(&state.usb);
                if let Some(report) = state.report.as_ref().map(|report| &report.usb) {
                    show_overview(state, report);
                    update_status(state, report);
                }
            }
        }
        return true;
    }
    if header.hwndFrom != state.usb.list {
        return false;
    }

    match header.code {
        LVN_GETDISPINFOW => unsafe { provide_cell_text(state, lparam) },
        LVN_COLUMNCLICK => unsafe { handle_column_click(state, lparam) },
        LVN_ITEMCHANGED => unsafe { handle_item_changed(state, lparam) },
        _ => {}
    }
    true
}

unsafe fn provide_cell_text(state: &WindowState, lparam: LPARAM) {
    let display = unsafe { &mut *(lparam.0 as *mut NMLVDISPINFOW) };
    if display.item.iItem < 0 || display.item.iSubItem < 0 {
        return;
    }
    let (Ok(row), Ok(column)) = (
        usize::try_from(display.item.iItem),
        usize::try_from(display.item.iSubItem),
    ) else {
        return;
    };
    let Some(value) = cell_text(state, row, column) else {
        return;
    };
    unsafe { copy_to_list_buffer(&display.item, &value) };
}

fn cell_text(state: &WindowState, row: usize, column: usize) -> Option<String> {
    let report = &state.report.as_ref()?.usb.deep;
    let index = match state.usb.view {
        UsbView::Profiles => *state.usb.profile_indices.borrow().get(row)?,
        UsbView::Timeline => *state.usb.timeline_indices.borrow().get(row)?,
        UsbView::Unmatched => unmatched_index_at(
            &state.usb.unmatched_indices.borrow(),
            row,
            report.timeline.len(),
        )?,
    };
    visible_text(report, state.usb.view, index, column)
}

unsafe fn handle_column_click(state: &mut WindowState, lparam: LPARAM) {
    let notification = unsafe { &*(lparam.0 as *const NMLISTVIEW) };
    if notification.iSubItem < 0 {
        return;
    }
    let Ok(column) = usize::try_from(notification.iSubItem) else {
        return;
    };
    let column_count = match state.usb.view {
        UsbView::Profiles => PROFILE_COLUMNS.len(),
        UsbView::Timeline => TIMELINE_COLUMNS.len(),
        UsbView::Unmatched => UNMATCHED_COLUMNS.len(),
    };
    if column >= column_count || state.report.is_none() {
        return;
    }
    if state.usb.sort_view == Some(state.usb.view) && state.usb.sort_column == column {
        state.usb.sort_ascending = !state.usb.sort_ascending;
    } else {
        state.usb.sort_view = Some(state.usb.view);
        state.usb.sort_column = column;
        state.usb.sort_ascending = true;
    }
    let Some(report) = state.report.as_ref().map(|report| &report.usb) else {
        return;
    };
    unsafe {
        sort_view_indices(&state.usb, state.usb.view, &report.deep);
        clear_selection(state.usb.list);
        show_overview(state, report);
        if let Some(last) = state
            .usb
            .visible_count()
            .checked_sub(1)
            .and_then(|index| isize::try_from(index).ok())
        {
            SendMessageW(state.usb.list, LVM_REDRAWITEMS, WPARAM(0), LPARAM(last));
        }
    }
}

unsafe fn sort_view_indices(controls: &UsbControls, view: UsbView, report: &UsbDeepReport) {
    match view {
        UsbView::Profiles => sort_indices(
            &mut controls.profile_indices.borrow_mut(),
            view,
            controls.sort_column,
            controls.sort_ascending,
            report,
        ),
        UsbView::Timeline => sort_indices(
            &mut controls.timeline_indices.borrow_mut(),
            view,
            controls.sort_column,
            controls.sort_ascending,
            report,
        ),
        UsbView::Unmatched => sort_unmatched_indices(
            &mut controls.unmatched_indices.borrow_mut(),
            controls.sort_column,
            controls.sort_ascending,
            report,
        ),
    }
}

unsafe fn handle_item_changed(state: &WindowState, lparam: LPARAM) {
    let notification = unsafe { &*(lparam.0 as *const NMLISTVIEW) };
    if notification.iItem < 0 || notification.uNewState & LVIS_SELECTED.0 == 0 {
        return;
    }
    let Ok(row) = usize::try_from(notification.iItem) else {
        return;
    };
    if let Some(text) = selected_details(state, row) {
        let _ = set_text(state.details, &text);
    }
}

fn selected_details(state: &WindowState, row: usize) -> Option<String> {
    let report = &state.report.as_ref()?.usb.deep;
    match state.usb.view {
        UsbView::Profiles => {
            let index = *state.usb.profile_indices.borrow().get(row)?;
            let profile = report.profiles.get(index)?;
            Some(profile_details(profile, report))
        }
        UsbView::Timeline => {
            let index = *state.usb.timeline_indices.borrow().get(row)?;
            let event = report.timeline.get(index)?;
            let evidence = evidence_for_event(report, event)?;
            Some(event_details(evidence, event, false))
        }
        UsbView::Unmatched => {
            let index = unmatched_index_at(
                &state.usb.unmatched_indices.borrow(),
                row,
                report.timeline.len(),
            )?;
            let event = report.timeline.get(index)?;
            let evidence = evidence_for_event(report, event)?;
            Some(event_details(evidence, event, true))
        }
    }
}

/// 从虚拟列表行安全恢复时间线索引；空行、平台宽度溢出和报告越界均返回 `None`。
fn unmatched_index_at(indices: &[u64], row: usize, timeline_len: usize) -> Option<usize> {
    let index = usize::try_from(*indices.get(row)?).ok()?;
    (index < timeline_len).then_some(index)
}

fn profile_details(profile: &UsbDeviceProfile, report: &UsbDeepReport) -> String {
    let base = usb_profile_details(profile, &report.evidence, &report.timeline);
    let evidence_ids = if profile.evidence_ids.is_empty() {
        "—".to_string()
    } else {
        profile
            .evidence_ids
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join("、")
    };
    let lines = [
        format!("类别：{}", optional_text(profile.category.as_deref())),
        format!("厂商：{}", optional_text(profile.vendor_name.as_deref())),
        format!("设备实例：{}", list_or_dash(&profile.device_instances)),
        format!("容器 ID：{}", list_or_dash(&profile.container_ids)),
        time_pair("首次痕迹", profile.first_seen.as_ref()),
        time_pair("最后痕迹", profile.last_seen.as_ref()),
        format!("证据 ID：{evidence_ids}"),
        confidence_explanation(Some(profile.highest_confidence)),
        format!("固定证据警示：{USB_FIXED_WARNING}"),
    ];
    format!("{base}\r\n{}", lines.join("\r\n"))
}

fn event_details(
    evidence: &UsbEvidenceRecord,
    event: &UsbTimelineEvent,
    unmatched: bool,
) -> String {
    let base = if unmatched {
        usb_unmatched_details(evidence, event)
    } else {
        usb_timeline_details(evidence, event)
    };
    let mut lines = vec![
        time_pair("证据时间", evidence.time.as_ref()),
        format!("VID:PID：{}", evidence_vid_pid(evidence)),
        format!("序列号：{}", optional_text(evidence.serial.as_deref())),
        format!(
            "设备实例：{}",
            optional_text(evidence.device_instance.as_deref())
        ),
        format!(
            "容器 ID：{}",
            optional_text(evidence.container_id.as_deref())
        ),
        format!(
            "存储标识：{}",
            optional_text(evidence.storage_id.as_deref())
        ),
        format!(
            "卷 GUID：{}",
            optional_text(evidence.volume_guid.as_deref())
        ),
        format!(
            "盘符 / 卷标：{} / {}",
            optional_text(evidence.drive_letter.as_deref()),
            optional_text(evidence.volume_label.as_deref())
        ),
        format!(
            "用户 SID / 名称：{} / {}",
            optional_text(evidence.user_sid.as_deref()),
            optional_text(evidence.user_name.as_deref())
        ),
        confidence_explanation(event.confidence),
    ];
    if let Some(duration) = paired_duration_text(evidence, event) {
        lines.push(duration);
    }
    lines.push(format!("固定证据警示：{USB_FIXED_WARNING}"));
    format!("{base}\r\n{}", lines.join("\r\n"))
}

fn time_pair(label: &str, time: Option<&DateTime<Utc>>) -> String {
    match time {
        Some(time) => format!(
            "{label} UTC：{}\r\n{label} 本地：{}",
            time.format("%Y-%m-%d %H:%M:%S UTC"),
            time.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S")
        ),
        None => format!("{label} UTC：未记录\r\n{label} 本地：未记录"),
    }
}

fn confidence_explanation(confidence: Option<AssociationConfidence>) -> String {
    let text = match confidence {
        Some(AssociationConfidence::Confirmed) => {
            "关联可信度说明：证据含可直接对应档案的强标识；不等于证明所有动作均发生。"
        }
        Some(AssociationConfidence::High) => "关联可信度说明：多项标识一致但仍需结合原始来源复核。",
        Some(AssociationConfidence::Indirect) => {
            "关联可信度说明：仅为间接归属，不能据此确认插拔或文件打开。"
        }
        None => "关联可信度说明：未能判定归属可信度。",
    };
    text.to_string()
}

fn optional_text(value: Option<&str>) -> &str {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("—")
}

fn evidence_vid_pid(evidence: &UsbEvidenceRecord) -> String {
    match (
        optional_value(evidence.vid.as_deref()),
        optional_value(evidence.pid.as_deref()),
    ) {
        (Some(vid), Some(pid)) => format!("{vid}:{pid}"),
        _ => "—".to_string(),
    }
}

fn optional_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn list_or_dash(values: &[String]) -> String {
    if values.is_empty() {
        "—".to_string()
    } else {
        values.join("；")
    }
}

/// `LVN_GETDISPINFOW` 提供的缓冲区只在回调期间有效，因此直接复制 UTF-16 文本，
/// 不把临时 `String` 的指针保存到控件或窗口状态。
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

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use crate::usb::model::{
        AssociationConfidence, ConnectionState, EvidenceAction, UsbDeepReport, UsbDeviceProfile,
        UsbEvidenceRecord, UsbTimelineEvent,
    };

    use super::{
        UsbView, paired_duration_text, sort_indices, sort_unmatched_indices, unmatched_index_at,
    };

    fn profile(id: usize, name: &str, evidence_count: usize) -> UsbDeviceProfile {
        UsbDeviceProfile {
            id,
            display_name: name.to_string(),
            category: None,
            vendor_name: None,
            vid: None,
            pid: None,
            serial: None,
            device_instances: Vec::new(),
            container_ids: Vec::new(),
            first_seen: None,
            last_seen: None,
            state: ConnectionState::Unknown,
            highest_confidence: AssociationConfidence::Indirect,
            evidence_ids: (1..=evidence_count as u64).collect(),
            conflict: None,
        }
    }

    #[test]
    fn profile_evidence_count_sort_is_numeric_and_deterministic() {
        let report = UsbDeepReport {
            profiles: vec![profile(0, "beta", 10), profile(1, "Alpha", 2)],
            ..Default::default()
        };
        let mut indices = vec![0, 1];

        sort_indices(&mut indices, UsbView::Profiles, 5, true, &report);
        assert_eq!(indices, vec![1, 0]);

        sort_indices(&mut indices, UsbView::Profiles, 5, false, &report);
        assert_eq!(indices, vec![0, 1]);
    }

    #[test]
    fn profile_text_sort_is_case_insensitive_and_time_sort_keeps_missing_last() {
        let time = Utc.with_ymd_and_hms(2026, 7, 1, 0, 0, 0).unwrap();
        let mut beta = profile(0, "beta", 1);
        let mut alpha = profile(1, "Alpha", 1);
        alpha.first_seen = Some(time);
        beta.first_seen = None;
        let report = UsbDeepReport {
            profiles: vec![beta, alpha],
            ..Default::default()
        };
        let mut indices = vec![0, 1];

        sort_indices(&mut indices, UsbView::Profiles, 0, true, &report);
        assert_eq!(indices, vec![1, 0]);

        sort_indices(&mut indices, UsbView::Profiles, 3, false, &report);
        assert_eq!(indices, vec![1, 0]);
    }

    #[test]
    fn timeline_time_sort_uses_timestamp_and_keeps_missing_time_last() {
        let older = Utc.with_ymd_and_hms(2026, 7, 1, 0, 0, 0).unwrap();
        let newer = Utc.with_ymd_and_hms(2026, 7, 2, 0, 0, 0).unwrap();
        let mut missing = UsbEvidenceRecord::new(EvidenceAction::Seen, None, "s", "missing");
        missing.id = 1;
        let mut recent =
            UsbEvidenceRecord::new(EvidenceAction::Connected, Some(newer), "s", "newer");
        recent.id = 2;
        let mut old = UsbEvidenceRecord::new(EvidenceAction::Connected, Some(older), "s", "older");
        old.id = 3;
        let report = UsbDeepReport {
            evidence: vec![missing, recent, old],
            timeline: (1..=3)
                .map(|id| UsbTimelineEvent {
                    evidence_id: id,
                    profile_id: Some(0),
                    confidence: Some(AssociationConfidence::Confirmed),
                    association_reason: String::new(),
                    conflict: None,
                    paired_evidence_id: None,
                    duration_seconds: None,
                })
                .collect(),
            ..Default::default()
        };
        let mut indices = vec![0, 1, 2];

        sort_indices(&mut indices, UsbView::Timeline, 0, false, &report);
        assert_eq!(indices, vec![1, 2, 0]);
    }

    #[test]
    fn unmatched_sort_uses_its_visible_text_columns() {
        let mut zulu = UsbEvidenceRecord::new(EvidenceAction::Seen, None, "z-source", "z");
        zulu.id = 1;
        let mut alpha = UsbEvidenceRecord::new(EvidenceAction::Seen, None, "A-source", "a");
        alpha.id = 2;
        let report = UsbDeepReport {
            evidence: vec![zulu, alpha],
            timeline: (1..=2)
                .map(|id| UsbTimelineEvent {
                    evidence_id: id,
                    profile_id: None,
                    confidence: None,
                    association_reason: String::new(),
                    conflict: None,
                    paired_evidence_id: None,
                    duration_seconds: None,
                })
                .collect(),
            ..Default::default()
        };
        let mut indices = vec![0_u64, 1];

        sort_unmatched_indices(&mut indices, 4, true, &report);
        assert_eq!(indices, vec![1, 0]);

        let mut empty = Vec::new();
        sort_unmatched_indices(&mut empty, 4, true, &report);
        assert!(empty.is_empty());

        let mut out_of_bounds = vec![u64::MAX, 1];
        sort_unmatched_indices(&mut out_of_bounds, 4, true, &report);
        assert_eq!(out_of_bounds, vec![1, u64::MAX]);

        assert_eq!(
            unmatched_index_at(&indices, 0, report.timeline.len()),
            Some(1)
        );
        assert_eq!(unmatched_index_at(&empty, 0, report.timeline.len()), None);
        assert_eq!(
            unmatched_index_at(&out_of_bounds, 1, report.timeline.len()),
            None
        );
    }

    #[test]
    fn paired_duration_is_only_shown_for_direct_paired_disconnect() {
        let disconnected = UsbEvidenceRecord::new(EvidenceAction::Disconnected, None, "s", "event");
        let mut event = UsbTimelineEvent {
            evidence_id: 8,
            profile_id: Some(0),
            confidence: Some(AssociationConfidence::Confirmed),
            association_reason: String::new(),
            conflict: None,
            paired_evidence_id: Some(7),
            duration_seconds: Some(3661),
        };

        assert_eq!(
            paired_duration_text(&disconnected, &event),
            Some("配对连接证据 ID：7\r\n持续时间：1小时 1分 1秒".to_string())
        );

        event.confidence = Some(AssociationConfidence::Indirect);
        assert_eq!(paired_duration_text(&disconnected, &event), None);

        event.confidence = None;
        assert_eq!(paired_duration_text(&disconnected, &event), None);

        event.confidence = Some(AssociationConfidence::High);
        event.profile_id = None;
        assert_eq!(paired_duration_text(&disconnected, &event), None);
    }
}
