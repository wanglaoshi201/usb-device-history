use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::Local;
use printpdf::{
    Mm, Op, ParsedFont, PdfDocument, PdfFontHandle, PdfPage, PdfSaveOptions, Point, Pt, TextItem,
};
use sha2::{Digest, Sha256};

use crate::report::{ReportLine, ReportLineKind, wrap_report_text};

#[derive(Debug, Clone)]
pub struct SystemFont {
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct PdfExport {
    pub sha256: String,
    pub checksum_path: PathBuf,
}

/// 按 Windows 7 至 Windows 11 的常见中文字体顺序选择一个可嵌入字体。
pub fn discover_system_font() -> io::Result<SystemFont> {
    let windows = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    for name in ["msyh.ttc", "simsun.ttc", "simhei.ttf"] {
        let path = windows.join("Fonts").join(name);
        if path.is_file() {
            return Ok(SystemFont { path });
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "未找到可嵌入 PDF 的微软雅黑、宋体或黑体字体",
    ))
}

/// 将完整报告写为只读 PDF，并在同目录生成标准 SHA-256 校验文件。
///
/// 目标或校验文件已存在时拒绝覆盖；所有内容先写入同目录临时文件并同步，
/// 只有两份文件都准备完成后才改名，避免失败时破坏用户已有报告。
pub fn export_pdf(
    target: &Path,
    lines: &[ReportLine],
    font_paths: &[PathBuf],
) -> io::Result<PdfExport> {
    let checksum_path = checksum_path(target)?;
    ensure_new_target(target)?;
    ensure_new_target(&checksum_path)?;

    let pdf_bytes = build_pdf(lines, font_paths)?;
    let sha256 = format!("{:x}", Sha256::digest(&pdf_bytes));
    let file_name = target
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "PDF 路径缺少文件名"))?
        .to_string_lossy();
    let checksum = format!(
        "{sha256}  {file_name}\r\n软件版本：v{}\r\n生成时间：{}\r\n说明：PDF 为只读文件；请重新计算 SHA-256 并与本文件首行核对。\r\n",
        env!("CARGO_PKG_VERSION"),
        Local::now().format("%Y-%m-%d %H:%M:%S")
    );

    let pdf_temp = temporary_path(target)?;
    let checksum_temp = temporary_path(&checksum_path)?;
    let result = (|| {
        write_new_sync(&pdf_temp, &pdf_bytes)?;
        write_new_sync(&checksum_temp, checksum.as_bytes())?;
        fs::rename(&pdf_temp, target)?;
        if let Err(error) = fs::rename(&checksum_temp, &checksum_path) {
            let _ = fs::remove_file(target);
            return Err(error);
        }
        set_readonly(target)?;
        set_readonly(&checksum_path)?;
        Ok(PdfExport {
            sha256,
            checksum_path: checksum_path.clone(),
        })
    })();
    let _ = fs::remove_file(&pdf_temp);
    let _ = fs::remove_file(&checksum_temp);
    if result.is_err() {
        remove_generated_file(target);
        remove_generated_file(&checksum_path);
    }
    result
}

pub fn is_readonly(path: &Path) -> io::Result<bool> {
    Ok(fs::metadata(path)?.permissions().readonly())
}

fn build_pdf(lines: &[ReportLine], font_paths: &[PathBuf]) -> io::Result<Vec<u8>> {
    let (font, font_path) = load_font(font_paths)?;
    let mut document = PdfDocument::new("本机历史记录查看器扫描报告");
    let font_id = document.add_font(&font);
    let pages = paginate(lines);
    let page_count = pages.len();
    let pdf_pages = pages
        .into_iter()
        .enumerate()
        .map(|(index, page)| {
            let mut operations = vec![
                Op::StartTextSection,
                Op::SetTextCursor {
                    pos: Point {
                        x: Mm(15.0).into(),
                        y: Mm(280.0).into(),
                    },
                },
            ];
            for line in page {
                let (font_size, line_height) = line_style(line.kind);
                operations.extend([
                    Op::SetLineHeight {
                        lh: Pt(line_height),
                    },
                    Op::SetFont {
                        font: PdfFontHandle::External(font_id.clone()),
                        size: Pt(font_size),
                    },
                    Op::ShowText {
                        items: vec![TextItem::Text(line.text)],
                    },
                    Op::AddLineBreak,
                ]);
            }
            operations.extend([
                Op::EndTextSection,
                Op::StartTextSection,
                Op::SetTextCursor {
                    pos: Point {
                        x: Mm(15.0).into(),
                        y: Mm(12.0).into(),
                    },
                },
                Op::SetFont {
                    font: PdfFontHandle::External(font_id.clone()),
                    size: Pt(8.0),
                },
                Op::ShowText {
                    items: vec![TextItem::Text(format!(
                        "第 {} / {} 页    SHA-256 校验文件随报告生成",
                        index + 1,
                        page_count
                    ))],
                },
                Op::EndTextSection,
            ]);
            PdfPage::new(Mm(210.0), Mm(297.0), operations)
        })
        .collect::<Vec<_>>();

    let mut warnings = Vec::new();
    let bytes = document.with_pages(pdf_pages).save(
        &PdfSaveOptions {
            subset_fonts: true,
            ..Default::default()
        },
        &mut warnings,
    );
    if bytes.is_empty() {
        return Err(io::Error::other(format!(
            "PDF 生成失败；字体：{}",
            font_path.display()
        )));
    }
    Ok(bytes)
}

fn load_font(font_paths: &[PathBuf]) -> io::Result<(ParsedFont, PathBuf)> {
    let mut failures = Vec::new();
    for path in font_paths {
        match fs::read(path) {
            Ok(bytes) => {
                let mut warnings = Vec::new();
                if let Some(font) = ParsedFont::from_bytes(&bytes, 0, &mut warnings) {
                    return Ok((font, path.clone()));
                }
                failures.push(format!("{}：无法解析", path.display()));
            }
            Err(error) => failures.push(format!("{}：{error}", path.display())),
        }
    }
    let detail = if failures.is_empty() {
        "未提供字体路径".to_string()
    } else {
        failures.join("；")
    };
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("没有可用的 PDF 中文字体：{detail}"),
    ))
}

#[derive(Debug)]
struct DisplayLine {
    kind: ReportLineKind,
    text: String,
}

fn paginate(lines: &[ReportLine]) -> Vec<Vec<DisplayLine>> {
    const PAGE_UNITS: usize = 49;
    let mut pages = vec![Vec::new()];
    let mut used_units = 0;
    for line in lines {
        let max_chars = match line.kind {
            ReportLineKind::Title => 28,
            ReportLineKind::Heading => 38,
            ReportLineKind::Body => 72,
            ReportLineKind::TableHeader | ReportLineKind::TableRow => 82,
            ReportLineKind::Warning => 68,
        };
        let units = if matches!(line.kind, ReportLineKind::Title | ReportLineKind::Heading) {
            2
        } else {
            1
        };
        for text in wrap_report_text(&line.text, max_chars) {
            if used_units + units > PAGE_UNITS {
                pages.push(Vec::new());
                used_units = 0;
            }
            pages.last_mut().expect("至少有一页").push(DisplayLine {
                kind: line.kind,
                text,
            });
            used_units += units;
        }
    }
    pages
}

fn line_style(kind: ReportLineKind) -> (f32, f32) {
    match kind {
        ReportLineKind::Title => (18.0, 24.0),
        ReportLineKind::Heading => (14.0, 18.0),
        ReportLineKind::Body => (9.0, 12.0),
        ReportLineKind::TableHeader | ReportLineKind::TableRow => (8.0, 10.0),
        ReportLineKind::Warning => (9.0, 12.0),
    }
}

fn ensure_new_target(path: &Path) -> io::Result<()> {
    if path.exists() {
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("文件已存在，为避免覆盖未作修改：{}", path.display()),
        ))
    } else {
        Ok(())
    }
}

fn checksum_path(target: &Path) -> io::Result<PathBuf> {
    let mut name = target
        .file_name()
        .map(OsString::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "PDF 路径缺少文件名"))?;
    name.push(".sha256");
    Ok(target.with_file_name(name))
}

fn temporary_path(target: &Path) -> io::Result<PathBuf> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    if !parent.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("目标目录不存在：{}", parent.display()),
        ));
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let name = target
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "目标路径缺少文件名"))?
        .to_string_lossy();
    Ok(parent.join(format!(".{name}.{}.{nonce}.tmp", std::process::id())))
}

fn write_new_sync(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn set_readonly(path: &Path) -> io::Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_readonly(true);
    fs::set_permissions(path, permissions)
}

fn remove_generated_file(path: &Path) {
    if let Ok(metadata) = fs::metadata(path) {
        let mut permissions = metadata.permissions();
        permissions.set_readonly(false);
        let _ = fs::set_permissions(path, permissions);
        let _ = fs::remove_file(path);
    }
}
