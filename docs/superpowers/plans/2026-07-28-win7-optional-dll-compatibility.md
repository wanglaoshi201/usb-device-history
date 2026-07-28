# Win7 可选系统 DLL 兼容修复实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 消除 `bluetoothapis.dll` 缺失导致 Win7 在进入主程序前启动失败的问题，并让两个 Win7 发布架构自动拒绝当前已知的同类静态导入。

**Architecture:** 蓝牙历史注册表读取保持不变；实时蓝牙枚举移入独立子模块，通过 Kernel32 的 `LoadLibraryW`/`GetProcAddress` 按需解析七个函数，组件缺失时只降级该数据源。禁止项使用一个文本清单，同时供 Rust 回归测试和 Win7 构建脚本读取。

**Tech Stack:** Rust 2024、windows 0.58、Win32 Bluetooth/LibraryLoader、PowerShell、现有 Win7 build-std 工具链、GitHub CLI。

---

## 文件结构

- Create: `scripts/win7-forbidden-imports.txt` — Win7 发布物禁止出现的 ASCII 静态导入名称。
- Create: `src/bluetooth/native.rs` — 动态加载蓝牙 API，并完成实时无线电及设备枚举。
- Modify: `src/bluetooth.rs` — 保留公共模型、合并和 BTHPORT 历史，调用新的实时枚举子模块。
- Modify: `tests/app_identity.rs` — 对正式测试 EXE 执行禁止项回归检查。
- Modify: `scripts/build-win7.ps1` — 对实际 x86/x64 release EXE 执行同一清单检查。
- Modify: `Cargo.toml`, `Cargo.lock`, `build.rs`, `src/ui/about.rs`, `scripts/package-portable.ps1` — 更新 v1.2.1 身份。
- Modify: `README.md` — 在底部追加本次根因、降级行为和真机复测边界。

### Task 1: 建立会失败的 Win7 静态导入门禁

**Files:**
- Create: `scripts/win7-forbidden-imports.txt`
- Modify: `tests/app_identity.rs`

- [ ] **Step 1: 写入单一禁止项清单**

```text
# 会阻止部分 Win7 启动的可选 DLL 或高版本 Windows 直接导入。
bluetoothapis.dll
api-ms-win-core-winrt
RoOriginateErrorW
RoGetActivationFactory
GetSystemTimePreciseAsFileTime
GetTempPath2
WaitOnAddress
WakeByAddress
GetDpiForWindow
CreateFile2
GetOverlappedResultEx
```

- [ ] **Step 2: 将现有正式 EXE 检查改为读取清单**

在 `tests/app_identity.rs` 的 `windows_binary` 模块中复用现有二进制读取逻辑：

```rust
#[test]
fn built_executable_has_no_forbidden_win7_static_imports() {
    let executable =
        fs::read(env!("CARGO_BIN_EXE_usb-device-history")).expect("无法读取主程序");
    let forbidden = super::read_text("scripts/win7-forbidden-imports.txt");

    for name in forbidden
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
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
```

- [ ] **Step 3: 运行测试并确认当前版本失败**

Run:

```powershell
cargo test --locked --test app_identity built_executable_has_no_forbidden_win7_static_imports -- --exact
```

Expected: FAIL，明确报告 `bluetoothapis.dll`。

- [ ] **Step 4: 提交回归测试**

```powershell
git add scripts/win7-forbidden-imports.txt tests/app_identity.rs
git commit -m "test: reject optional Win7 startup imports"
```

### Task 2: 把蓝牙实时 API 改为按需加载

**Files:**
- Create: `src/bluetooth/native.rs`
- Modify: `src/bluetooth.rs`
- Test: `tests/app_identity.rs`
- Test: `tests/bluetooth.rs`

- [ ] **Step 1: 建立动态 API 表**

在 `src/bluetooth/native.rs` 定义七个准确的 Win32 函数指针和模块所有权：

```rust
type FindFirstRadio = unsafe extern "system" fn(
    *const BLUETOOTH_FIND_RADIO_PARAMS,
    *mut HANDLE,
) -> HBLUETOOTH_RADIO_FIND;
type FindNextRadio =
    unsafe extern "system" fn(HBLUETOOTH_RADIO_FIND, *mut HANDLE) -> BOOL;
type FindRadioClose = unsafe extern "system" fn(HBLUETOOTH_RADIO_FIND) -> BOOL;
type GetRadioInfo =
    unsafe extern "system" fn(HANDLE, *mut BLUETOOTH_RADIO_INFO) -> u32;
type FindFirstDevice = unsafe extern "system" fn(
    *const BLUETOOTH_DEVICE_SEARCH_PARAMS,
    *mut BLUETOOTH_DEVICE_INFO,
) -> HBLUETOOTH_DEVICE_FIND;
type FindNextDevice = unsafe extern "system" fn(
    HBLUETOOTH_DEVICE_FIND,
    *mut BLUETOOTH_DEVICE_INFO,
) -> BOOL;
type FindDeviceClose = unsafe extern "system" fn(HBLUETOOTH_DEVICE_FIND) -> BOOL;

struct OwnedModule(HMODULE);

impl Drop for OwnedModule {
    fn drop(&mut self) {
        let _ = unsafe { FreeLibrary(self.0) };
    }
}

struct BluetoothApi {
    _module: OwnedModule,
    find_first_radio: FindFirstRadio,
    find_next_radio: FindNextRadio,
    find_radio_close: FindRadioClose,
    get_radio_info: GetRadioInfo,
    find_first_device: FindFirstDevice,
    find_next_device: FindNextDevice,
    find_device_close: FindDeviceClose,
}
```

- [ ] **Step 2: 一次性加载 DLL 和完整函数集合**

`BluetoothApi::load` 使用 `w!("bluetoothapis.dll")` 保存 UTF-16 DLL 名称；函数名通过 `GetProcAddress` 解析。任一入口缺失就释放模块并返回 `NotFound`，禁止执行不完整 API 集合：

```rust
macro_rules! resolve {
    ($module:expr, $name:literal, $kind:ty) => {{
        let address = unsafe { GetProcAddress($module, s!($name)) }.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                concat!("蓝牙系统函数不可用：", $name),
            )
        })?;
        unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, $kind>(address) }
    }};
}

impl BluetoothApi {
    fn load() -> io::Result<Self> {
        let module = unsafe { LoadLibraryW(w!("bluetoothapis.dll")) }.map_err(|error| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("系统未提供蓝牙实时接口：{error}"),
            )
        })?;
        let module = OwnedModule(module);
        Ok(Self {
            find_first_radio: resolve!(module.0, "BluetoothFindFirstRadio", FindFirstRadio),
            find_next_radio: resolve!(module.0, "BluetoothFindNextRadio", FindNextRadio),
            find_radio_close: resolve!(module.0, "BluetoothFindRadioClose", FindRadioClose),
            get_radio_info: resolve!(module.0, "BluetoothGetRadioInfo", GetRadioInfo),
            find_first_device: resolve!(
                module.0,
                "BluetoothFindFirstDevice",
                FindFirstDevice
            ),
            find_next_device: resolve!(
                module.0,
                "BluetoothFindNextDevice",
                FindNextDevice
            ),
            find_device_close: resolve!(
                module.0,
                "BluetoothFindDeviceClose",
                FindDeviceClose
            ),
            _module: module,
        })
    }
}
```

- [ ] **Step 3: 迁移实时枚举并保留原有证据语义**

`collect_native_devices` 首先加载 API 表，所有查找句柄的 `Drop` 保存
`&BluetoothApi` 并调用对应函数指针。原有设备名称、类型、连接状态、记忆状态、
认证状态、最后发现时间、最后使用时间和去重规则保持不变：

```rust
pub(super) fn collect_native_devices() -> io::Result<Vec<BluetoothDevice>> {
    let api = BluetoothApi::load()?;
    let params = BLUETOOTH_FIND_RADIO_PARAMS {
        dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32,
    };
    let mut radio = HANDLE::default();
    let handle = unsafe { (api.find_first_radio)(&params, &mut radio) };
    if handle.0.is_null() {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_NO_MORE_ITEMS.0 as i32) {
            Err(io::Error::new(io::ErrorKind::NotFound, "未发现蓝牙无线电"))
        } else {
            Err(error)
        };
    }
    let find = RadioFind {
        handle,
        api: &api,
    };
    let mut devices = Vec::new();
    loop {
        let radio_handle = OwnedHandle(radio);
        collect_radio_devices(&api, radio_handle.0, &mut devices)?;
        radio = HANDLE::default();
        if !unsafe { (api.find_next_radio)(find.handle, &mut radio) }.as_bool() {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_NO_MORE_ITEMS.0 as i32) {
                break;
            }
            return Err(error);
        }
    }
    devices.sort_by(|left, right| left.address.cmp(&right.address));
    devices.dedup_by(|candidate, existing| {
        if existing.address != candidate.address {
            return false;
        }
        existing.connected |= candidate.connected;
        existing.remembered |= candidate.remembered;
        existing.authenticated |= candidate.authenticated;
        existing.last_seen = existing.last_seen.max(candidate.last_seen);
        existing.last_used = existing.last_used.max(candidate.last_used);
        true
    });
    Ok(devices)
}
```

`collect_radio_devices` 使用相同规则：`get_radio_info` 返回非零错误码时构造
`io::Error::from_raw_os_error`；首个设备句柄为空且错误为
`ERROR_NO_MORE_ITEMS` 时返回空结果；`find_next_device` 返回 false 时只把
`ERROR_NO_MORE_ITEMS` 当作正常结束。其他错误继续返回，不伪造空结果。

- [ ] **Step 4: 让父模块只负责合并历史与实时结果**

在 `src/bluetooth.rs` 增加：

```rust
mod native;
use native::collect_native_devices;
```

删除父模块中的 Bluetooth 函数静态导入、实时枚举函数和三个原 RAII 句柄；
保留 `system_time_to_local` 供子模块复用。

- [ ] **Step 5: 运行测试并确认门禁转绿**

Run:

```powershell
cargo fmt --all
cargo test --locked --test app_identity built_executable_has_no_forbidden_win7_static_imports -- --exact
cargo test --locked --test bluetooth
```

Expected: 全部 PASS；正式测试 EXE 不再含 ASCII `bluetoothapis.dll` 静态导入名。

- [ ] **Step 6: 提交根因修复**

```powershell
git add src/bluetooth.rs src/bluetooth/native.rs
git commit -m "fix: load Bluetooth APIs dynamically on Win7"
```

### Task 3: 将门禁接入双架构构建并更新 v1.2.1

**Files:**
- Modify: `scripts/build-win7.ps1`
- Modify: `Cargo.toml`
- Modify: `Cargo.lock`
- Modify: `build.rs`
- Modify: `src/ui/about.rs`
- Modify: `tests/app_identity.rs`
- Modify: `scripts/package-portable.ps1`
- Modify: `README.md`

- [ ] **Step 1: 让 Win7 构建检查实际目标 EXE**

在 `scripts/build-win7.ps1` 增加：

```powershell
function Assert-Win7CompatibleBinary {
    param([Parameter(Mandatory = $true)][string]$Path)

    $forbiddenPath = Join-Path $PSScriptRoot "win7-forbidden-imports.txt"
    $forbidden = Get-Content -LiteralPath $forbiddenPath |
        ForEach-Object { $_.Trim() } |
        Where-Object { $_ -and -not $_.StartsWith("#") }
    $binaryText = [System.Text.Encoding]::ASCII.GetString(
        [System.IO.File]::ReadAllBytes($Path)
    )
    foreach ($name in $forbidden) {
        if ($binaryText.IndexOf(
                $name,
                [System.StringComparison]::OrdinalIgnoreCase
            ) -ge 0) {
            throw "Win7 forbidden static import '$name' found in $Path"
        }
    }
}
```

每个目标构建成功后调用：

```powershell
$binary = Join-Path $PSScriptRoot "..\target\$target\release\usb-device-history.exe"
Assert-Win7CompatibleBinary -Path ([System.IO.Path]::GetFullPath($binary))
```

- [ ] **Step 2: 先把身份测试期望更新为 v1.2.1 并确认失败**

将 `tests/app_identity.rs` 中版本期望改为 `1.2.1`/`1.2.1.0`，
`src/ui/about.rs` 测试改为 `v1.2.1`，运行：

```powershell
cargo test --locked --test app_identity cargo_metadata_declares_release_identity -- --exact
```

Expected: FAIL，当前 Cargo 版本仍为 `1.2.0`。

- [ ] **Step 3: 更新统一发布身份**

- `Cargo.toml`: `version = "1.2.1"`，随后运行 `cargo check --locked` 前先执行
  `cargo check` 更新 `Cargo.lock`。
- `build.rs`: `FileVersion` 和 `ProductVersion` 均为 `1.2.1.0`。
- `src/ui/about.rs`: 更新日期为 `2026-07-28`，版本测试为 `v1.2.1`。
- `scripts/package-portable.ps1`: ZIP 名称使用 `v1.2.1`。

- [ ] **Step 4: 在 README 底部追加修复记录**

```markdown
### 2026-07-28 — v1.2.1 Windows 7 可选 DLL 启动修复

- 修复 v1.2.0 静态依赖 `bluetoothapis.dll`，导致缺少该可选系统组件的
  Windows 7 在进入主程序前无法启动的问题。
- 蓝牙实时接口改为按需加载；组件缺失时程序继续启动，实时来源显示不可用，
  BTHPORT 注册表中的已记忆设备历史仍可读取。
- Win7 x86/x64 构建现在自动检查同一禁止项清单，阻止蓝牙可选 DLL、WinRT
  及当前已知高版本 API 再次作为静态导入进入发布物。
- 编译和 PE 检查不能替代 Win7 真机验证；修复包仍需在问题机器复测启动、
  扫描、PDF 导出和退出。
```

- [ ] **Step 5: 执行完整验证**

Run:

```powershell
cargo fmt --all -- --check
cargo test --locked
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-win7.ps1 -Architecture all
```

Expected: 格式检查、全部测试、x86/x64 release 构建和内置禁止项门禁全部 PASS。

再使用 `dumpbin /dependents` 检查两个目标，Expected:
依赖列表均不含 `bluetoothapis.dll`。

- [ ] **Step 6: 生成便携包并核对内容及哈希**

Run:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package-portable.ps1
```

Expected: 生成 v1.2.1 ZIP，内含 x86/x64 EXE、README、LICENSE 和
`SHA256SUMS.txt`；ZIP 名称带当前提交短 SHA。

- [ ] **Step 7: 提交发布身份和门禁**

```powershell
git add scripts/build-win7.ps1 Cargo.toml Cargo.lock build.rs src/ui/about.rs `
    tests/app_identity.rs scripts/package-portable.ps1 README.md
git commit -m "chore: prepare v1.2.1 Win7 compatibility release"
```

### Task 4: 合并并发布 GitHub v1.2.1

**Files:**
- Verify: `release/本机历史记录查看器-v1.2.1-Win7至Win11-便携版-*.zip`

- [ ] **Step 1: 确认隔离分支干净并复核提交**

```powershell
git status --short --branch
git log -4 --oneline
```

Expected: 工作区无未提交源码改动，提交包含测试、修复和发布身份。

- [ ] **Step 2: 将隔离分支快进合并到 main 并推送**

```powershell
git -C D:\usb查看器 merge --ff-only codex/v1.2-evidence-expansion
git -C D:\usb查看器 push origin main
```

- [ ] **Step 3: 创建并推送 v1.2.1 标签**

```powershell
git -C D:\usb查看器 tag -a v1.2.1 -m "v1.2.1"
git -C D:\usb查看器 push origin v1.2.1
```

- [ ] **Step 4: 创建 GitHub Release 并上传唯一 ZIP**

```powershell
$archive = Get-ChildItem -LiteralPath D:\usb查看器\release `
    -Filter '本机历史记录查看器-v1.2.1-Win7至Win11-便携版-*.zip' |
    Sort-Object LastWriteTime -Descending |
    Select-Object -First 1
gh release create v1.2.1 $archive.FullName `
    --repo wanglaoshi201/usb-device-history `
    --title "本机历史记录查看器 v1.2.1" `
    --notes "修复 Win7 缺少 bluetoothapis.dll 时主程序无法启动的问题。蓝牙实时接口缺失时改为安全降级，BTHPORT 历史继续可用；Win7 x86/x64 发布物新增静态导入门禁。"
```

- [ ] **Step 5: 核对远端发布**

```powershell
gh release view v1.2.1 --repo wanglaoshi201/usb-device-history
git -C D:\usb查看器 status --short --branch
```

Expected: Release、标签和 main 指向同一提交，资产仅包含最终 v1.2.1 ZIP。
