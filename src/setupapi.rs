use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};

use crate::app::{SourceState, SourceStatus};
use crate::usb::model::{EvidenceAction, UsbEvidenceRecord};
use crate::vendors::parse_vid_pid;

const SOURCE_NAME: &str = "SetupAPI 设备安装日志";
const MAIN_LOG_NAME: &str = "setupapi.dev.log";
const MAX_EVIDENCE_RECORDS: usize = 100_000;

/// SetupAPI 证据及每个实际日志文件的读取状态。
#[derive(Debug, Clone)]
pub struct SetupApiEvidenceReport {
    pub evidence: Vec<UsbEvidenceRecord>,
    pub sources: Vec<SourceStatus>,
}

/// Parse setupapi.dev.log for USB device installation timestamps.
pub fn parse_setupapi_log() -> io::Result<HashMap<String, DateTime<Utc>>> {
    let log_path = r"C:\Windows\INF\setupapi.dev.log";
    let file = File::open(log_path)?;
    parse_setupapi_reader(BufReader::new(file))
}

/// 从系统 INF 目录读取主日志及已经存在的轮转日志。
pub fn collect_setupapi_evidence() -> SetupApiEvidenceReport {
    let system_root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    collect_setupapi_evidence_from_dir(&PathBuf::from(system_root).join("INF"))
}

/// 从指定 INF 目录读取 SetupAPI 证据，供生产入口和临时目录测试共用。
pub fn collect_setupapi_evidence_from_dir(directory: &Path) -> SetupApiEvidenceReport {
    collect_setupapi_evidence_from_dir_with_limit(directory, MAX_EVIDENCE_RECORDS)
}

fn collect_setupapi_evidence_from_dir_with_limit(
    directory: &Path,
    limit: usize,
) -> SetupApiEvidenceReport {
    let mut evidence = Vec::new();
    let mut sources = Vec::new();

    for path in discover_setupapi_paths(directory) {
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(error) => {
                sources.push(status_from_path_error(&path, &error));
                continue;
            }
        };
        let source_locator = path.to_string_lossy().into_owned();
        let remaining = limit.saturating_sub(evidence.len());
        match parse_setupapi_evidence_reader_limited(
            BufReader::new(file),
            &source_locator,
            remaining,
        ) {
            Ok((mut records, truncated)) => {
                let file_count = records.len();
                evidence.append(&mut records);
                if truncated {
                    sources.push(SourceStatus {
                        name: SOURCE_NAME,
                        state: SourceState::Truncated,
                        detail: Some(format!(
                            "{}：本文件保留 {} 条，累计保留 {} 条，达到 {} 条读取上限",
                            path.display(),
                            file_count,
                            evidence.len(),
                            limit
                        )),
                    });
                    // 达到全局上限后立即停止；不能再打开后续轮转文件，也不能多读一条再截断。
                    break;
                }
                sources.push(SourceStatus {
                    name: SOURCE_NAME,
                    state: if file_count == 0 {
                        SourceState::Empty
                    } else {
                        SourceState::Available
                    },
                    detail: Some(format!("{}：读取 {} 条", path.display(), file_count)),
                });
            }
            Err(error) => sources.push(status_from_path_error(&path, &error)),
        }
    }

    SetupApiEvidenceReport { evidence, sources }
}

/// 返回主日志和普通轮转文件；缺少主日志仍保留其标准路径，以产生明确的 Unavailable 状态。
fn discover_setupapi_paths(directory: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(entries) = fs::read_dir(directory) {
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|file_type| file_type.is_file()) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let normalized = name.to_ascii_lowercase();
            if normalized == MAIN_LOG_NAME || normalized.starts_with("setupapi.dev.log.") {
                paths.push(entry.path());
            }
        }
    }

    if !paths.iter().any(|path| {
        path.file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(MAIN_LOG_NAME))
    }) {
        paths.push(directory.join(MAIN_LOG_NAME));
    }

    paths.sort_by(|left, right| {
        let left = left.to_string_lossy();
        let right = right.to_string_lossy();
        left.to_ascii_lowercase()
            .cmp(&right.to_ascii_lowercase())
            .then_with(|| left.cmp(&right))
    });
    paths
}

fn status_from_path_error(path: &Path, error: &io::Error) -> SourceStatus {
    let mut status = SourceStatus::from_io_error(SOURCE_NAME, error);
    status.detail = Some(format!("{}：{}", path.display(), error));
    status
}

/// 逐段解析 SetupAPI 安装证据，保留同一设备实例的每次安装记录。
pub fn parse_setupapi_evidence_reader(
    reader: impl BufRead,
    source_path: &str,
) -> io::Result<Vec<UsbEvidenceRecord>> {
    parse_setupapi_evidence_reader_limited(reader, source_path, usize::MAX)
        .map(|(evidence, _)| evidence)
}

fn parse_setupapi_evidence_reader_limited(
    mut reader: impl BufRead,
    source_path: &str,
    limit: usize,
) -> io::Result<(Vec<UsbEvidenceRecord>, bool)> {
    let mut evidence = Vec::new();
    let mut current_device = None;
    let mut line = String::new();

    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Ok((evidence, false));
        }
        let line = line.trim();
        let normalized = line.to_ascii_uppercase();

        if normalized.starts_with(">>>") && line.contains('[') && line.contains(']') {
            // 任意新的方括号 section 都先终止旧设备上下文，防止后续普通段的时间串到前一个 USB。
            current_device = None;
            if normalized.contains("DEVICE INSTALL") {
                current_device = extract_device_instance(line);
            }
            continue;
        }

        let Some(original_time) = extract_section_start_time(line) else {
            continue;
        };
        let Some(device_instance) = current_device.take() else {
            continue;
        };
        let Some(time) = parse_local_timestamp(&original_time) else {
            continue;
        };
        let Some((serial, is_usbstor)) = split_instance_identity(&device_instance) else {
            continue;
        };

        let (vid, pid) = parse_vid_pid(&device_instance);
        let mut record = UsbEvidenceRecord::new(
            EvidenceAction::Installed,
            Some(time),
            SOURCE_NAME,
            source_path,
        )
        .with_original_time(original_time)
        .with_device_instance(device_instance.clone());
        record.vid = vid;
        record.pid = pid;
        record.serial = Some(serial);
        if is_usbstor {
            record.storage_id = Some(device_instance);
        }
        // 只多识别第 limit+1 条有效记录作为 lookahead；发现后立即停止且不保留该条。
        if evidence.len() == limit {
            return Ok((evidence, true));
        }
        evidence.push(record);
    }
}

/// 解析一个已经打开的 setupapi 日志流。
///
/// 读取器由调用方提供，生产环境传入系统日志文件，测试传入固定样本。
/// 这个函数只解析内容，不修改日志或设备状态。
pub fn parse_setupapi_reader(reader: impl BufRead) -> io::Result<HashMap<String, DateTime<Utc>>> {
    let mut timestamps = HashMap::new();

    for record in parse_setupapi_evidence_reader(reader, MAIN_LOG_NAME)? {
        if let (Some(instance), Some(time)) = (record.device_instance, record.time) {
            let normalized = instance.to_ascii_uppercase();
            let key = normalized
                .strip_prefix(r"USB\")
                .unwrap_or(&normalized)
                .to_string();
            // 输入顺序就是日志顺序；重复键覆盖旧值，兼容接口因此保留最后一次安装时间。
            timestamps.insert(key, time);
        }
    }

    Ok(timestamps)
}

fn extract_device_instance(line: &str) -> Option<String> {
    let normalized = line.to_ascii_uppercase();
    let marker = normalized.rfind(" - ")?;
    let instance = line.get(marker + 3..)?.trim().strip_suffix(']')?.trim();
    let normalized_instance = instance.to_ascii_uppercase();
    (normalized_instance.starts_with(r"USB\") || normalized_instance.starts_with(r"USBSTOR\"))
        .then(|| instance.to_string())
}

fn extract_section_start_time(line: &str) -> Option<String> {
    const MARKER: &str = "SECTION START";
    let normalized = line.to_ascii_uppercase();
    let start = normalized.find(MARKER)? + MARKER.len();
    let value = line.get(start..)?.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn parse_local_timestamp(value: &str) -> Option<DateTime<Utc>> {
    let mut parts = value.split_whitespace();
    let datetime = format!("{} {}", parts.next()?, parts.next()?.split('.').next()?);
    let naive = NaiveDateTime::parse_from_str(&datetime, "%Y/%m/%d %H:%M:%S").ok()?;
    // SetupAPI 文本日志使用本地时间；歧义时沿用原实现取最早映射，再统一转为 UTC。
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|time| time.with_timezone(&Utc))
}

fn split_instance_identity(instance: &str) -> Option<(String, bool)> {
    let mut parts = instance.split('\\');
    let bus = parts.next()?;
    let hardware = parts.next()?;
    let serial = parts.next_back().or_else(|| parts.next())?;
    if bus.is_empty() || hardware.is_empty() || serial.is_empty() {
        return None;
    }
    Some((serial.to_string(), bus.eq_ignore_ascii_case("USBSTOR")))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDirectory(std::path::PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "usb-device-history-setupapi-limit-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn limited_parser_distinguishes_exact_limit_from_over_limit() {
        let exact = include_str!("../tests/fixtures/setupapi-usbstor.log");
        let over = include_str!("../tests/fixtures/setupapi-multiple.log");

        let (exact_evidence, exact_truncated) =
            parse_setupapi_evidence_reader_limited(exact.as_bytes(), "exact.log", 1).unwrap();
        let (over_evidence, over_truncated) =
            parse_setupapi_evidence_reader_limited(over.as_bytes(), "over.log", 1).unwrap();

        assert_eq!(exact_evidence.len(), 1);
        assert!(!exact_truncated);
        assert_eq!(over_evidence.len(), 1);
        assert!(over_truncated);
    }

    #[test]
    fn collector_detects_an_extra_record_in_a_later_file() {
        let directory = TestDirectory::new();
        let input = include_str!("../tests/fixtures/setupapi-usbstor.log");
        std::fs::write(directory.0.join("setupapi.dev.log"), input).unwrap();
        std::fs::write(directory.0.join("setupapi.dev.log.1"), input).unwrap();

        let report = collect_setupapi_evidence_from_dir_with_limit(&directory.0, 1);

        assert_eq!(report.evidence.len(), 1);
        assert_eq!(report.sources.len(), 2);
        assert_eq!(report.sources[0].state, crate::app::SourceState::Available);
        assert_eq!(report.sources[1].state, crate::app::SourceState::Truncated);
    }
}
