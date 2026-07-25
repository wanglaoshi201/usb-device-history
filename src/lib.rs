//! 本机历史记录查看器的数据采集库。
//!
//! GUI 和测试通过这里复用同一套只读解析逻辑，避免界面层重复解析 Windows 数据源。

pub mod app;
pub mod browser;
pub mod device;
pub mod eventlog;
pub mod filter;
pub mod mounted;
pub mod network;
pub mod presentation;
pub mod registry;
pub mod setupapi;
pub mod ui;
pub mod usb;
pub mod vendors;
pub mod wmi_query;

use std::collections::HashMap;

use app::{SourceState, SourceStatus, UsbScanReport};
use browser::BrowserScanReport;
use chrono::{DateTime, Local, Utc};
use device::UsbDevice;
use network::NetworkScanReport;

/// 一次完整扫描的结果；各采集器相互独立，失败只影响对应页面。
#[derive(Debug, Clone)]
pub struct ScanReport {
    pub scanned_at: DateTime<Local>,
    pub usb: UsbScanReport,
    pub network: NetworkScanReport,
    pub browser: BrowserScanReport,
}

/// 顺序读取本机已有记录，避免为首版引入线程池和额外同步状态。
pub fn collect_scan_report() -> ScanReport {
    let usb = collect_usb_report();
    let network = network::collect_network_report();
    let browser = browser::collect_browser_report();
    ScanReport {
        scanned_at: Local::now(),
        usb,
        network,
        browser,
    }
}

/// 读取并合并当前机器上的 USB 历史数据。
///
/// 每个数据源独立记录状态；单个来源失败不会丢弃其他来源已经取得的数据。
pub fn collect_usb_report() -> UsbScanReport {
    let mut sources = Vec::new();
    let mut devices = Vec::new();
    append_registry_report(
        registry::collect_registry_evidence(),
        &mut devices,
        &mut sources,
    );

    match setupapi::parse_setupapi_log() {
        Ok(timestamps) => {
            apply_install_times(&mut devices, &timestamps, "setupapi.dev.log");
            sources.push(status_from_count(
                r"C:\Windows\INF\setupapi.dev.log",
                timestamps.len(),
            ));
        }
        Err(error) => sources.push(SourceStatus::from_io_error(
            r"C:\Windows\INF\setupapi.dev.log",
            &error,
        )),
    }

    match eventlog::get_install_timestamps() {
        Ok(report) => {
            apply_install_times(&mut devices, &report.timestamps, "USB 事件日志");
            sources.push(if report.truncated {
                SourceStatus {
                    name: "USB 事件日志（DriverFrameworks-UserMode、System/Kernel-PnP）",
                    state: SourceState::Failed,
                    detail: Some(
                        "每个通道最多读取最新 5000 条候选事件，本次结果已达到上限".to_string(),
                    ),
                }
            } else {
                status_from_count(
                    "USB 事件日志（DriverFrameworks-UserMode、System/Kernel-PnP）",
                    report.timestamps.len(),
                )
            });
        }
        Err(error) => sources.push(SourceStatus::from_io_error(
            "USB 事件日志（DriverFrameworks-UserMode、System/Kernel-PnP）",
            &error,
        )),
    }

    match mounted::get_mounted_devices() {
        Ok(mounted) => sources.push(mounted.source_status()),
        Err(error) => sources.push(SourceStatus::from_io_error(
            r"MountedDevices（HKLM\SYSTEM\MountedDevices）",
            &error,
        )),
    }

    let current_removable_drives = match wmi_query::get_removable_drives() {
        Ok(drives) => {
            sources.push(status_from_count("WMI 当前可移动盘", drives.len()));
            drives
        }
        Err(error) => {
            sources.push(SourceStatus::from_io_error("WMI 当前可移动盘", &error));
            Vec::new()
        }
    };

    UsbScanReport {
        scanned_at: Local::now(),
        devices: normalize_devices(devices),
        current_removable_drives,
        sources,
    }
}

fn append_registry_report(
    report: registry::RegistryEvidenceReport,
    devices: &mut Vec<UsbDevice>,
    sources: &mut Vec<SourceStatus>,
) {
    devices.extend(report.devices);
    sources.extend(report.sources);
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

/// 只在设备实例可精确匹配，或 VID/PID 在本次设备列表中唯一时归入安装时间。
///
/// 同型号多只设备不能共享仅含 VID/PID 的时间，否则会把一只设备的事件误归给另一只。
pub fn apply_install_times(
    devices: &mut [UsbDevice],
    timestamps: &HashMap<String, DateTime<Utc>>,
    source: &'static str,
) {
    let mut vid_pid_counts = HashMap::new();
    for device in devices.iter() {
        if let (Some(vid), Some(pid)) = (&device.vid, &device.pid) {
            *vid_pid_counts
                .entry(format!("VID_{vid}&PID_{pid}"))
                .or_insert(0usize) += 1;
        }
    }

    for device in devices {
        if device.install_time.is_some() {
            continue;
        }
        if let (Some(vid), Some(pid)) = (&device.vid, &device.pid) {
            let vid_pid = format!("VID_{vid}&PID_{pid}");
            let exact_key = format!(
                r"{vid_pid}\{}",
                device.serial_number.trim().to_ascii_uppercase()
            );
            let timestamp = timestamps.get(&exact_key).copied().or_else(|| {
                (vid_pid_counts.get(&vid_pid) == Some(&1))
                    .then(|| timestamps.get(&vid_pid).copied())
                    .flatten()
            });
            if let Some(timestamp) = timestamp {
                device.install_time = Some(timestamp);
                device.install_time_source = Some(source);
            }
        }
    }
}

/// 过滤 Windows 内部接口，并合并 USB 与 USBSTOR 注册表中的同一物理设备。
pub fn normalize_devices(devices: Vec<UsbDevice>) -> Vec<UsbDevice> {
    let mut result: Vec<UsbDevice> = devices
        .into_iter()
        .filter(|device| {
            !device.vendor_product.contains("ROOT_HUB")
                && !device.vendor_product.contains("VID_0000")
                && !device.vendor_product.contains("&MI_")
                && !device.vendor_product.contains("&LAMPARRAY")
        })
        .collect();

    let mut index = 0;
    while index < result.len() {
        let mut candidate = index + 1;
        while candidate < result.len() {
            if !same_physical_device(&result[index], &result[candidate]) {
                candidate += 1;
                continue;
            }

            let (keep, remove) = if result[index].vid.is_some() {
                (index, candidate)
            } else {
                (candidate, index)
            };

            if name_quality(&result[remove]) > name_quality(&result[keep]) {
                result[keep].friendly_name = result[remove].friendly_name.clone();
                result[keep].device_desc = result[remove].device_desc.clone();
            }
            if result[remove].serial_number.len() > result[keep].serial_number.len() {
                result[keep].serial_number = result[remove].serial_number.clone();
            }

            result.remove(remove);
            // candidate 保持不变：删除后下一条记录会移动到该位置，需要继续比较。
        }
        index += 1;
    }

    result
}

fn serials_match(left: &str, right: &str) -> bool {
    const MIN_PREFIX_LEN: usize = 20;
    if left.trim().is_empty() || right.trim().is_empty() {
        return false;
    }
    if left.len() >= MIN_PREFIX_LEN && right.len() >= MIN_PREFIX_LEN {
        left.starts_with(right) || right.starts_with(left)
    } else {
        left == right
    }
}

fn same_physical_device(left: &UsbDevice, right: &UsbDevice) -> bool {
    let identifiers_compatible = match (&left.vid, &left.pid, &right.vid, &right.pid) {
        (Some(left_vid), Some(left_pid), Some(right_vid), Some(right_pid)) => {
            left_vid.eq_ignore_ascii_case(right_vid) && left_pid.eq_ignore_ascii_case(right_pid)
        }
        _ => true,
    };
    identifiers_compatible && serials_match(&left.serial_number, &right.serial_number)
}

fn name_quality(device: &UsbDevice) -> usize {
    let name = device.display_name();
    if name.contains("Mass Storage") || (name.contains("USB Device") && name.len() < 20) {
        1
    } else {
        name.len()
    }
}

#[cfg(test)]
mod tests {
    use super::append_registry_report;
    use crate::app::{SourceState, SourceStatus};
    use crate::device::UsbDevice;
    use crate::registry::RegistryEvidenceReport;

    #[test]
    fn registry_report_merge_preserves_partial_source_state() {
        let report = RegistryEvidenceReport {
            devices: vec![UsbDevice::from_parts_for_evidence(
                "VID_0781&PID_5591".to_string(),
                "SERIAL-A".to_string(),
                None,
            )],
            evidence: Vec::new(),
            sources: vec![SourceStatus {
                name: "USB 注册表设备",
                state: SourceState::AccessDenied,
                detail: Some("已保留 1 条，部分节点失败".to_string()),
            }],
        };
        let mut devices = Vec::new();
        let mut sources = Vec::new();

        append_registry_report(report, &mut devices, &mut sources);

        assert_eq!(devices.len(), 1);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].state, SourceState::AccessDenied);
    }
}
