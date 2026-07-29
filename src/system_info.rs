use std::io;

use chrono::{DateTime, FixedOffset, Local};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use wmi::{WMIConnection, WMIDateTime};

use crate::app::{SourceState, SourceStatus};
use crate::wmi_query;

/// 一项可直接显示或写入报告的系统信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemInfoItem {
    pub group: &'static str,
    pub name: String,
    pub value: String,
}

impl SystemInfoItem {
    pub fn new(group: &'static str, name: impl Into<String>, value: Option<String>) -> Self {
        Self {
            group,
            name: name.into(),
            value: normalize_value(value),
        }
    }
}

/// 一次只读系统信息采集结果；单类 WMI 查询失败不会丢弃其他类别。
#[derive(Debug, Clone, Default)]
pub struct SystemInfoReport {
    pub items: Vec<SystemInfoItem>,
    pub sources: Vec<SourceStatus>,
    pub timeline: SystemTimeline,
}

/// 操作系统安装、启动和本次扫描时间；缺失值保持为空，避免推测。
#[derive(Debug, Clone, Default)]
pub struct SystemTimeline {
    pub install_time: Option<DateTime<FixedOffset>>,
    pub last_boot_time: Option<DateTime<FixedOffset>>,
    pub scanned_at: Option<DateTime<Local>>,
    pub uptime_seconds: Option<i64>,
}

/// 用同一次扫描时间计算系统运行时长，未来启动时间不会生成负数结果。
pub fn build_system_timeline(
    install_time: Option<DateTime<FixedOffset>>,
    last_boot_time: Option<DateTime<FixedOffset>>,
    scanned_at: DateTime<Local>,
) -> SystemTimeline {
    let uptime_seconds = last_boot_time
        .map(|time| scanned_at.fixed_offset() - time)
        .filter(|duration| *duration >= chrono::Duration::zero())
        .map(|duration| duration.num_seconds());
    SystemTimeline {
        install_time,
        last_boot_time,
        scanned_at: Some(scanned_at),
        uptime_seconds,
    }
}

/// 将运行秒数压缩为适合界面和报告的中文时长。
pub fn format_uptime(seconds: Option<i64>) -> String {
    let Some(seconds) = seconds.filter(|value| *value >= 0) else {
        return "无法确认".to_string();
    };
    let days = seconds / 86_400;
    let hours = seconds % 86_400 / 3_600;
    let minutes = seconds % 3_600 / 60;
    match (days, hours, minutes) {
        (0, 0, minutes) => format!("{minutes}分钟"),
        (0, hours, minutes) => format!("{hours}小时{minutes}分钟"),
        (days, hours, minutes) => format!("{days}天{hours}小时{minutes}分钟"),
    }
}

/// 去除 WMI 字符串两侧填充；空值保持“未提供”，不推测硬件身份。
pub fn normalize_value(value: Option<String>) -> String {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "未提供".to_string())
}

/// 将容量统一按二进制 GB 显示，便于物理内存和硬盘对照。
pub fn format_bytes(value: Option<u64>) -> String {
    value
        .map(|bytes| format!("{:.2} GB", bytes as f64 / 1024_f64.powi(3)))
        .unwrap_or_else(|| "未提供".to_string())
}

/// 通过 Windows 7 已提供的 WMI 类读取系统和硬件清单。
pub fn collect_system_info() -> SystemInfoReport {
    let scanned_at = Local::now();
    match wmi_query::with_connection(|connection| {
        Ok(collect_system_info_with_connection(connection, scanned_at))
    }) {
        Ok(report) => report,
        Err(error) => SystemInfoReport {
            items: Vec::new(),
            sources: vec![SourceStatus::from_io_error("WMI 系统与硬件信息", &error)],
            timeline: SystemTimeline::default(),
        },
    }
}

/// 复用一条 WMI 连接完成全部硬件查询，避免每个类别重复初始化 COM。
fn collect_system_info_with_connection(
    connection: &WMIConnection,
    scanned_at: DateTime<Local>,
) -> SystemInfoReport {
    let mut report = SystemInfoReport::default();
    let mut timeline = SystemTimeline::default();
    query_into::<OperatingSystem>(
        connection,
        "WMI 操作系统",
        "SELECT Caption, Version, BuildNumber, OSArchitecture, InstallDate, LastBootUpTime FROM Win32_OperatingSystem",
        &mut report,
        |rows, items| {
            for (index, row) in rows.into_iter().enumerate() {
                if index == 0 {
                    timeline = build_system_timeline(
                        row.install_date.map(|value| value.0),
                        row.last_boot_up_time.map(|value| value.0),
                        scanned_at,
                    );
                }
                push(items, "操作系统", "名称", row.caption);
                push(items, "操作系统", "版本", row.version);
                push(items, "操作系统", "内部版本", row.build_number);
                push(items, "操作系统", "架构", row.os_architecture);
            }
        },
    );
    report.timeline = timeline;
    query_into::<ComputerSystem>(
        connection,
        "WMI 计算机系统",
        "SELECT Name, Manufacturer, Model, TotalPhysicalMemory FROM Win32_ComputerSystem",
        &mut report,
        |rows, items| {
            for row in rows {
                push(items, "计算机", "计算机名", row.name);
                push(items, "计算机", "制造商", row.manufacturer);
                push(items, "计算机", "型号", row.model);
                push(
                    items,
                    "计算机",
                    "物理内存总量",
                    Some(format_bytes(row.total_physical_memory)),
                );
            }
        },
    );
    query_into::<Bios>(
        connection,
        "WMI BIOS",
        "SELECT Manufacturer, SMBIOSBIOSVersion, SerialNumber FROM Win32_BIOS",
        &mut report,
        |rows, items| {
            for row in rows {
                push(items, "BIOS", "制造商", row.manufacturer);
                push(items, "BIOS", "版本", row.smbios_bios_version);
                push(items, "BIOS", "序列号", row.serial_number);
            }
        },
    );
    query_into::<BaseBoard>(
        connection,
        "WMI 主板",
        "SELECT Manufacturer, Product, SerialNumber FROM Win32_BaseBoard",
        &mut report,
        |rows, items| {
            for row in rows {
                push(items, "主板", "制造商", row.manufacturer);
                push(items, "主板", "型号", row.product);
                push(items, "主板", "序列号", row.serial_number);
            }
        },
    );
    query_into::<Processor>(
        connection,
        "WMI 处理器",
        "SELECT Name, ProcessorId, NumberOfCores, NumberOfLogicalProcessors FROM Win32_Processor",
        &mut report,
        |mut rows, items| {
            rows.sort_by(|left, right| left.name.cmp(&right.name));
            for (index, row) in rows.into_iter().enumerate() {
                let prefix = format!("处理器 {}", index + 1);
                push(items, "处理器", format!("{prefix} 名称"), row.name);
                push(items, "处理器", format!("{prefix} ID"), row.processor_id);
                push(
                    items,
                    "处理器",
                    format!("{prefix} 核心数"),
                    row.number_of_cores.map(|value| value.to_string()),
                );
                push(
                    items,
                    "处理器",
                    format!("{prefix} 逻辑处理器数"),
                    row.number_of_logical_processors
                        .map(|value| value.to_string()),
                );
            }
        },
    );
    query_into::<PhysicalMemory>(
        connection,
        "WMI 物理内存",
        "SELECT Manufacturer, SerialNumber, Capacity, Speed FROM Win32_PhysicalMemory",
        &mut report,
        |mut rows, items| {
            rows.sort_by(|left, right| left.serial_number.cmp(&right.serial_number));
            for (index, row) in rows.into_iter().enumerate() {
                let prefix = format!("内存 {}", index + 1);
                push(
                    items,
                    "物理内存",
                    format!("{prefix} 制造商"),
                    row.manufacturer,
                );
                push(
                    items,
                    "物理内存",
                    format!("{prefix} 序列号"),
                    row.serial_number,
                );
                push(
                    items,
                    "物理内存",
                    format!("{prefix} 容量"),
                    Some(format_bytes(row.capacity)),
                );
                push(
                    items,
                    "物理内存",
                    format!("{prefix} 速度"),
                    row.speed.map(|value| format!("{value} MHz")),
                );
            }
        },
    );
    query_into::<DiskDrive>(
        connection,
        "WMI 物理硬盘",
        "SELECT Model, SerialNumber, InterfaceType, MediaType, Size FROM Win32_DiskDrive",
        &mut report,
        |mut rows, items| {
            rows.sort_by(|left, right| left.model.cmp(&right.model));
            for (index, row) in rows.into_iter().enumerate() {
                let prefix = format!("硬盘 {}", index + 1);
                push(items, "硬盘", format!("{prefix} 型号"), row.model);
                push(items, "硬盘", format!("{prefix} 序列号"), row.serial_number);
                push(items, "硬盘", format!("{prefix} 接口"), row.interface_type);
                push(items, "硬盘", format!("{prefix} 介质类型"), row.media_type);
                push(
                    items,
                    "硬盘",
                    format!("{prefix} 容量"),
                    Some(format_bytes(row.size)),
                );
            }
        },
    );
    query_into::<NetworkAdapter>(
        connection,
        "WMI 物理网卡",
        "SELECT Name, NetConnectionID, MACAddress, AdapterType FROM Win32_NetworkAdapter WHERE PhysicalAdapter = TRUE AND MACAddress IS NOT NULL",
        &mut report,
        |mut rows, items| {
            rows.sort_by(|left, right| left.name.cmp(&right.name));
            for (index, row) in rows.into_iter().enumerate() {
                let prefix = format!("网卡 {}", index + 1);
                push(items, "网卡", format!("{prefix} 名称"), row.name);
                push(
                    items,
                    "网卡",
                    format!("{prefix} 连接名称"),
                    row.net_connection_id,
                );
                push(items, "网卡", format!("{prefix} 物理地址"), row.mac_address);
                push(items, "网卡", format!("{prefix} 类型"), row.adapter_type);
            }
        },
    );
    report
}

fn push(
    items: &mut Vec<SystemInfoItem>,
    group: &'static str,
    name: impl Into<String>,
    value: Option<String>,
) {
    items.push(SystemInfoItem::new(group, name, value));
}

/// 每类查询单独记录状态，使报告能说明某项缺失究竟是空结果还是读取失败。
fn query_into<T>(
    connection: &WMIConnection,
    source: &'static str,
    query: &str,
    report: &mut SystemInfoReport,
    project: impl FnOnce(Vec<T>, &mut Vec<SystemInfoItem>),
) where
    T: DeserializeOwned,
{
    match connection.raw_query::<T>(query) {
        Ok(rows) => {
            let state = if rows.is_empty() {
                SourceState::Empty
            } else {
                SourceState::Available
            };
            report.sources.push(SourceStatus::new(source, state));
            project(rows, &mut report.items);
        }
        Err(error) => {
            report.sources.push(SourceStatus::from_io_error(
                source,
                &io::Error::other(error),
            ));
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct OperatingSystem {
    caption: Option<String>,
    version: Option<String>,
    build_number: Option<String>,
    #[serde(rename = "OSArchitecture")]
    os_architecture: Option<String>,
    install_date: Option<WMIDateTime>,
    last_boot_up_time: Option<WMIDateTime>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ComputerSystem {
    name: Option<String>,
    manufacturer: Option<String>,
    model: Option<String>,
    total_physical_memory: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Bios {
    manufacturer: Option<String>,
    #[serde(rename = "SMBIOSBIOSVersion")]
    smbios_bios_version: Option<String>,
    serial_number: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct BaseBoard {
    manufacturer: Option<String>,
    product: Option<String>,
    serial_number: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Processor {
    name: Option<String>,
    processor_id: Option<String>,
    number_of_cores: Option<u32>,
    number_of_logical_processors: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PhysicalMemory {
    manufacturer: Option<String>,
    serial_number: Option<String>,
    capacity: Option<u64>,
    speed: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DiskDrive {
    model: Option<String>,
    serial_number: Option<String>,
    interface_type: Option<String>,
    media_type: Option<String>,
    size: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NetworkAdapter {
    name: Option<String>,
    #[serde(rename = "NetConnectionID")]
    net_connection_id: Option<String>,
    #[serde(rename = "MACAddress")]
    mac_address: Option<String>,
    adapter_type: Option<String>,
}
