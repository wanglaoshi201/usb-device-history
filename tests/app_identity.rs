use std::{fs, path::Path};

fn read_text(path: &str) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("无法读取 {path}: {error}"))
}

#[test]
fn cargo_metadata_declares_release_identity() {
    let cargo = read_text("Cargo.toml");

    assert_eq!(env!("CARGO_PKG_VERSION"), "1.2.2");
    assert_eq!(env!("CARGO_PKG_AUTHORS"), "王森");
    assert!(cargo.contains("build = \"build.rs\""));
}

#[test]
fn windows_resource_declares_exact_release_identity() {
    let build = read_text("build.rs");

    assert!(build.contains(r#".set("FileDescription", "本机历史记录查看器")"#));
    assert!(build.contains(r#".set("ProductName", "本机历史记录查看器")"#));
    assert!(build.contains(r#".set("CompanyName", "王森")"#));
    assert!(build.contains(r#".set("LegalCopyright", "Copyright © 2026 王森")"#));
    assert!(build.contains(r#".set("FileVersion", "1.2.2.0")"#));
    assert!(build.contains(r#".set("ProductVersion", "1.2.2.0")"#));
}

#[test]
fn manifest_enables_win7_dpi_and_common_controls() {
    let manifest = read_text("assets/app.manifest");

    assert!(manifest.contains("Microsoft.Windows.Common-Controls"));
    assert!(manifest.contains("<dpiAware>true</dpiAware>"));
    assert!(manifest.contains("35138b9a-5d96-4fbd-8e2d-a2440225f93a"));
}

#[test]
fn application_requests_administrator_before_opening_the_ui() {
    let manifest = read_text("assets/app.manifest");
    let main = read_text("src/main.rs");
    let elevation = read_text("src/elevation.rs");
    let ui = read_text("src/ui.rs");

    // 测试程序也会链接应用资源，因此清单保持不提权，由正式入口主动请求 UAC。
    assert!(manifest.contains(r#"level="asInvoker""#));
    assert!(main.contains("elevation::ensure_administrator()"));
    assert!(elevation.contains("IsUserAnAdmin"));
    assert!(elevation.contains(r#"w!("runas")"#));
    for removed in ["ID_ADMIN_RESCAN", "launch_elevated_copy"] {
        assert!(!ui.contains(removed), "仍保留旧的二次提权路径：{removed}");
    }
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

#[test]
fn about_module_is_the_single_source_of_release_information() {
    let about = read_text("src/ui/about.rs");
    let ui = read_text("src/ui.rs");

    for declaration in [
        r#"APP_NAME: &str = "本机历史记录查看器""#,
        r#"APP_VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"))"#,
        r#"APP_AUTHOR: &str = "王森""#,
        r#"APP_UPDATED: &str = "2026-07-29""#,
    ] {
        assert!(
            about.contains(declaration),
            "缺少统一应用信息：{declaration}"
        );
    }
    assert!(
        ui.contains("about::window_title()"),
        "窗口标题必须复用 about 模块的应用信息"
    );
}

#[test]
fn about_text_covers_features_read_only_principle_and_evidence_limits() {
    let about = read_text("src/ui/about.rs");
    let ui = read_text("src/ui.rs");

    for expected in [
        "USB 设备痕迹",
        "计算机与硬件信息",
        "PDF",
        "SHA-256",
        "证据时间线",
        "有线与无线网络记录",
        "IE、Chrome、Edge、Firefox、360安全浏览器、360极速浏览器",
        "搜索与筛选",
        "只读",
        "Windows 原生日志、注册表和浏览器数据库",
        "证据可能不完整",
        "未连通点击不一定产生可恢复浏览历史",
        "系统安装时间",
        "Windows Update",
        "USB 设备类型",
        "手机设备",
        "蓝牙设备",
        "访问结果无法确认",
        "Windows 7 x86/x64 已完成编译和 PE 静态检查",
        "未宣称 Windows 7 真机运行验证",
    ] {
        assert!(about.contains(expected), "关于页缺少说明：{expected}");
    }
    assert!(ui.contains("ID_NAV_SYSTEM"));
    assert!(ui.contains("ID_NAV_MOBILE"));
    assert!(ui.contains("ID_NAV_BLUETOOTH"));
    assert!(ui.contains("手机设备"));
    assert!(ui.contains("蓝牙设备"));
    assert!(ui.contains("ID_EXPORT_PDF"));
}

#[cfg(windows)]
mod windows_binary {
    use std::{ffi::c_void, fs, ptr, slice};
    use windows::{
        Win32::{
            Foundation::{FreeLibrary, HANDLE, HMODULE},
            Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
            System::LibraryLoader::{
                FindResourceW, LOAD_LIBRARY_AS_DATAFILE, LoadLibraryExW, LoadResource,
                LockResource, SizeofResource,
            },
            UI::WindowsAndMessaging::{RT_GROUP_ICON, RT_MANIFEST},
        },
        core::PCWSTR,
    };

    struct DataModule(HMODULE);

    impl Drop for DataModule {
        fn drop(&mut self) {
            // FreeLibrary runs during unwinding too, so a failed assertion cannot leak the module.
            let _ = unsafe { FreeLibrary(self.0) };
        }
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain([0]).collect()
    }

    fn int_resource(id: u16) -> PCWSTR {
        PCWSTR(id as usize as *const u16)
    }

    fn query_value(block: &[u8], path: &str) -> (*const c_void, u32) {
        let path = wide(path);
        let mut value = ptr::null_mut();
        let mut length = 0;
        let found = unsafe {
            VerQueryValueW(
                block.as_ptr().cast(),
                PCWSTR(path.as_ptr()),
                &mut value,
                &mut length,
            )
        };
        assert!(found.as_bool(), "PE 版本资源缺少查询路径");
        assert!(!value.is_null(), "PE 版本资源返回了空指针");
        (value.cast_const(), length)
    }

    fn version_string(block: &[u8], translation: &str, key: &str) -> String {
        let path = format!(r"\StringFileInfo\{translation}\{key}");
        let (value, length) = query_value(block, &path);
        let units = unsafe { slice::from_raw_parts(value.cast::<u16>(), length as usize) };
        let end = units
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(units.len());
        String::from_utf16(&units[..end]).expect("PE 版本资源不是合法 UTF-16")
    }

    fn load_version_info(path: &str) -> Vec<u8> {
        let path = wide(path);
        let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(path.as_ptr()), None) };
        assert!(size > 0, "主程序缺少版本资源");
        let mut block = vec![0u8; size as usize];
        unsafe {
            GetFileVersionInfoW(PCWSTR(path.as_ptr()), 0, size, block.as_mut_ptr().cast())
                .expect("无法读取主程序版本资源");
        }
        block
    }

    fn load_resource(module: HMODULE, resource_type: PCWSTR) -> Vec<u8> {
        let resource = unsafe { FindResourceW(module, int_resource(1), resource_type) };
        assert!(!resource.0.is_null(), "主程序缺少要求的 Windows 资源");
        let size = unsafe { SizeofResource(module, resource) };
        assert!(size > 0, "Windows 资源内容为空");
        let data = unsafe { LoadResource(module, resource) }.expect("无法加载 Windows 资源");
        let pointer = unsafe { LockResource(data) };
        assert!(!pointer.is_null(), "无法锁定 Windows 资源");
        unsafe { slice::from_raw_parts(pointer.cast::<u8>(), size as usize) }.to_vec()
    }

    #[test]
    fn built_executable_contains_exact_version_resources() {
        let executable = env!("CARGO_BIN_EXE_usb-device-history");
        let block = load_version_info(executable);
        let (translation, length) = query_value(&block, r"\VarFileInfo\Translation");
        assert!(length >= 4, "PE 翻译表不完整");
        let translation = unsafe { slice::from_raw_parts(translation.cast::<u16>(), 2) };
        let translation = format!("{:04x}{:04x}", translation[0], translation[1]);

        let expected = [
            ("FileVersion", "1.2.2.0"),
            ("ProductVersion", "1.2.2.0"),
            ("ProductName", "本机历史记录查看器"),
            ("FileDescription", "本机历史记录查看器"),
            ("CompanyName", "王森"),
            ("LegalCopyright", "Copyright © 2026 王森"),
        ];
        for (key, expected) in expected {
            assert_eq!(version_string(&block, &translation, key), expected, "{key}");
        }
    }

    #[test]
    fn built_executable_contains_icon_and_win7_manifest_resources() {
        let path = wide(env!("CARGO_BIN_EXE_usb-device-history"));
        let module = DataModule(
            unsafe {
                LoadLibraryExW(
                    PCWSTR(path.as_ptr()),
                    HANDLE::default(),
                    LOAD_LIBRARY_AS_DATAFILE,
                )
            }
            .expect("无法按数据文件加载主程序"),
        );

        let icon = load_resource(module.0, RT_GROUP_ICON);
        assert!(!icon.is_empty());

        let manifest = load_resource(module.0, RT_MANIFEST);
        let manifest = String::from_utf8(manifest).expect("主程序清单不是 UTF-8");
        assert!(manifest.contains("Microsoft.Windows.Common-Controls"));
        assert!(manifest.contains("version=\"6.0.0.0\""));
        assert!(manifest.contains("<dpiAware>true</dpiAware>"));
        assert!(manifest.contains("35138b9a-5d96-4fbd-8e2d-a2440225f93a"));
    }

    #[test]
    fn built_executable_has_no_forbidden_startup_imports() {
        let executable =
            fs::read(env!("CARGO_BIN_EXE_usb-device-history")).expect("无法读取主程序");
        let forbidden = super::read_text("scripts/win7-forbidden-imports.txt");

        for name in forbidden
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .filter_map(|line| line.strip_prefix("all|"))
        {
            let name = name.as_bytes();
            assert!(
                !executable
                    .windows(name.len())
                    .any(|window| window.eq_ignore_ascii_case(name)),
                "主程序含有 Win7 禁止的静态导入：{}",
                String::from_utf8_lossy(name)
            );
        }
    }
}
