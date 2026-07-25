use std::{fs, path::Path};

fn read_text(path: &str) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("无法读取 {path}: {error}"))
}

#[test]
fn cargo_metadata_declares_release_identity() {
    let cargo = read_text("Cargo.toml");

    assert!(cargo.contains("version = \"1.0.0\""));
    assert!(cargo.contains("authors = [\"王森\"]"));
    assert!(cargo.contains("build = \"build.rs\""));
}

#[test]
fn windows_resource_declares_exact_release_identity() {
    let build = read_text("build.rs");

    assert!(build.contains(r#".set("FileDescription", "本机历史记录查看器")"#));
    assert!(build.contains(r#".set("ProductName", "本机历史记录查看器")"#));
    assert!(build.contains(r#".set("CompanyName", "王森")"#));
    assert!(build.contains(r#".set("LegalCopyright", "Copyright © 2026 王森")"#));
    assert!(build.contains(r#".set("FileVersion", "1.0.0.0")"#));
    assert!(build.contains(r#".set("ProductVersion", "1.0.0.0")"#));
}

#[test]
fn manifest_enables_win7_dpi_and_common_controls() {
    let manifest = read_text("assets/app.manifest");

    assert!(manifest.contains("Microsoft.Windows.Common-Controls"));
    assert!(manifest.contains("<dpiAware>true</dpiAware>"));
    assert!(manifest.contains("35138b9a-5d96-4fbd-8e2d-a2440225f93a"));
}

#[test]
fn icon_contains_every_required_size() {
    let bytes = fs::read("assets/app.ico").expect("无法读取 assets/app.ico");
    assert!(bytes.len() >= 6, "ICO 文件头不完整");
    assert_eq!(u16::from_le_bytes([bytes[0], bytes[1]]), 0);
    assert_eq!(u16::from_le_bytes([bytes[2], bytes[3]]), 1);

    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    assert!(bytes.len() >= 6 + count * 16, "ICO 目录不完整");
    let mut sizes = (0..count)
        .map(|index| {
            let entry = 6 + index * 16;
            let width = bytes[entry];
            let height = bytes[entry + 1];
            assert_eq!(width, height, "ICO 图像不是正方形");
            assert_eq!(u16::from_le_bytes([bytes[entry + 4], bytes[entry + 5]]), 1);
            assert_eq!(u16::from_le_bytes([bytes[entry + 6], bytes[entry + 7]]), 32);
            let image_len = u32::from_le_bytes(
                bytes[entry + 8..entry + 12]
                    .try_into()
                    .expect("ICO 图像长度字段不完整"),
            ) as usize;
            let image_offset = u32::from_le_bytes(
                bytes[entry + 12..entry + 16]
                    .try_into()
                    .expect("ICO 图像偏移字段不完整"),
            ) as usize;
            assert!(
                image_offset + image_len <= bytes.len(),
                "ICO 图像数据超出文件边界"
            );
            assert_eq!(
                &bytes[image_offset..image_offset + 8],
                b"\x89PNG\r\n\x1a\n",
                "ICO 图像不是 PNG 帧"
            );
            if width == 0 { 256 } else { width as u16 }
        })
        .collect::<Vec<_>>();
    sizes.sort_unstable();

    assert_eq!(sizes, [16, 20, 24, 32, 48, 64, 128, 256]);
}

#[test]
fn svg_is_text_free_and_uses_the_identity_palette() {
    let svg = read_text("assets/app-icon.svg");

    assert!(svg.contains("viewBox=\"0 0 256 256\""));
    assert!(svg.contains("#1E40AF"));
    assert!(svg.contains("#3B82F6"));
    assert!(svg.contains("#FFFFFF"));
    assert!(!svg.contains("<text"));
    assert!(Path::new("assets/app-icon.svg").is_file());
}
