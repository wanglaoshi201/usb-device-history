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

struct LimitedParseResult {
    records: Vec<UsbEvidenceRecord>,
    truncated: bool,
    error: Option<io::Error>,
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
    let (paths, mut sources) = discover_setupapi_paths(directory);

    for (index, path) in paths.iter().enumerate() {
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(error) => {
                sources.push(status_from_path_error(&path, &error));
                continue;
            }
        };
        let source_locator = path.to_string_lossy().into_owned();
        let remaining = limit.saturating_sub(evidence.len());
        let parsed = parse_setupapi_evidence_reader_limited(
            BufReader::new(file),
            &source_locator,
            remaining,
        );
        let file_count = parsed.records.len();
        evidence.extend(parsed.records);

        if parsed.truncated {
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
            // 文件清单已经确定；达到上限后不再打开剩余文件，但每个未读来源仍需明确状态。
            for unread_path in &paths[index + 1..] {
                sources.push(SourceStatus {
                    name: SOURCE_NAME,
                    state: SourceState::Truncated,
                    detail: Some(format!(
                        "{}：因全局 {} 条上限未读取",
                        unread_path.display(),
                        limit
                    )),
                });
            }
            break;
        }

        if let Some(error) = parsed.error {
            let mut status = status_from_path_error(path, &error);
            if file_count > 0 {
                status.detail = Some(format!(
                    "{}：{}；已保留 {} 条",
                    path.display(),
                    error,
                    file_count
                ));
            }
            sources.push(status);
            continue;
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

    SetupApiEvidenceReport { evidence, sources }
}

/// 返回主日志和普通轮转文件；缺少主日志仍保留其标准路径，以产生明确的 Unavailable 状态。
fn discover_setupapi_paths(directory: &Path) -> (Vec<PathBuf>, Vec<SourceStatus>) {
    let mut paths = Vec::new();
    let mut statuses = Vec::new();
    match fs::read_dir(directory) {
        Ok(entries) => {
            for entry in entries {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        statuses.push(status_from_directory_error(directory, &error));
                        continue;
                    }
                };
                match entry.file_type() {
                    Ok(file_type) if file_type.is_file() => {}
                    Ok(_) => continue,
                    Err(error) => {
                        statuses.push(status_from_path_error(&entry.path(), &error));
                        continue;
                    }
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                let normalized = name.to_ascii_lowercase();
                if normalized == MAIN_LOG_NAME || normalized.starts_with("setupapi.dev.log.") {
                    paths.push(entry.path());
                }
            }
        }
        Err(error) => statuses.push(status_from_directory_error(directory, &error)),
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
    (paths, statuses)
}

fn status_from_path_error(path: &Path, error: &io::Error) -> SourceStatus {
    SourceStatus {
        name: SOURCE_NAME,
        state: match error.kind() {
            io::ErrorKind::NotFound => SourceState::Unavailable,
            io::ErrorKind::PermissionDenied => SourceState::AccessDenied,
            io::ErrorKind::InvalidData => SourceState::Corrupt,
            _ => SourceState::Failed,
        },
        detail: Some(format!("{}：{}", path.display(), error)),
    }
}

fn status_from_directory_error(directory: &Path, error: &io::Error) -> SourceStatus {
    let mut status = status_from_path_error(directory, error);
    status.detail = Some(format!("枚举目录 {}：{}", directory.display(), error));
    status
}

/// 逐段解析 SetupAPI 安装证据，保留同一设备实例的每次安装记录。
pub fn parse_setupapi_evidence_reader(
    reader: impl BufRead,
    source_path: &str,
) -> io::Result<Vec<UsbEvidenceRecord>> {
    let parsed = parse_setupapi_evidence_reader_limited(reader, source_path, usize::MAX);
    match parsed.error {
        Some(error) => Err(error),
        None => Ok(parsed.records),
    }
}

fn parse_setupapi_evidence_reader_limited(
    mut reader: impl BufRead,
    source_path: &str,
    limit: usize,
) -> LimitedParseResult {
    let mut evidence = Vec::new();
    let mut current_device = None;
    let mut line_bytes = Vec::new();

    loop {
        line_bytes.clear();
        match reader.read_until(b'\n', &mut line_bytes) {
            Ok(0) => {
                return LimitedParseResult {
                    records: evidence,
                    truncated: false,
                    error: None,
                };
            }
            Ok(_) => {}
            Err(error) => {
                return LimitedParseResult {
                    records: evidence,
                    truncated: false,
                    error: Some(error),
                };
            }
        }
        // SetupAPI 是本地 ANSI 文本；仅匹配 ASCII 标记，非 UTF-8 字节以替换字符保留边界。
        let line = String::from_utf8_lossy(&line_bytes);
        let line = line.trim();
        let normalized = line.to_ascii_uppercase();

        if normalized.starts_with(">>>") && line.contains('[') {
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
            return LimitedParseResult {
                records: evidence,
                truncated: true,
                error: None,
            };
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
    use std::io::Cursor;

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

    struct ReadThenError {
        data: Cursor<Vec<u8>>,
        kind: io::ErrorKind,
        failed: bool,
    }

    impl std::io::Read for ReadThenError {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let read = std::io::Read::read(&mut self.data, buffer)?;
            if read > 0 {
                return Ok(read);
            }
            if self.failed {
                return Ok(0);
            }
            self.failed = true;
            Err(io::Error::new(self.kind, "injected read error"))
        }
    }

    #[test]
    fn limited_parser_distinguishes_exact_limit_from_over_limit() {
        let exact = include_str!("../tests/fixtures/setupapi-usbstor.log");
        let over = include_str!("../tests/fixtures/setupapi-multiple.log");

        let exact_result = parse_setupapi_evidence_reader_limited(exact.as_bytes(), "exact.log", 1);
        let over_result = parse_setupapi_evidence_reader_limited(over.as_bytes(), "over.log", 1);

        assert_eq!(exact_result.records.len(), 1);
        assert!(!exact_result.truncated);
        assert!(exact_result.error.is_none());
        assert_eq!(over_result.records.len(), 1);
        assert!(over_result.truncated);
        assert!(over_result.error.is_none());
    }

    #[test]
    fn limited_parser_preserves_records_before_an_io_error() {
        let reader = ReadThenError {
            data: Cursor::new(include_bytes!("../tests/fixtures/setupapi-usbstor.log").to_vec()),
            kind: io::ErrorKind::PermissionDenied,
            failed: false,
        };

        let result =
            parse_setupapi_evidence_reader_limited(BufReader::new(reader), "partial.log", 10);

        assert_eq!(result.records.len(), 1);
        assert!(!result.truncated);
        assert_eq!(
            result.error.as_ref().map(io::Error::kind),
            Some(io::ErrorKind::PermissionDenied)
        );
    }

    #[test]
    fn collector_detects_an_extra_record_in_a_later_file() {
        let directory = TestDirectory::new();
        let one = include_str!("../tests/fixtures/setupapi-usbstor.log");
        let two = include_str!("../tests/fixtures/setupapi-multiple.log");
        std::fs::write(directory.0.join("setupapi.dev.log"), two).unwrap();
        std::fs::write(directory.0.join("setupapi.dev.log.1"), one).unwrap();
        std::fs::write(directory.0.join("setupapi.dev.log.2"), one).unwrap();

        let report = collect_setupapi_evidence_from_dir_with_limit(&directory.0, 1);

        assert_eq!(report.evidence.len(), 1);
        assert_eq!(report.sources.len(), 3);
        assert!(
            report
                .sources
                .iter()
                .all(|status| status.state == crate::app::SourceState::Truncated)
        );
        assert!(report.sources[1..].iter().all(|status| {
            status
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("因全局 1 条上限未读取"))
        }));
    }

    #[test]
    fn setupapi_error_mapping_treats_invalid_data_as_corrupt() {
        let path = Path::new("setupapi.dev.log");

        assert_eq!(
            status_from_path_error(path, &io::Error::new(io::ErrorKind::InvalidData, "invalid"))
                .state,
            SourceState::Corrupt
        );
        assert_eq!(
            status_from_path_error(path, &io::Error::from(io::ErrorKind::PermissionDenied)).state,
            SourceState::AccessDenied
        );
        assert_eq!(
            status_from_path_error(path, &io::Error::from(io::ErrorKind::NotFound)).state,
            SourceState::Unavailable
        );
        assert_eq!(
            status_from_path_error(path, &io::Error::other("other")).state,
            SourceState::Failed
        );
    }
}
