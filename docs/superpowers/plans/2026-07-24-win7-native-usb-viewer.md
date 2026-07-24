# Win7 原生 USB 查看器实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 将现有 Rust 命令行扫描器改造成可在 Windows 7 SP1 至 Windows 11 运行的中文原生 USB 历史查看器，并产出 x86/x64 便携程序。

**Architecture:** 保留现有 USB 采集文件，将采集结果与终端输出解耦。Win32 UI 在主线程运行，标准库工作线程执行顺序扫描，通过自定义窗口消息通知 UI 更新；任何数据源失败只影响自己的状态。

**Tech Stack:** Rust、`windows` crate、Win32 Common Controls、Windows Registry、Windows Event Log、WMI、Cargo nightly `build-std`、MSVC。

---

## 文件结构

本阶段只新增三个生产文件：

- `src/lib.rs`：导出已有采集模块，并提供统一 USB 扫描入口；
- `src/app.rs`：`SourceState`、`SourceStatus`、`UsbScanReport`；
- `src/ui.rs`：Win32 主窗口、USB 列表、状态栏和消息循环。

修改：

- `Cargo.toml`：增加 Win32 UI 所需 feature，移除完成重构后不再使用的终端依赖；
- `src/main.rs`：从命令行显示改为 GUI 入口；
- `src/setupapi.rs`：提供可测试的只读解析器并修复大小写；
- `src/registry.rs`、`src/eventlog.rs`、`src/mounted.rs`、`src/wmi_query.rs`：改为同步采集并返回错误状态；
- `src/device.rs`：移除终端颜色显示职责，提供中文显示值；
- `README.md`：底部追加本阶段改动、权限和 Win7 构建说明。

测试：

- `tests/setupapi_parser.rs`；
- `tests/source_status.rs`；
- `tests/fixtures/setupapi-lowercase.log`。

---

### Task 1: 建立 Win7 双架构构建门禁

**Files:**
- Create: `scripts/build-win7.ps1`
- Verify: `Cargo.toml`

- [ ] **Step 1: 记录当前基线**

Run:

```powershell
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test --locked
& "$env:USERPROFILE\.cargo\bin\cargo.exe" build --release --locked
```

Expected: 现有 2 个测试通过，`target\release\usb-device-history.exe` 构建成功。

- [ ] **Step 2: 安装 Win7 构建所需工具链**

Run:

```powershell
& "$env:USERPROFILE\.cargo\bin\rustup.exe" toolchain install nightly --component rust-src
```

Expected: nightly 与 `rust-src` 安装成功。若网络或权限阻止安装，停止本任务并报告，不修改业务代码。

- [ ] **Step 3: 直接验证两个 Win7 目标**

Run:

```powershell
$env:RUSTFLAGS = "-C target-feature=+crt-static"
& "$env:USERPROFILE\.cargo\bin\cargo.exe" +nightly build --release --locked `
  -Z build-std=std,panic_abort --target x86_64-win7-windows-msvc
& "$env:USERPROFILE\.cargo\bin\cargo.exe" +nightly build --release --locked `
  -Z build-std=std,panic_abort --target i686-win7-windows-msvc
Remove-Item Env:RUSTFLAGS
```

Expected:

```text
target\x86_64-win7-windows-msvc\release\usb-device-history.exe
target\i686-win7-windows-msvc\release\usb-device-history.exe
```

- [ ] **Step 4: 把已验证命令固化为最小构建脚本**

Create `scripts/build-win7.ps1`:

```powershell
param(
    [ValidateSet("x86", "x64", "all")]
    [string]$Architecture = "all"
)

$ErrorActionPreference = "Stop"
$cargo = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
$targets = switch ($Architecture) {
    "x86" { @("i686-win7-windows-msvc") }
    "x64" { @("x86_64-win7-windows-msvc") }
    default { @("i686-win7-windows-msvc", "x86_64-win7-windows-msvc") }
}

$previousRustFlags = $env:RUSTFLAGS
try {
    $env:RUSTFLAGS = "-C target-feature=+crt-static"
    foreach ($target in $targets) {
        & $cargo +nightly build --release --locked `
            -Z build-std=std,panic_abort --target $target
        if ($LASTEXITCODE -ne 0) {
            throw "Win7 build failed for $target"
        }
    }
}
finally {
    $env:RUSTFLAGS = $previousRustFlags
}
```

- [ ] **Step 5: 运行脚本复验**

Run:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-win7.ps1 -Architecture all
```

Expected: 两个 EXE 均重新构建成功。

- [ ] **Step 6: 提交**

```powershell
git add scripts/build-win7.ps1
git commit -m "build: add Windows 7 target builds"
```

---

### Task 2: 用失败测试复现 setupapi 小写设备路径缺陷

**Files:**
- Create: `tests/fixtures/setupapi-lowercase.log`
- Create: `tests/setupapi_parser.rs`
- Modify: `src/setupapi.rs`
- Create: `src/lib.rs`

- [ ] **Step 1: 增加小写日志样本**

Create `tests/fixtures/setupapi-lowercase.log`:

```text
>>>  [Device Install (Hardware initiated) - usb\vid_0781&pid_5591\123456]
>>>  Section start 2026/01/31 23:41:31.538
<<<  Section end 2026/01/31 23:41:31.612
```

- [ ] **Step 2: 暂时导出 setupapi 模块**

Create `src/lib.rs`:

```rust
pub mod setupapi;
```

- [ ] **Step 3: 编写失败测试**

Create `tests/setupapi_parser.rs`:

```rust
use std::io::Cursor;

use usb_device_history::setupapi::parse_setupapi_reader;

#[test]
fn parses_lowercase_usb_device_id() {
    let input = include_str!("fixtures/setupapi-lowercase.log");
    let timestamps = parse_setupapi_reader(Cursor::new(input));

    assert_eq!(timestamps.len(), 1);
    assert!(timestamps.contains_key("VID_0781&PID_5591"));
    assert_eq!(
        timestamps["VID_0781&PID_5591"].format("%Y-%m-%d %H:%M:%S").to_string(),
        "2026-01-31 23:41:31"
    );
}
```

- [ ] **Step 4: 运行测试并确认失败**

Run:

```powershell
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test --test setupapi_parser
```

Expected: FAIL，提示 `parse_setupapi_reader` 尚不存在。

- [ ] **Step 5: 提取可测试解析器并统一大小写**

Replace the parsing body in `src/setupapi.rs` with:

```rust
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use chrono::{DateTime, NaiveDateTime, Utc};

pub fn parse_setupapi_path(
    path: impl AsRef<Path>,
) -> io::Result<HashMap<String, DateTime<Utc>>> {
    let file = File::open(path)?;
    Ok(parse_setupapi_reader(BufReader::new(file)))
}

pub fn parse_setupapi_reader(
    reader: impl BufRead,
) -> HashMap<String, DateTime<Utc>> {
    let mut timestamps = HashMap::new();
    let mut current_device = None;

    for line in reader.lines().map_while(Result::ok) {
        let line = line.trim();
        let normalized = line.to_ascii_uppercase();

        if normalized.starts_with(">>>") && normalized.contains("DEVICE INSTALL") {
            current_device = if normalized.contains(r"USB\VID_") {
                extract_device_id(&normalized)
            } else if normalized.contains("USBSTOR") {
                Some("USBSTOR".to_owned())
            } else {
                None
            };
        }

        if normalized.contains("SECTION START") {
            if let (Some(device), Some(timestamp)) =
                (current_device.take(), parse_timestamp(&normalized))
            {
                timestamps.entry(device).or_insert(timestamp);
            }
        }
    }

    timestamps
}

pub fn parse_setupapi_log_sync() -> io::Result<HashMap<String, DateTime<Utc>>> {
    parse_setupapi_path(r"C:\Windows\INF\setupapi.dev.log")
}

pub async fn parse_setupapi_log() -> HashMap<String, DateTime<Utc>> {
    tokio::task::spawn_blocking(|| parse_setupapi_log_sync().unwrap_or_default())
        .await
        .unwrap_or_default()
}
```

Keep `extract_device_id` and `parse_timestamp` private. They now receive normalized uppercase input.

Replace `parse_timestamp` with:

```rust
fn parse_timestamp(line: &str) -> Option<DateTime<Utc>> {
    let start = line.find("SECTION START")?;
    let value = line[start + "SECTION START".len()..].trim();
    let mut parts = value.split_whitespace();
    let date = parts.next()?;
    let time = parts.next()?.split('.').next()?;
    let value = format!("{} {}", date.replace('/', "-"), time);
    let naive = NaiveDateTime::parse_from_str(&value, "%Y-%m-%d %H:%M:%S").ok()?;
    Some(DateTime::from_naive_utc_and_offset(naive, Utc))
}
```

- [ ] **Step 6: 运行测试**

Run:

```powershell
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test --test setupapi_parser
```

Expected: PASS.

- [ ] **Step 7: 运行完整测试**

Run:

```powershell
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test --locked
```

Expected: 全部通过。

- [ ] **Step 8: 提交**

```powershell
git add src/lib.rs src/setupapi.rs tests/setupapi_parser.rs tests/fixtures/setupapi-lowercase.log
git commit -m "fix: parse lowercase USB setup log entries"
```

---

### Task 3: 建立统一数据源状态

**Files:**
- Create: `src/app.rs`
- Modify: `src/lib.rs`
- Create: `tests/source_status.rs`

- [ ] **Step 1: 编写失败测试**

Create `tests/source_status.rs`:

```rust
use usb_device_history::app::{SourceState, SourceStatus};

#[test]
fn only_problem_states_mark_a_scan_partial() {
    assert!(!SourceStatus::new("注册表", SourceState::Available).is_partial());
    assert!(!SourceStatus::new("安装日志", SourceState::Empty).is_partial());
    assert!(!SourceStatus::new("IE 历史", SourceState::Unavailable).is_partial());
    assert!(SourceStatus::new("事件日志", SourceState::AccessDenied).is_partial());
    assert!(SourceStatus::new("浏览器数据库", SourceState::Corrupt).is_partial());
    assert!(SourceStatus::new("WMI", SourceState::Failed).is_partial());
}
```

- [ ] **Step 2: 运行测试并确认失败**

Run:

```powershell
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test --test source_status
```

Expected: FAIL，提示 `app` 模块不存在。

- [ ] **Step 3: 实现最小状态模型**

Create `src/app.rs`:

```rust
use chrono::{DateTime, Local};

use crate::device::UsbDevice;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceState {
    Available,
    Empty,
    Unavailable,
    AccessDenied,
    Corrupt,
    ClearedOrRotated,
    Failed,
}

#[derive(Debug, Clone)]
pub struct SourceStatus {
    pub name: &'static str,
    pub state: SourceState,
    pub detail: Option<String>,
}

impl SourceStatus {
    pub fn new(name: &'static str, state: SourceState) -> Self {
        Self { name, state, detail: None }
    }

    pub fn is_partial(&self) -> bool {
        matches!(
            self.state,
            SourceState::AccessDenied | SourceState::Corrupt | SourceState::Failed
        )
    }
}

#[derive(Debug, Clone)]
pub struct UsbScanReport {
    pub scanned_at: DateTime<Local>,
    pub devices: Vec<UsbDevice>,
    pub current_removable_drives: Vec<(String, Option<String>, Option<String>)>,
    pub sources: Vec<SourceStatus>,
}

impl UsbScanReport {
    pub fn is_partial(&self) -> bool {
        self.sources.iter().any(SourceStatus::is_partial)
    }
}
```

Modify `src/lib.rs`:

```rust
pub mod app;
pub mod device;
pub mod setupapi;
pub mod vendors;
```

- [ ] **Step 4: 运行状态测试**

Run:

```powershell
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test --test source_status
```

Expected: PASS.

- [ ] **Step 5: 提交**

```powershell
git add src/app.rs src/lib.rs tests/source_status.rs
git commit -m "feat: model collector availability"
```

---

### Task 4: 将现有 USB 采集改为同步、可复用入口

**Files:**
- Modify: `src/lib.rs`
- Modify: `src/registry.rs`
- Modify: `src/eventlog.rs`
- Modify: `src/mounted.rs`
- Modify: `src/wmi_query.rs`
- Modify: `src/device.rs`
- Modify: `src/main.rs`
- Modify: `Cargo.toml`

- [ ] **Step 1: 导出所有采集模块**

Set `src/lib.rs` module declarations to:

```rust
pub mod app;
pub mod device;
pub mod eventlog;
pub mod mounted;
pub mod registry;
pub mod setupapi;
pub mod vendors;
pub mod wmi_query;
```

- [ ] **Step 2: 移除无必要异步包装**

Apply these exact signature changes:

```rust
// src/registry.rs
fn collect_devices_from_path(category: &str, registry_path: &str) -> Vec<UsbDevice>
pub fn collect_devices() -> Vec<UsbDevice>

// src/eventlog.rs
pub fn get_install_timestamps() -> Result<HashMap<String, DateTime<Utc>>, String>

// src/mounted.rs
pub fn get_mounted_devices() -> Result<HashMap<String, String>, String>

// src/wmi_query.rs
pub fn get_removable_drives()
    -> Result<Vec<(String, Option<String>, Option<String>)>, String>
```

The bodies call the existing synchronous Win32/registry/WMI code directly. Preserve original Windows error text instead of printing from the collector.

- [ ] **Step 3: 移动设备去重与时间合并**

Add to `src/lib.rs`:

```rust
use std::collections::HashMap;

use app::{SourceState, SourceStatus, UsbScanReport};
use chrono::Local;
use device::UsbDevice;

pub fn collect_usb_report() -> UsbScanReport {
    let mut sources = Vec::new();
    let mut devices = registry::collect_devices();
    sources.push(SourceStatus::new(
        "USB 注册表",
        if devices.is_empty() { SourceState::Empty } else { SourceState::Available },
    ));

    match setupapi::parse_setupapi_log_sync() {
        Ok(times) => {
            apply_install_times(&mut devices, &times, "setupapi.dev.log");
            sources.push(SourceStatus::new(
                "setupapi.dev.log",
                if times.is_empty() { SourceState::Empty } else { SourceState::Available },
            ));
        }
        Err(error) => {
            let mut status = SourceStatus::new("setupapi.dev.log", map_io_error(&error));
            status.detail = Some(error.to_string());
            sources.push(status);
        }
    }

    match eventlog::get_install_timestamps() {
        Ok(times) => {
            apply_install_times(&mut devices, &times, "USB 事件日志");
            sources.push(SourceStatus::new(
                "USB 事件日志",
                if times.is_empty() { SourceState::Empty } else { SourceState::Available },
            ));
        }
        Err(error) => {
            let mut status = SourceStatus::new("USB 事件日志", SourceState::Failed);
            status.detail = Some(error);
            sources.push(status);
        }
    }

    let current_removable_drives = match wmi_query::get_removable_drives() {
        Ok(drives) => {
            sources.push(SourceStatus::new(
                "WMI 当前可移动盘",
                if drives.is_empty() { SourceState::Empty } else { SourceState::Available },
            ));
            drives
        }
        Err(error) => {
            let mut status = SourceStatus::new("WMI 当前可移动盘", SourceState::Failed);
            status.detail = Some(error);
            sources.push(status);
            Vec::new()
        }
    };

    match mounted::get_mounted_devices() {
        Ok(mounted) => sources.push(SourceStatus::new(
            "MountedDevices",
            if mounted.is_empty() { SourceState::Empty } else { SourceState::Available },
        )),
        Err(error) => {
            let mut status = SourceStatus::new("MountedDevices", SourceState::Failed);
            status.detail = Some(error);
            sources.push(status);
        }
    }

    UsbScanReport {
        scanned_at: Local::now(),
        devices: normalize_devices(devices),
        current_removable_drives,
        sources,
    }
}
```

Add these helpers to `src/lib.rs`:

```rust
fn apply_install_times(
    devices: &mut [UsbDevice],
    timestamps: &HashMap<String, chrono::DateTime<chrono::Utc>>,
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

fn map_io_error(error: &std::io::Error) -> SourceState {
    if error.kind() == std::io::ErrorKind::PermissionDenied {
        SourceState::AccessDenied
    } else if error.kind() == std::io::ErrorKind::NotFound {
        SourceState::Unavailable
    } else {
        SourceState::Failed
    }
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
    if name.contains("Mass Storage")
        || (name.contains("USB Device") && name.len() < 20)
    {
        1
    } else {
        name.len()
    }
}

fn normalize_devices(devices: Vec<UsbDevice>) -> Vec<UsbDevice> {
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
            if remove == index {
                break;
            }
        }
        index += 1;
    }
    result
}
```

- [ ] **Step 4: 清理终端职责**

In `src/device.rs`:

- remove `colored` imports;
- replace emoji category labels with Chinese labels: `存储设备`、`输入设备`、`音频设备`、`移动设备`、`USB 集线器`、`其他设备`;
- add `display_name(&self) -> &str`;
- add `pub install_time_source: Option<&'static str>` to `UsbDevice` and initialize it to `None`;
- remove the `Display` implementation after UI no longer calls it.

- [ ] **Step 5: 先替换命令行入口以保持每次提交可构建**

Replace `src/main.rs` with:

```rust
fn main() {
    let report = usb_device_history::collect_usb_report();
    println!("USB devices found: {}", report.devices.len());
    if report.is_partial() {
        println!("Some data sources could not be read.");
    }
}
```

- [ ] **Step 6: 删除异步依赖**

Remove from `Cargo.toml`:

```toml
colored = "2.1"
tokio = { version = "1", features = ["full"] }
futures = "0.3"
```

- [ ] **Step 7: 运行格式和回归**

Run:

```powershell
& "$env:USERPROFILE\.cargo\bin\cargo.exe" fmt --all -- --check
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test --locked
```

Expected: 格式检查和全部测试通过。

- [ ] **Step 8: 提交**

```powershell
git add Cargo.toml Cargo.lock src
git commit -m "refactor: expose synchronous USB scan report"
```

---

### Task 5: 实现最小 Win32 中文主窗口

**Files:**
- Modify: `Cargo.toml`
- Create: `src/ui.rs`
- Modify: `src/main.rs`
- Modify: `src/lib.rs`

- [ ] **Step 1: 增加现有 windows crate 的 UI features**

Set the `windows` features in `Cargo.toml` to:

```toml
[dependencies.windows]
version = "0.58"
features = [
    "Win32_Foundation",
    "Win32_Graphics_Gdi",
    "Win32_System_Com",
    "Win32_System_EventLog",
    "Win32_System_LibraryLoader",
    "Win32_System_SystemServices",
    "Win32_UI_Controls",
    "Win32_UI_HiDpi",
    "Win32_UI_Shell",
    "Win32_UI_WindowsAndMessaging",
]
```

- [ ] **Step 2: 创建窗口入口**

Create `src/ui.rs` with:

```rust
use windows::core::{w, Result};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{InitCommonControlsEx, INITCOMMONCONTROLSEX, ICC_LISTVIEW_CLASSES};
use windows::Win32::UI::HiDpi::SetProcessDPIAware;
use windows::Win32::UI::WindowsAndMessaging::*;

const WINDOW_CLASS: windows::core::PCWSTR = w!("LocalHistoryViewerWindow");

pub fn run() -> Result<()> {
    unsafe {
        let _ = SetProcessDPIAware();
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES,
        })
        .ok()?;

        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hInstance: instance.into(),
            lpszClassName: WINDOW_CLASS,
            lpfnWndProc: Some(window_proc),
            hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize),
            ..Default::default()
        };
        RegisterClassW(&class);

        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            WINDOW_CLASS,
            w!("本机历史记录查看器"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            960,
            640,
            None,
            None,
            instance,
            None,
        )?;

        ShowWindow(window, SW_SHOW);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).into() {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
```

- [ ] **Step 3: 切换 GUI 入口**

Replace `src/main.rs` with:

```rust
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> windows::core::Result<()> {
    usb_device_history::ui::run()
}
```

Add to `src/lib.rs`:

```rust
pub mod ui;
```

- [ ] **Step 4: 构建并人工冒烟**

Run:

```powershell
& "$env:USERPROFILE\.cargo\bin\cargo.exe" run
```

Expected: 出现标题为“本机历史记录查看器”的 960×640 原生窗口，关闭后进程退出。

- [ ] **Step 5: 复验 Win7 两个目标**

Run:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-win7.ps1 -Architecture all
```

Expected: x86/x64 均构建成功。

- [ ] **Step 6: 提交**

```powershell
git add Cargo.toml Cargo.lock src/lib.rs src/main.rs src/ui.rs
git commit -m "feat: add native Windows desktop shell"
```

---

### Task 6: 实现 USB 页面和后台扫描

**Files:**
- Modify: `src/ui.rs`

- [ ] **Step 1: 创建固定控件**

In `WM_CREATE`, create:

- left navigation list with `概览`、`USB 记录`、`网络记录`、`浏览器记录`、`数据源说明`;
- `重新扫描` button;
- read-only status text;
- report-style `WC_LISTVIEWW` with columns `类别`、`设备名称`、`VID:PID`、`序列号`、`厂商`、`安装时间`、`来源`.

Store HWND values and `Option<UsbScanReport>` in one `WindowState` allocated at `WM_NCCREATE` and released at `WM_NCDESTROY`.

- [ ] **Step 2: 使用标准线程扫描**

Define:

```rust
const WM_SCAN_COMPLETE: u32 = WM_APP + 1;

fn start_scan(window: HWND, sender: std::sync::mpsc::Sender<UsbScanReport>) {
    std::thread::spawn(move || {
        let report = crate::collect_usb_report();
        let _ = sender.send(report);
        unsafe {
            let _ = PostMessageW(window, WM_SCAN_COMPLETE, WPARAM(0), LPARAM(0));
        }
    });
}
```

`重新扫描` disables itself before starting. `WM_SCAN_COMPLETE` calls `try_recv`, updates table/status, then enables the button.

- [ ] **Step 3: 填充列表**

For each normalized device:

- convert Rust strings to nul-terminated UTF-16;
- insert the first column with `LVM_INSERTITEMW`;
- set remaining columns with `LVM_SETITEMTEXTW`;
- empty install time displays `未知`;
- 来源列显示 `device.install_time_source.unwrap_or("USB 注册表")`;
- no field is replaced with inferred data.

状态栏另外列出 WMI 确认的当前可移动盘盘符。第一阶段不把盘符强行关联到某个历史序列号；只有后续取得可靠设备实例映射后才填“当前连接”字段。

- [ ] **Step 4: 显示部分数据状态**

If `report.is_partial()`:

```text
部分数据未能读取；请打开“数据源说明”查看原因。
```

Otherwise:

```text
扫描完成：共发现 N 个 USB 设备。
```

Do not automatically request elevation. The administrator button is added only after normal scan proves an access-denied source.

- [ ] **Step 5: 当前系统冒烟**

Run:

```powershell
& "$env:USERPROFILE\.cargo\bin\cargo.exe" run
```

Expected:

- 窗口立即显示；
- 扫描期间窗口可拖动；
- 完成后显示 USB 记录；
- 本机已知的 SanDisk 等设备名称与原 CLI 结果一致；
- setupapi 来源不再固定显示 0 条。

- [ ] **Step 6: 回归**

Run:

```powershell
& "$env:USERPROFILE\.cargo\bin\cargo.exe" fmt --all -- --check
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test --locked
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-win7.ps1 -Architecture all
```

Expected: 全部通过。

- [ ] **Step 7: 提交**

```powershell
git add src/ui.rs
git commit -m "feat: show USB history in native UI"
```

---

### Task 7: Win7 实机门禁、说明和第一阶段交付

**Files:**
- Modify: `README.md`
- Create: `docs/compatibility/win7-usb-smoke-test.md`

- [ ] **Step 1: 检查 EXE 架构和导入**

Run in a Visual Studio developer shell:

```powershell
dumpbin /headers target\x86_64-win7-windows-msvc\release\usb-device-history.exe
dumpbin /imports target\x86_64-win7-windows-msvc\release\usb-device-history.exe
dumpbin /headers target\i686-win7-windows-msvc\release\usb-device-history.exe
dumpbin /imports target\i686-win7-windows-msvc\release\usb-device-history.exe
```

Expected: x64 显示 `machine (x64)`，x86 显示 `machine (x86)`；导入表没有本项目直接调用的 Windows 8/10 专用 API。

- [ ] **Step 2: 执行 Win7 SP1 冒烟清单**

On clean Windows 7 SP1 x86 and x64 VMs:

1. 普通用户双击 EXE；
2. 窗口 10 秒内出现；
3. 点击“重新扫描”；
4. USB 表格出现或明确显示空数据；
5. 插入一个 U 盘后重新扫描；
6. 状态栏的当前可移动盘列表出现该盘符；
7. 关闭窗口；
8. 任务管理器中无残留进程；
9. 程序目录没有新增数据库或配置文件；
10. `%TEMP%` 没有本程序遗留目录。

- [ ] **Step 3: 保存兼容证据**

After both VM checks pass, run:

```powershell
Get-FileHash target\i686-win7-windows-msvc\release\usb-device-history.exe -Algorithm SHA256
Get-FileHash target\x86_64-win7-windows-msvc\release\usb-device-history.exe -Algorithm SHA256
Get-Date -Format yyyy-MM-dd
```

Use `apply_patch` to create `docs/compatibility/win7-usb-smoke-test.md` with the exact two hashes and date printed above. The document must contain this heading and columns:

```markdown
# Win7 USB Viewer Smoke Test

| 系统 | 架构 | EXE SHA-256 | 启动 | 扫描 | 退出 | 测试日期 |
|---|---|---|---|---|---|---|
```

Add one x86 and one x64 row. Set each result to `PASS` only after completing Step 2; otherwise stop and report the failed check instead of creating the evidence document.

- [ ] **Step 4: 在 README 底部追加本次修改**

Append:

```markdown
## 2026-07-24：原生图形界面与 Windows 7 支持

- 增加中文 Win32 原生界面和 USB 历史表格；
- 修复 `setupapi.dev.log` 中小写 USB 设备路径无法识别的问题；
- 数据源分别显示成功、空数据、权限不足或读取失败；
- 扫描只读取本机现有记录，不安装服务、不后台监控、不上传数据；
- 提供 Windows 7 SP1 至 Windows 11 的 x86/x64 便携构建。

浏览器和网络历史将在后续阶段加入。部分事件日志需要管理员权限；程序不会自动提权。
```

- [ ] **Step 5: 最终验证**

Run:

```powershell
& "$env:USERPROFILE\.cargo\bin\cargo.exe" fmt --all -- --check
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test --locked
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-win7.ps1 -Architecture all
git diff --check
git status --short
```

Expected: 格式、测试、双架构构建全部通过；只有计划内文件发生变化。

- [ ] **Step 6: 提交**

```powershell
git add README.md docs/compatibility/win7-usb-smoke-test.md
git commit -m "docs: record Windows 7 USB compatibility"
```

---

## 第一阶段完成条件

- Win7 SP1 x86/x64 实机门禁通过；
- 小写 setupapi 日志回归测试通过；
- USB 扫描在后台执行，窗口不冻结；
- 表格显示设备、时间和数据源状态；
- 普通权限失败不会阻止其他数据源；
- README 和兼容证据已更新；
- 没有网络、浏览器或导出方面的提前实现。

第一阶段完成后分别编写并执行：

1. `Windows 网络事件历史实施计划`；
2. `IE/Chromium/Firefox 浏览历史实施计划`；
3. `最终便携打包与全矩阵验证计划`。
