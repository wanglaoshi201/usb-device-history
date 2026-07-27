//! 本机历史记录查看器的数据采集库。
//!
//! GUI 和测试通过这里复用同一套只读解析逻辑，避免界面层重复解析 Windows 数据源。

pub mod app;
pub mod bluetooth;
pub mod browser;
pub mod device;
pub mod eventlog;
pub mod filter;
pub mod mobile;
pub mod mounted;
pub mod network;
pub mod pdf;
pub mod presentation;
pub mod registry;
pub mod report;
pub mod setupapi;
pub mod system_info;
pub mod ui;
pub mod usb;
pub mod vendors;
pub mod windows_update;
pub mod wmi_query;

use std::collections::HashMap;

use app::UsbScanReport;
use bluetooth::BluetoothScanReport;
use browser::BrowserScanReport;
use chrono::{DateTime, Local, Utc};
use device::UsbDevice;
use mobile::MobileScanReport;
use network::NetworkScanReport;
use system_info::SystemInfoReport;
use windows::Win32::UI::WindowsAndMessaging::WM_APP;
use windows_update::WindowsUpdateReport;

/// 后台扫描完成并可读取最终报告。
pub const WM_SCAN_COMPLETE: u32 = WM_APP + 1;
/// 后台扫描产生一条阶段进度。
pub const WM_SCAN_PROGRESS: u32 = WM_APP + 2;
/// 后台 PDF 导出完成，可读取导出结果。
pub const WM_EXPORT_COMPLETE: u32 = WM_APP + 3;

/// 一次完整扫描的结果；各采集器相互独立，失败只影响对应页面。
#[derive(Debug, Clone)]
pub struct ScanReport {
    pub scanned_at: DateTime<Local>,
    pub system: SystemInfoReport,
    pub updates: WindowsUpdateReport,
    pub usb: UsbScanReport,
    pub mobile: MobileScanReport,
    pub bluetooth: BluetoothScanReport,
    pub network: NetworkScanReport,
    pub browser: BrowserScanReport,
}

/// 顺序读取本机已有记录，避免为首版引入线程池和额外同步状态。
pub fn collect_scan_report() -> ScanReport {
    collect_scan_report_with_options(false, |_| {})
}

/// 按调用方确认的用户范围扫描，并把 USB 阶段进度交给界面或测试。
pub fn collect_scan_report_with_options(
    include_all_users: bool,
    progress: impl FnMut(&'static str),
) -> ScanReport {
    let system = system_info::collect_system_info();
    let updates = windows_update::collect_windows_updates();
    let usb = usb::collect_usb_report(include_all_users, progress);
    let mobile = mobile::build_mobile_report(&usb.deep);
    let bluetooth = bluetooth::collect_bluetooth_report();
    let network = network::collect_network_report();
    let browser = browser::collect_browser_report();
    ScanReport {
        scanned_at: Local::now(),
        system,
        updates,
        usb,
        mobile,
        bluetooth,
        network,
        browser,
    }
}

/// 保留旧的零参数 USB 入口；默认只扫描当前用户。
pub fn collect_usb_report() -> UsbScanReport {
    usb::collect_usb_report(false, |_| {})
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
