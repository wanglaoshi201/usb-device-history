use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use usb_device_history::pdf::{discover_system_font, export_pdf, is_readonly};
use usb_device_history::report::{ReportLine, ReportLineKind};

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> io::Result<Self> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = PathBuf::from("tests").join(format!(".tmp-pdf-{}-{nonce}", std::process::id()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        if let Ok(entries) = fs::read_dir(&self.0) {
            for entry in entries.flatten() {
                if let Ok(metadata) = entry.metadata() {
                    let mut permissions = metadata.permissions();
                    permissions.set_readonly(false);
                    let _ = fs::set_permissions(entry.path(), permissions);
                }
            }
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sample_lines() -> Vec<ReportLine> {
    vec![
        ReportLine::new(ReportLineKind::Title, "本机历史记录查看器扫描报告"),
        ReportLine::new(ReportLineKind::Heading, "计算机信息"),
        ReportLine::new(
            ReportLineKind::Body,
            "操作系统：Windows 7；硬盘序列号：TEST-001",
        ),
        ReportLine::new(ReportLineKind::Warning, "系统现有痕迹不代表完整插拔流水。"),
    ]
}

#[test]
fn exports_a_readonly_pdf_and_matching_sha256_file() -> io::Result<()> {
    let temporary = TestDir::new()?;
    let target = temporary.0.join("本机扫描报告.pdf");
    let font = discover_system_font()?;

    let exported = export_pdf(&target, &sample_lines(), &[font.path])?;

    assert!(fs::read(&target)?.starts_with(b"%PDF-"));
    assert_eq!(exported.sha256.len(), 64);
    assert!(
        exported
            .sha256
            .chars()
            .all(|character| character.is_ascii_hexdigit())
    );
    assert!(exported.checksum_path.is_file());
    assert!(is_readonly(&target)?);
    let checksum = fs::read_to_string(&exported.checksum_path)?;
    assert!(checksum.contains("本机扫描报告.pdf"));
    assert!(checksum.contains(env!("CARGO_PKG_VERSION")));
    Ok(())
}

#[test]
fn missing_font_and_existing_target_fail_without_changing_user_files() -> io::Result<()> {
    let temporary = TestDir::new()?;
    let missing_target = temporary.0.join("missing-font.pdf");
    let error = export_pdf(&missing_target, &sample_lines(), &[]).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);

    let existing = temporary.0.join("existing.pdf");
    fs::write(&existing, b"ORIGINAL")?;
    let font = discover_system_font()?;
    let error = export_pdf(&existing, &sample_lines(), &[font.path]).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&existing)?, b"ORIGINAL");
    assert!(!checksum_path(&existing).exists());
    Ok(())
}

fn checksum_path(target: &Path) -> PathBuf {
    let mut name = target
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".sha256");
    target.with_file_name(name)
}
