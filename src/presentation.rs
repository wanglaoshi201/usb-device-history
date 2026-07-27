//! 将采集层数据转换为界面可直接显示的中文文本。

use chrono::Local;

use crate::app::{SourceState, SourceStatus, UsbScanReport};
use crate::bluetooth::{BluetoothDevice, BluetoothDeviceKind};
use crate::browser::{BrowserScanReport, BrowserVisit};
use crate::device::UsbDevice;
use crate::mobile::{MobileKind, MobileProfile};
use crate::network::{
    NETWORK_PROFILE_CHANNEL, NLA_CHANNEL, NetworkEvent, NetworkKind, NetworkScanReport,
    WLAN_CHANNEL,
};
use crate::usb::model::{
    AssociationConfidence, ConnectionState, UsbDeviceProfile, UsbEvidenceRecord, UsbTimelineEvent,
};
use crate::windows_update::{UpdateOperation, UpdateResult};

const USB_EVIDENCE_LIMIT: &str = "系统现有痕迹不代表完整插拔流水";

/// 手机档案页只投影已确认字段，缺失时间和标识保持明确占位。
pub fn mobile_profile_row_values(value: &MobileProfile) -> [String; 8] {
    let kind = match value.kind {
        MobileKind::Android => "Android",
        MobileKind::Apple => "iPhone/Apple",
        MobileKind::Portable => "其他便携设备",
        MobileKind::Unknown => "无法确认",
    };
    [
        missing_as_dash(&value.display_name),
        kind.to_string(),
        optional_as_dash(value.manufacturer.as_deref()),
        vid_pid_text(value.vid.as_deref(), value.pid.as_deref()),
        optional_as_dash(value.serial.as_deref()),
        format_usb_time(value.first_seen.as_ref()),
        format_usb_time(value.last_seen.as_ref()),
        connection_state_text(value.state).to_string(),
    ]
}

/// 蓝牙设备页区分扫描时连接状态与系统已记忆/已配对标志。
pub fn bluetooth_row_values(value: &BluetoothDevice) -> [String; 8] {
    let kind = match value.kind {
        BluetoothDeviceKind::Computer => "计算机",
        BluetoothDeviceKind::Phone => "手机",
        BluetoothDeviceKind::Network => "网络设备",
        BluetoothDeviceKind::AudioVideo => "音频/视频设备",
        BluetoothDeviceKind::Peripheral => "外设",
        BluetoothDeviceKind::Imaging => "影像设备",
        BluetoothDeviceKind::Wearable => "可穿戴设备",
        BluetoothDeviceKind::Toy => "玩具",
        BluetoothDeviceKind::Health => "健康设备",
        BluetoothDeviceKind::Unknown => "无法确认",
    };
    let time = |time: Option<&chrono::DateTime<Local>>| {
        time.map(|value| value.format("%Y-%m-%d %H:%M:%S").to_string())
            .unwrap_or_else(|| "未记录".to_string())
    };
    [
        missing_as_dash(&value.name),
        missing_as_dash(&value.address),
        kind.to_string(),
        yes_no(value.connected),
        yes_no(value.remembered),
        yes_no(value.authenticated),
        time(value.last_seen.as_ref()),
        time(value.last_used.as_ref()),
    ]
}

fn yes_no(value: bool) -> String {
    if value { "是" } else { "否" }.to_string()
}

pub fn update_operation_text(value: UpdateOperation) -> String {
    match value {
        UpdateOperation::Installation => "安装".to_string(),
        UpdateOperation::Uninstallation => "卸载".to_string(),
        UpdateOperation::Unknown(code) => format!("未知（代码 {code}）"),
    }
}

pub fn update_result_text(value: UpdateResult) -> String {
    match value {
        UpdateResult::NotStarted => "未开始".to_string(),
        UpdateResult::InProgress => "进行中".to_string(),
        UpdateResult::Succeeded => "成功".to_string(),
        UpdateResult::SucceededWithErrors => "成功但有错误".to_string(),
        UpdateResult::Failed => "失败".to_string(),
        UpdateResult::Aborted => "已中止".to_string(),
        UpdateResult::Unknown(code) => format!("未知（代码 {code}）"),
    }
}

/// 生成 USB 列表的七个固定列，避免 Win32 控件层重复判断缺失字段。
pub fn usb_row_values(device: &UsbDevice) -> [String; 7] {
    let vid_pid = match (&device.vid, &device.pid) {
        (Some(vid), Some(pid)) => format!("{vid}:{pid}"),
        _ => "—".to_string(),
    };
    let install_time = device
        .install_time
        .map(|time| {
            time.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| "未记录".to_string());

    [
        device.device_category.as_str().to_string(),
        device.display_name().to_string(),
        vid_pid,
        missing_as_dash(&device.serial_number),
        device
            .vendor_name
            .clone()
            .unwrap_or_else(|| "—".to_string()),
        install_time,
        device.install_time_source.unwrap_or("未记录").to_string(),
    ]
}

/// 生成 USB 设备档案页的八个固定列；档案状态只描述最近已知连接事件。
pub fn usb_profile_row_values(profile: &UsbDeviceProfile) -> [String; 8] {
    [
        missing_as_dash(&profile.display_name),
        profile.details.kind.as_str().to_string(),
        profile.details.placement.as_str().to_string(),
        vid_pid_text(profile.vid.as_deref(), profile.pid.as_deref()),
        optional_as_dash(profile.serial.as_deref()),
        format_usb_time(profile.last_seen.as_ref()),
        connection_state_text(profile.state).to_string(),
        profile.highest_confidence.as_str().to_string(),
    ]
}

/// 生成 USB 证据时间线的七个固定列。
pub fn usb_timeline_row_values(
    evidence: &UsbEvidenceRecord,
    event: &UsbTimelineEvent,
) -> [String; 7] {
    [
        format_usb_time(evidence.time.as_ref()),
        evidence.action.as_str().to_string(),
        evidence_identifier(evidence),
        evidence_user(evidence),
        confidence_text(event.confidence).to_string(),
        missing_as_dash(&evidence.source_name),
        missing_as_dash(&event.association_reason),
    ]
}

/// 生成未匹配证据页的六个固定列；精确原因由对应时间线事件在详情中展示。
pub fn usb_unmatched_row_values(evidence: &UsbEvidenceRecord) -> [String; 6] {
    [
        format_usb_time(evidence.time.as_ref()),
        evidence.action.as_str().to_string(),
        evidence_identifier(evidence),
        evidence_user(evidence),
        missing_as_dash(&evidence.source_name),
        "未能关联到设备档案（请查看详情）".to_string(),
    ]
}

/// 生成时间线右侧详情，完整保留来源定位、原始值、关联依据和证据边界。
pub fn usb_timeline_details(evidence: &UsbEvidenceRecord, event: &UsbTimelineEvent) -> String {
    let mut lines = evidence_detail_lines(evidence);
    lines.push(format!("关联可信度：{}", confidence_text(event.confidence)));
    lines.push(format!(
        "关联依据：{}",
        missing_as_dash(&event.association_reason)
    ));
    if let Some(conflict) = nonempty(event.conflict.as_deref()) {
        lines.push(format!("关联冲突：{conflict}"));
    }
    lines.push(format!("证据局限：{USB_EVIDENCE_LIMIT}"));
    lines.join("\r\n")
}

/// 生成设备档案右侧详情，不把档案存在误写成设备曾插入或文件曾打开。
pub fn usb_profile_details(
    profile: &UsbDeviceProfile,
    evidence: &[UsbEvidenceRecord],
    timeline: &[UsbTimelineEvent],
) -> String {
    let mut reasons = Vec::new();
    for reason in timeline
        .iter()
        .filter(|event| event.profile_id == Some(profile.id))
        .filter_map(|event| nonempty(Some(&event.association_reason)))
    {
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    }
    let mut lines = vec![
        format!("设备名称：{}", missing_as_dash(&profile.display_name)),
        format!(
            "VID:PID：{}",
            vid_pid_text(profile.vid.as_deref(), profile.pid.as_deref())
        ),
        format!("序列号：{}", optional_as_dash(profile.serial.as_deref())),
        format!("设备类型：{}", profile.details.kind.as_str()),
        format!("设备位置：{}", profile.details.placement.as_str()),
        format!("位置判读依据：{}", profile.details.placement_reason),
        format!(
            "设备制造商：{}",
            optional_as_dash(profile.details.manufacturer.as_deref())
        ),
        format!(
            "驱动提供商：{}",
            optional_as_dash(profile.details.driver_provider.as_deref())
        ),
        format!(
            "驱动版本：{}",
            optional_as_dash(profile.details.driver_version.as_deref())
        ),
        format!(
            "驱动日期：{}",
            optional_as_dash(profile.details.driver_date.as_deref())
        ),
        format!(
            "VID 注册厂商：{}",
            optional_as_dash(profile.details.vid_vendor.as_deref())
        ),
        format!(
            "芯片/控制器厂商：{}",
            optional_as_dash(profile.details.chip_vendor.as_deref())
        ),
        format!("关联证据数：{}", profile.evidence_ids.len()),
        format!("最近已知连接状态：{}", connection_state_text(profile.state)),
        format!("最高关联可信度：{}", profile.highest_confidence.as_str()),
        format!(
            "档案归并依据：{}",
            if reasons.is_empty() {
                "未记录".to_string()
            } else {
                reasons.join("；")
            }
        ),
    ];
    if let Some(conflict) = nonempty(profile.conflict.as_deref()) {
        lines.push(format!("关联冲突：{conflict}"));
    }
    for record in profile
        .evidence_ids
        .iter()
        .filter_map(|id| usb_evidence_by_id(evidence, *id))
    {
        lines.push(format!(
            "来源：{} / {}",
            missing_as_dash(&record.source_name),
            missing_as_dash(&record.source_locator)
        ));
        append_original_values(&mut lines, record);
    }
    lines.push(format!("证据局限：{USB_EVIDENCE_LIMIT}"));
    lines.join("\r\n")
}

/// 生成未匹配证据详情，明确展示没有归档到设备的原因。
pub fn usb_unmatched_details(evidence: &UsbEvidenceRecord, event: &UsbTimelineEvent) -> String {
    let mut lines = evidence_detail_lines(evidence);
    lines.push(format!("关联可信度：{}", confidence_text(event.confidence)));
    lines.push(format!(
        "未匹配原因：{}",
        missing_as_dash(&event.association_reason)
    ));
    if let Some(conflict) = nonempty(event.conflict.as_deref()) {
        lines.push(format!("关联冲突：{conflict}"));
    }
    lines.push(format!("证据局限：{USB_EVIDENCE_LIMIT}"));
    lines.join("\r\n")
}

/// 生成单个数据源的用户可理解状态；底层错误保留在括号中便于排查。
pub fn source_status_text(status: &SourceStatus) -> String {
    let detail = status.detail.as_deref().unwrap_or("");
    let state = match status.state {
        SourceState::Available => "可用",
        SourceState::Empty => "未发现记录",
        SourceState::Unavailable => "系统未提供",
        SourceState::AccessDenied
            if detail.contains("部分节点失败")
                && detail_count(detail, "已保留 ").is_some_and(|count| count > 0) =>
        {
            "部分节点权限不足"
        }
        SourceState::AccessDenied => "权限不足",
        SourceState::Corrupt => "内容损坏",
        SourceState::ClearedOrRotated => "可能已清理或轮转",
        SourceState::Truncated => "达到读取上限",
        SourceState::Failed
            if detail_count(detail, "保留：").is_some_and(|count| count > 0)
                && detail_count(detail, "拒绝：").is_some_and(|count| count > 0) =>
        {
            "部分记录解析失败"
        }
        SourceState::Failed => "读取失败",
    };
    if detail.trim().is_empty() {
        format!("{}：{}", status.name, state)
    } else {
        format!("{}：{}（{}）", status.name, state, detail)
    }
}

/// 读取详情标记后的连续 ASCII 数字；缺失、空值或溢出时不返回计数。
fn detail_count(detail: &str, marker: &str) -> Option<usize> {
    let value = detail.split_once(marker)?.1.trim_start();
    let end = value
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(value.len());
    value[..end].parse().ok()
}

/// 生成 USB 页底部扫描摘要。
pub fn usb_scan_summary(report: &UsbScanReport) -> String {
    let completeness = if report.is_partial() {
        "部分数据源读取失败或未完整读取，无法确认完整总数"
    } else {
        "数据源读取完成"
    };
    format!(
        "扫描完成：当前已读取 {} 个 USB 设备，当前可移动盘 {} 个；{}。扫描时间 {}",
        report.devices.len(),
        report.current_removable_drives.len(),
        completeness,
        report.scanned_at.format("%Y-%m-%d %H:%M:%S")
    )
}

/// 生成网络时间线的七个固定列。
pub fn network_row_values(event: &NetworkEvent) -> [String; 7] {
    let reason = match (&event.reason, &event.reason_code) {
        (Some(reason), Some(code)) => format!("{reason}（代码 {code}）"),
        (Some(reason), None) => reason.clone(),
        (None, Some(code)) => format!("代码 {code}"),
        (None, None) => "—".to_string(),
    };
    let source = match event.channel {
        WLAN_CHANNEL => "WLAN-AutoConfig",
        NETWORK_PROFILE_CHANNEL => "NetworkProfile",
        NLA_CHANNEL => "NlaSvc",
        _ => event.channel,
    };

    [
        event
            .time
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string(),
        event.kind.as_str().to_string(),
        event.action.as_str().to_string(),
        event
            .network_name
            .clone()
            .unwrap_or_else(|| "—".to_string()),
        event
            .adapter_name
            .clone()
            .unwrap_or_else(|| "—".to_string()),
        reason,
        match event.interface_guid.as_deref() {
            Some(guid) => format!("{source} / {} / {guid}", event.event_id),
            None => format!("{source} / {}", event.event_id),
        },
    ]
}

/// 生成网络页底部扫描摘要，并明确区分无线与介质类型不确定的系统网络事件。
pub fn network_scan_summary(report: &NetworkScanReport) -> String {
    let wireless = report
        .events
        .iter()
        .filter(|event| event.kind == NetworkKind::Wireless)
        .count();
    let other = report.events.len() - wireless;
    let completeness = if report.is_partial() {
        "部分数据源读取失败，无法确认完整总数"
    } else {
        "数据源读取完成"
    };
    format!(
        "网络记录：无线 {} 条，有线/系统 {} 条，当前已读取 {} 条；{}。",
        wireless,
        other,
        report.events.len(),
        completeness
    )
}

/// 生成浏览器虚拟列表的十个固定列，分别展示记录、缓存与结果边界。
pub fn browser_row_values(visit: &BrowserVisit) -> [String; 10] {
    use crate::browser::{BrowserRecordState, CacheEvidence, VisitOutcome};

    [
        visit
            .time
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string(),
        visit.browser.to_string(),
        visit.profile.clone(),
        visit.title.clone().unwrap_or_else(|| "—".to_string()),
        visit.domain.clone().unwrap_or_else(|| "—".to_string()),
        visit.url.clone(),
        match visit.record_state {
            BrowserRecordState::HistoryRecorded => "已产生访问记录",
        }
        .to_string(),
        match visit.cache_evidence {
            CacheEvidence::Present => "有缓存证据",
            CacheEvidence::Unknown => "无法确认",
        }
        .to_string(),
        match visit.outcome {
            VisitOutcome::Unknown => "无法确认",
        }
        .to_string(),
        visit
            .source_path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| "IE URL History COM".to_string()),
    ]
}

/// 浏览器页始终附带证据边界，避免把落盘历史误判为成功加载证明。
pub fn browser_scan_summary(report: &BrowserScanReport) -> String {
    let completeness = if report.is_partial() {
        "部分数据源读取失败，无法确认完整总数"
    } else {
        "数据源读取完成"
    };
    format!(
        "浏览器访问记录当前已读取 {} 条；{}。注意：历史记录表示浏览器曾记录该地址，不能证明网页已成功加载。",
        report.visits.len(),
        completeness
    )
}

fn missing_as_dash(value: &str) -> String {
    if value.trim().is_empty() {
        "—".to_string()
    } else {
        value.to_string()
    }
}

fn optional_as_dash(value: Option<&str>) -> String {
    value
        .map(missing_as_dash)
        .unwrap_or_else(|| "—".to_string())
}

fn vid_pid_text(vid: Option<&str>, pid: Option<&str>) -> String {
    match (nonempty(vid), nonempty(pid)) {
        (Some(vid), Some(pid)) => format!("{vid}:{pid}"),
        _ => "—".to_string(),
    }
}

fn format_usb_time(time: Option<&chrono::DateTime<chrono::Utc>>) -> String {
    time.map(|value| {
        value
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string()
    })
    .unwrap_or_else(|| "未记录".to_string())
}

fn connection_state_text(state: ConnectionState) -> &'static str {
    match state {
        ConnectionState::Present => "当前在线",
        ConnectionState::NotPresent => "当前未检测到",
        ConnectionState::Connected => "已连接",
        ConnectionState::Disconnected => "已断开",
        ConnectionState::Unknown => "未知",
    }
}

fn confidence_text(confidence: Option<AssociationConfidence>) -> &'static str {
    confidence
        .map(AssociationConfidence::as_str)
        .unwrap_or("未判定")
}

fn evidence_identifier(evidence: &UsbEvidenceRecord) -> String {
    if let Some(instance) = nonempty(evidence.device_instance.as_deref()) {
        return instance.to_string();
    }
    match (
        nonempty(evidence.vid.as_deref()),
        nonempty(evidence.pid.as_deref()),
        nonempty(evidence.serial.as_deref()),
    ) {
        (Some(vid), Some(pid), Some(serial)) => return format!("{vid}:{pid} / {serial}"),
        (Some(vid), Some(pid), _) => return format!("{vid}:{pid}"),
        _ => {}
    }
    [
        evidence.storage_id.as_deref(),
        evidence.volume_guid.as_deref(),
        evidence.drive_letter.as_deref(),
        Some(evidence.source_locator.as_str()),
    ]
    .into_iter()
    .find_map(nonempty)
    .unwrap_or("—")
    .to_string()
}

fn evidence_user(evidence: &UsbEvidenceRecord) -> String {
    nonempty(evidence.user_name.as_deref())
        .or_else(|| nonempty(evidence.user_sid.as_deref()))
        .unwrap_or("—")
        .to_string()
}

fn evidence_detail_lines(evidence: &UsbEvidenceRecord) -> Vec<String> {
    let mut lines = vec![
        format!("时间：{}", format_usb_time(evidence.time.as_ref())),
        format!("动作：{}", evidence.action.as_str()),
        format!(
            "来源：{} / {}",
            missing_as_dash(&evidence.source_name),
            missing_as_dash(&evidence.source_locator)
        ),
    ];
    append_original_values(&mut lines, evidence);
    lines
}

fn append_original_values(lines: &mut Vec<String>, evidence: &UsbEvidenceRecord) {
    if let Some(record_id) = nonempty(evidence.source_record_id.as_deref()) {
        lines.push(format!("来源记录号：{record_id}"));
    }
    if let Some(original_time) = nonempty(evidence.original_time.as_deref()) {
        lines.push(format!("原始时间：{original_time}"));
    }
    for (name, value) in &evidence.raw_fields {
        lines.push(format!(
            "{}：{}",
            missing_as_dash(name),
            missing_as_dash(value)
        ));
    }
    if let Some(warning) = nonempty(evidence.warning.as_deref()) {
        lines.push(format!("证据提示：{warning}"));
    }
}

/// 关联器输出的证据编号是从 1 开始的向量位置；不符合约定的编号不得串到其他证据。
fn usb_evidence_by_id(evidence: &[UsbEvidenceRecord], id: u64) -> Option<&UsbEvidenceRecord> {
    let index = usize::try_from(id.checked_sub(1)?).ok()?;
    evidence.get(index).filter(|record| record.id == id)
}

fn nonempty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}
