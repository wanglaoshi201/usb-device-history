# Win7 IE 与 360 浏览器历史修复设计

## 问题与证据

- 后台扫描线程先执行 `system_info::collect_system_info`。该入口通过 `wmi 0.13.4` 的
  `COMLibrary::new` 把线程初始化为 MTA。
- `wmi 0.13.4` 明确不在 `COMLibrary` 释放时调用 `CoUninitialize`，所以该线程在后续
  扫描阶段仍是 MTA。
- IE URL History 和近期快捷方式采集器都请求 STA，因而返回
  `RPC_E_CHANGED_MODE (0x80010106)`。
- 当前浏览器聚合器只配置 IE、Chrome、Edge 和 Firefox，没有 360 浏览器的数据目录。

## 采用方案

1. 在现有 `wmi_query` 模块提供一个仅供本 crate 使用的闭包入口。它负责建立
   `WMIConnection`，并在连接释放后恰好调用一次 `CoUninitialize`。
2. 系统信息、当前可移动盘和 QFE 补丁三个 WMI 调用统一经过该入口。Windows Update
   WUA 已自行成对管理 COM，不改变其行为。
3. 浏览器聚合器继续复用现有 Chromium SQLite 读取器，增加两个普通安装位置：
   - 360安全浏览器：`%APPDATA%\360se6\User Data`
   - 360极速浏览器：`%APPDATA%\360Chrome\Chrome\User Data`
4. 不增加依赖，不读取云同步数据，不猜测自定义 `--user-data-dir`。数据库不存在时仍按
   “系统未提供”展示；无痕模式、已清理记录和未写入历史的失败访问仍无法恢复。

## 验收边界

- 在独立线程依次运行三个 WMI 采集器后，STA 初始化均能成功。
- 360 两个目录均出现在浏览器来源配置中，并沿用 Chromium 的 URL、标题、时间和域名解析。
- 全部测试、格式检查、Win7 x86/x64 专用构建和 PE 禁止导入检查通过。
- 发布物升级到 v1.2.2，包含 x86/x64 EXE、README、LICENSE 和 SHA256SUMS。
- Win7 编译及 PE 静态检查不替代 Win7 真机复测；用户提供的 Win7 机器仍需验证 IE 和
  实际安装的 360 浏览器记录。
