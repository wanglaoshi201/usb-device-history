//! USB 历史证据的统一模型。

pub mod classify;
pub mod correlate;
pub mod current;
pub mod filter;
pub mod model;
pub mod shell_links;
pub mod user_artifacts;

use std::collections::HashMap;

use chrono::{DateTime, Local, Utc};

use crate::app::{SourceState, SourceStatus, UsbScanReport};
use crate::{eventlog, mounted, registry, setupapi, wmi_query};
use correlate::correlate_evidence;
use model::{UsbDeepReport, UsbEvidenceRecord};

/// USB 深度扫描的固定阶段；UI 只显示文本，不参与采集逻辑。
pub const USB_SCAN_STAGES: [&str; 7] = [
    "正在枚举当前在线 USB 设备……",
    "正在读取 USB 设备注册表……",
    "正在读取 SetupAPI 安装日志……",
    "正在读取 USB 事件日志……",
    "正在读取用户挂载痕迹……",
    "正在读取近期快捷方式……",
    "正在关联 USB 证据……",
];

/// 合并各采集器已经取得的证据和原始状态；失败状态不会清空任何来源的部分结果。
pub fn assemble_evidence(
    parts: Vec<(SourceStatus, Vec<UsbEvidenceRecord>)>,
) -> (UsbDeepReport, Vec<SourceStatus>) {
    let mut evidence = Vec::new();
    let mut sources = Vec::with_capacity(parts.len());
    for (status, mut records) in parts {
        sources.push(status);
        evidence.append(&mut records);
    }
    let mut deep = correlate_evidence(evidence);
    classify::enrich_profiles(&mut deep.profiles, &deep.evidence);
    (deep, sources)
}

/// 顺序执行只读 USB 采集器；每个阶段独立保留状态和已经取得的证据。
pub fn collect_usb_report(
    include_all_users: bool,
    mut progress: impl FnMut(&'static str),
) -> UsbScanReport {
    let mut parts = Vec::new();

    progress(USB_SCAN_STAGES[0]);
    let current_report = current::collect_current_usb_evidence();
    let current_source = current_report.source.clone();
    parts.push((current_report.source, current_report.evidence));

    progress(USB_SCAN_STAGES[1]);
    let registry_report = registry::collect_registry_evidence();
    let mut devices = registry_report.devices;
    append_collector(
        &mut parts,
        "USB 注册表",
        registry_report.sources,
        registry_report.evidence,
    );

    progress(USB_SCAN_STAGES[2]);
    let setupapi_report = setupapi::collect_setupapi_evidence();
    let setupapi_times = setupapi_install_times(&setupapi_report.evidence);
    append_collector(
        &mut parts,
        "SetupAPI 设备安装日志",
        setupapi_report.sources,
        setupapi_report.evidence,
    );

    progress(USB_SCAN_STAGES[3]);
    let event_report = eventlog::collect_usb_event_evidence();
    let event_times = event_install_times(&event_report.evidence);
    append_collector(
        &mut parts,
        "USB 事件日志",
        event_report.sources,
        event_report.evidence,
    );

    progress(USB_SCAN_STAGES[4]);
    match mounted::get_mounted_devices() {
        Ok(report) => {
            let status = report.source_status();
            let evidence = report
                .records
                .iter()
                .filter_map(mounted::mounted_record_to_evidence)
                .collect();
            parts.push((status, evidence));
        }
        Err(error) => parts.push((
            SourceStatus::from_io_error(r"MountedDevices（HKLM\SYSTEM\MountedDevices）", &error),
            Vec::new(),
        )),
    }
    let user_report = user_artifacts::collect_user_mount_evidence(include_all_users);
    append_collector(
        &mut parts,
        "用户 MountPoints2",
        user_report.sources,
        user_report.evidence,
    );

    progress(USB_SCAN_STAGES[5]);
    let (current, discovered, profile_errors) =
        user_artifacts::profiles_for_shell_scan(include_all_users);
    let mut shell_report =
        shell_links::collect_recent_shell_evidence(include_all_users, current, discovered);
    shell_report.sources.extend(
        profile_errors
            .into_iter()
            .map(|error| SourceStatus::from_io_error("近期快捷方式用户资料列表", &error)),
    );
    append_collector(
        &mut parts,
        "近期快捷方式",
        shell_report.sources,
        shell_report.evidence,
    );

    // WMI 只为旧版设备页提供当前盘符，不生成历史证据。
    let current_removable_drives = match wmi_query::get_removable_drives() {
        Ok(drives) => {
            parts.push((
                status_from_count("WMI 当前可移动盘", drives.len()),
                Vec::new(),
            ));
            drives
        }
        Err(error) => {
            parts.push((
                SourceStatus::from_io_error("WMI 当前可移动盘", &error),
                Vec::new(),
            ));
            Vec::new()
        }
    };

    progress(USB_SCAN_STAGES[6]);
    let (mut deep, sources) = assemble_evidence(parts);
    current::project_profile_states(&mut deep, &current_source);
    crate::apply_install_times(&mut devices, &setupapi_times, "SetupAPI 设备安装日志");
    crate::apply_install_times(&mut devices, &event_times, "USB 事件日志");

    UsbScanReport {
        scanned_at: Local::now(),
        devices: crate::normalize_devices(devices),
        current_removable_drives,
        deep,
        sources,
    }
}

/// 把多状态采集器适配到单一组装边界；证据只挂在第一个状态上，后续状态仍按原序保留。
fn append_collector(
    parts: &mut Vec<(SourceStatus, Vec<UsbEvidenceRecord>)>,
    fallback_name: &'static str,
    sources: Vec<SourceStatus>,
    evidence: Vec<UsbEvidenceRecord>,
) {
    let mut sources = sources.into_iter();
    let Some(first) = sources.next() else {
        parts.push((status_from_count(fallback_name, evidence.len()), evidence));
        return;
    };
    parts.push((first, evidence));
    parts.extend(sources.map(|status| (status, Vec::new())));
}

fn status_from_count(name: &'static str, count: usize) -> SourceStatus {
    SourceStatus::new(
        name,
        if count == 0 {
            SourceState::Empty
        } else {
            SourceState::Available
        },
    )
}

/// 从已经读取的 SetupAPI 证据恢复旧设备页使用的安装时间键，不再次打开日志文件。
pub fn setupapi_install_times(evidence: &[UsbEvidenceRecord]) -> HashMap<String, DateTime<Utc>> {
    let mut timestamps: HashMap<String, DateTime<Utc>> = HashMap::new();
    for record in evidence {
        if record.source_name != "SetupAPI 设备安装日志" {
            continue;
        }
        if let (Some(instance), Some(time)) = (record.device_instance.as_deref(), record.time) {
            let normalized = instance.to_ascii_uppercase();
            let key = normalized
                .strip_prefix(r"USB\")
                .unwrap_or(&normalized)
                .to_string();
            timestamps
                .entry(key)
                .and_modify(|existing| *existing = (*existing).max(time))
                .or_insert(time);
        }
    }
    timestamps
}

/// 从同一次事件日志扫描恢复旧页安装时间语义：2003 优先于 400。
fn event_install_times(evidence: &[UsbEvidenceRecord]) -> HashMap<String, DateTime<Utc>> {
    let mut driver: HashMap<String, DateTime<Utc>> = HashMap::new();
    let mut configuration: HashMap<String, DateTime<Utc>> = HashMap::new();
    for record in evidence {
        let event_id = record
            .raw_fields
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("EventID"))
            .map(|(_, value)| value.trim());
        let target = if record
            .source_locator
            .eq_ignore_ascii_case("Microsoft-Windows-DriverFrameworks-UserMode/Operational")
            && event_id == Some("2003")
        {
            &mut driver
        } else if record
            .source_locator
            .eq_ignore_ascii_case("Microsoft-Windows-Kernel-PnP/Configuration")
            && event_id == Some("400")
        {
            &mut configuration
        } else {
            continue;
        };
        let key = if let Some(instance) = record.device_instance.as_deref() {
            instance
                .trim()
                .to_ascii_uppercase()
                .strip_prefix(r"USB\")
                .map(str::to_string)
        } else {
            record.storage_id.as_ref().map(|_| "USBSTOR".to_string())
        };
        if let (Some(key), Some(time)) = (key, record.time) {
            target
                .entry(key)
                .and_modify(|existing| *existing = (*existing).max(time))
                .or_insert(time);
        }
    }
    configuration.extend(driver);
    configuration
}
