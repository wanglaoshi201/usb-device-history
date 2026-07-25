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
    pub usb: UsbScanReport,
    pub network: NetworkScanReport,
    pub browser: BrowserScanReport,
}

/// 顺序读取本机已有记录，避免为首版引入线程池和额外同步状态。
pub fn collect_scan_report() -> ScanReport {
    ScanReport {
        usb: collect_usb_report(),
        network: network::collect_network_report(),
        browser: browser::collect_browser_report(),
    }
}

/// 读取并合并当前机器上的 USB 历史数据。
///
/// 每个数据源独立记录状态；单个来源失败不会丢弃其他来源已经取得的数据。
pub fn collect_usb_report() -> UsbScanReport {
    let mut sources = Vec::new();
    let mut devices = registry::collect_devices();
    sources.push(status_from_count("USB 注册表", devices.len()));

    match setupapi::parse_setupapi_log() {
        Ok(timestamps) => {
            apply_install_times(&mut devices, &timestamps, "setupapi.dev.log");
            sources.push(status_from_count("setupapi.dev.log", timestamps.len()));
        }
        Err(error) => sources.push(SourceStatus::from_io_error("setupapi.dev.log", &error)),
    }

    match eventlog::get_install_timestamps() {
        Ok(timestamps) => {
            apply_install_times(&mut devices, &timestamps, "USB 事件日志");
            sources.push(status_from_count("USB 事件日志", timestamps.len()));
        }
        Err(error) => sources.push(SourceStatus::from_io_error("USB 事件日志", &error)),
    }

    match mounted::get_mounted_devices() {
        Ok(mounted) => sources.push(status_from_count("MountedDevices", mounted.len())),
        Err(error) => sources.push(SourceStatus::from_io_error("MountedDevices", &error)),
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

fn apply_install_times(
    devices: &mut [UsbDevice],
    timestamps: &HashMap<String, DateTime<Utc>>,
    source: &'static str,
) {
    for device in devices {
        if device.install_time.is_some() {
            continue;
        }
        if let (Some(vid), Some(pid)) = (&device.vid, &device.pid) {
            let key = format!("VID_{vid}&PID_{pid}");
            if let Some(timestamp) = timestamps.get(&key).copied() {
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
            if !serials_match(
                &result[index].serial_number,
                &result[candidate].serial_number,
            ) {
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
    if left.len() >= MIN_PREFIX_LEN && right.len() >= MIN_PREFIX_LEN {
        left.starts_with(right) || right.starts_with(left)
    } else {
        left == right
    }
}

fn name_quality(device: &UsbDevice) -> usize {
    let name = device.display_name();
    if name.contains("Mass Storage") || (name.contains("USB Device") && name.len() < 20) {
        1
    } else {
        name.len()
    }
}
