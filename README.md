# 本机历史记录查看器

一个中文、免安装、只读的 Windows 桌面程序，用于查看当前电脑已有的 USB、网络和浏览器历史。程序不安装服务、不常驻监控、不创建记录数据库，也不会把数据发送到网络。

## 功能

- USB 设备历史：设备名称、类别、VID/PID、序列号、厂商、安装时间和来源；
- 网络历史：WLAN 连接/断开/失败、NetworkProfile 连接记录、NLA 网络识别失败；
- 浏览器历史：Internet Explorer、Chrome、Edge、Firefox 的访问时间、标题、域名和完整 URL；
- 统一搜索与日期范围筛选，日期格式为 `YYYY-MM-DD`；
- 点击表头排序；
- 数据源状态分别显示“可用”“未发现记录”“系统未提供”“权限不足”“读取失败”；
- 普通权限优先扫描，只有确实遇到权限不足时才显示“管理员重扫”。

浏览器页面不读取或显示下载记录。Chrome、Edge 和 Firefox 运行时，程序会把历史数据库及 WAL/SHM 辅助文件复制到进程专属临时目录后只读查询；扫描结束会删除副本，删除失败会明确显示，异常退出遗留目录会在下次启动时再次清理。

## 证据边界

- 浏览器历史表示浏览器曾把地址写入历史，不能单独证明网页已经成功加载；
- 断网或页面未连上时是否留下历史，取决于浏览器、导航阶段和是否已提交该地址，因此可能有记录，也可能没有；
- USB 页面展示注册表设备库存和可归属的安装时间，并非系统完整保存的每次插入/拔出流水；缺少可靠来源时不会补造插拔时间；
- USB 事件日志每个通道最多读取最新 5000 条候选事件；达到上限会显示结果不完整，不会把截断数据当作全部历史；
- 同 VID/PID 存在多只设备时，只归入能匹配序列号的安装时间；只有型号在本次列表中唯一时才使用 VID/PID 级回退；
- 运行中的 Chromium/Firefox 数据库副本不是原子取证快照，扫描瞬间仍在变化的极近期记录可能遗漏；
- 已清理、被覆盖、无痕模式或从未落盘的数据无法通过本程序恢复；
- NetworkProfile 通道不总是提供可靠介质类型，因此程序使用“有线/系统网络”，避免把 VPN 或无线记录误报为有线；
- 时间缺失时保持“未记录”，不会使用当前时间补齐。

## 系统与使用

- 支持目标：Windows 7 SP1 至 Windows 11；
- 分别提供 x86 和 x64 便携版，32 位 Windows 使用 x86，64 位 Windows 使用 x64；
- IE 8–11 使用 Windows URL History COM；Chromium 系浏览器和 Firefox 读取当前登录用户可访问的历史数据库；
- 双击 EXE 后等待后台扫描完成，通过左侧按钮切换页面；
- 选择任意一行可在下方查看完整字段、原始来源和对应判读提示；
- 搜索可匹配设备名、SSID、标题、域名、完整 URL 和来源；日期留空表示不限；
- 程序默认普通权限运行，不会自动触发 UAC。

## 开发与测试

常规检查：

```powershell
cargo fmt --all -- --check
cargo test --locked
```

Windows 7 x86/x64 构建需要 nightly 和 `rust-src`：

```powershell
rustup toolchain install nightly-2026-07-23 --component rust-src
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-win7.ps1 -Architecture all
```

生成便携发布包：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package-portable.ps1
```

发布物写入 `release`，包含 x86/x64 EXE、README、许可证、SHA-256 校验文件和 ZIP。

当前构建已通过 Windows 7 专用 Rust 目标的 x86/x64 编译，并检查 EXE 导入表未出现 `GetSystemTimePreciseAsFileTime`、`GetTempPath2W` 等 Windows 8/10 才提供的直接导入。Windows 7 SP1 虚拟机上的实际启动与扫描仍需在有对应测试环境时完成，不能用“编译通过”替代实机结论。

## 许可证

MIT License。

## 修改记录

### 2026-07-24

- 将原命令行 USB 扫描器改为原生 Unicode Win32 图形界面；
- 修复 `setupapi.dev.log` 小写 USB 设备 ID 无法匹配的问题；
- 增加数据源状态、后台扫描、管理员手动重扫和 Windows 7 x86/x64 构建链；
- 增加 USB、无线/有线网络、IE/Chrome/Edge/Firefox 浏览历史页面；
- 增加搜索、日期筛选、表头排序、浏览器虚拟列表和明确的判读提示；
- 增加浏览器锁定数据库副本读取、临时副本清理、自动测试和便携打包脚本。
- 修复 SetupAPI 本地时间被误当 UTC、同型号 USB 设备安装时间错误共享及跨型号设备错误合并；
- 不再吞掉注册表、浏览器目录、事件呈现与临时副本清理错误，并明确“读取失败不等于 0 条”；
- 将 USB 页面改为准确的“设备历史（非完整插拔日志）”，补充浏览器运行时副本和 Win7 实机验证边界；
- 固定 Windows 7 构建工具链为 `nightly-2026-07-23`。
- 修复通用 PnP 非 USB 事件误报失败和 WAL/SHM 元数据错误被忽略的问题；
- 增加逐源概览状态、单行完整详情和 USB 事件日志 5000 条/通道截断提示。
