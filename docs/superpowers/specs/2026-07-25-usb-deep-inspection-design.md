# USB 深度检查设计说明

## 1. 目标

在现有“本机历史记录查看器”基础上增加 USB 深度检查。程序继续保持中文、免安装、只读、无后台服务、无结果落库，并支持 Windows 7 SP1 至 Windows 11 的 x86/x64 环境。

本阶段同时提供：

- 设备档案：汇总同一物理设备在不同系统来源中的标识和时间；
- 使用时间线：尽可能还原安装、连接、断开、挂载、访问等不同性质的痕迹；
- 未关联证据：保留无法可靠归入具体设备的记录；
- 证据解释：每条记录显示来源、关联依据和可信度。

程序分析的是 Windows 已经存在的痕迹，不承诺恢复系统从未记录、已经覆盖或已经彻底清除的插拔行为。

## 2. 已确认的范围

- 采用“证据记录 → 设备关联 → 设备档案/时间线”三层结构；
- 不扫描物理磁盘未分配空间；
- 同时显示设备首次/最后痕迹和尽可能完整的插拔时间线；
- 普通模式读取当前用户及普通权限可访问的系统来源；
- 用户主动点击管理员扫描后，才读取本机其他用户可访问的痕迹；
- 允许显示通过盘符、卷标、快捷方式等得到的间接证据，但必须标注“可能关联”和具体依据；
- 继续保持不联网、不遥测、不保存扫描结果。

## 3. 本阶段不做

- 未分配空间和扇区扫描；
- 卷影副本、系统还原点和 VSS；
- `Windows.old` 或离线 Windows 镜像；
- 删除文件恢复；
- 实时 USB 监控或自行记录新的插拔行为；
- 扫描结果数据库、归档、导出和正式取证报告；
- 远程扫描、多机管理和集中上报。

## 4. 总体架构

```text
只读采集器
  ├─ 系统注册表 USB/USBSTOR/设备接口/挂载痕迹
  ├─ SetupAPI 设备安装文本日志
  ├─ Kernel-PnP、DriverFrameworks 等现有事件日志
  └─ 当前用户或管理员可访问用户的 MountPoints2、近期快捷方式等痕迹
                         │
                         ▼
UsbEvidenceRecord 原始证据记录
                         │
                         ▼
IdentityCorrelator 设备关联引擎
                         │
            ┌────────────┴────────────┐
            ▼                         ▼
UsbDeviceProfile                UsbTimelineEvent
设备档案                         使用时间线
            └────────────┬────────────┘
                         ▼
                未关联证据和来源状态
```

采集器只负责把原始来源转换为统一证据，不直接判断两条记录是否属于同一设备。关联引擎集中执行身份归一化和可信度规则，避免各采集器分别作出不一致推断。

## 5. 数据模型

### 5.1 原始证据 `UsbEvidenceRecord`

每条记录包含：

- 证据编号；
- 动作类型：`Installed`、`Connected`、`Disconnected`、`Mounted`、`ShellAccess`、`Seen`；
- 原始时间和统一 UTC 时间；时间不存在时保持为空；
- VID、PID、序列号、设备实例路径、容器标识；
- 存储设备标识、卷 GUID、盘符和卷标；
- 用户 SID、用户显示名称；
- 来源名称、文件路径或事件通道、事件 ID/记录 ID；
- 用于界面解释的原始字段摘要；
- 采集状态和解析警告。

“安装”与“插入”是不同动作，不能互相替代。缺少断开记录时不自动生成断开时间。

### 5.2 设备档案 `UsbDeviceProfile`

设备档案包含：

- 稳定的本次扫描内设备编号；
- 设备名称、类别和厂商；
- VID/PID、有效序列号及其他实例标识；
- 首次痕迹、最后痕迹；
- 当前状态：已连接、未连接或未知；
- 关联证据数量；
- 最高可信度和冲突提示。

本次扫描内编号只用于界面关联，不写入磁盘，也不作为跨机器的永久身份。

### 5.3 时间线 `UsbTimelineEvent`

时间线引用原始证据和设备档案，并增加：

- 关联可信度；
- 关联依据；
- 是否存在冲突；
- 可选的配对事件。

只有明确属于同一设备，且连接与断开顺序合理时，才计算使用时长。

## 6. 只读数据源

### 6.1 系统级来源

- `HKLM\SYSTEM\CurrentControlSet\Enum\USB`；
- `HKLM\SYSTEM\CurrentControlSet\Enum\USBSTOR`；
- `HKLM\SYSTEM\MountedDevices`；
- `HKLM\SYSTEM\CurrentControlSet\Control\DeviceClasses` 中能匹配 USB 设备实例的接口项；
- `HKLM\SOFTWARE\Microsoft\Windows Portable Devices\Devices` 和 `HKLM\SYSTEM\CurrentControlSet\Enum\SWD\WPDBUSENUM`；分支不存在时标记为“系统未提供”；
- `%SystemRoot%\INF\setupapi.dev.log`，以及同目录中名称以 `setupapi.dev.log.` 开头的实际轮转副本；
- `System` 中的 Kernel-PnP 候选事件；
- `Microsoft-Windows-DriverFrameworks-UserMode/Operational` 等当前系统实际存在的设备事件通道。

事件通道和字段在不同 Windows 版本上可能不同。采集器必须先检测通道是否存在，再按提供程序、事件 ID 和设备实例字段解析；缺少通道属于“系统未提供”，不能显示为“无记录”。

SetupAPI 只证明设备或驱动安装操作，不能单独证明每一次插入或拔出。

### 6.2 用户级来源

- `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\MountPoints2`；
- 用户 `%APPDATA%\Microsoft\Windows\Recent` 中的 `.lnk` 快捷方式元数据。

普通模式只处理当前用户。管理员模式枚举本机用户配置目录，并使用 Windows Vista 起提供的 `RegLoadAppKeyW(KEY_READ)` 顺序读取各用户 `NTUSER.DAT`；Windows 7 同一进程一次只加载一个应用配置单元，关闭全部句柄后再处理下一用户。该方式不把配置单元挂载到 `HKEY_USERS`。无法加载或读取的配置单元只记录独立错误，不修改用户配置文件。

快捷方式通过 `IPersistFile::Load` 和 `IShellLinkW::GetPath` 读取已有字段，不调用可能查找目标或更新快捷方式的 `IShellLink::Resolve`。

## 7. 设备关联与可信度

### 7.1 标识归一化

- VID/PID 统一大写四位十六进制；
- 序列号去除显示性空白但保留原始值；
- 识别 Windows 生成的非唯一实例串和常见占位序列号；
- 设备实例路径、卷 GUID、容器标识使用不区分大小写的规范形式；
- 盘符不能作为稳定设备身份。

### 7.2 关联等级

**已确认**

- 事件本身包含明确的设备实例、时间和动作；
- 或同一来源提供可验证的稳定设备标识。

**高可信**

- VID/PID 与有效、非占位序列号完全一致；
- 或两个独立来源通过稳定设备实例/卷标识互相印证。

**间接证据**

- 只能通过卷标、盘符、快捷方式路径或相近时间关联；
- 界面必须显示“可能关联”，不能参与确定性使用时长计算。

**无法关联**

- 存在证据但没有足够标识；
- 保留在“未关联证据”页，不强行合并。

### 7.3 冲突和去重

- 相同 VID/PID、不同有效序列号的记录绝不合并；
- 不同 VID/PID 即使短序列号相同也不合并；
- 来源、事件记录 ID、设备标识和时间完全相同的记录可去重；
- 两个来源给出冲突时间时均保留，并显示冲突；
- 不使用当前时间补齐缺失时间。

## 8. 界面

USB 页面使用 Windows 7 可用的原生标签控件，包含：

### 8.1 设备档案

列出名称、VID/PID、序列号、首次痕迹、最后痕迹、证据数量、当前状态和最高可信度。

### 8.2 使用时间线

列出时间、动作、设备、用户、可信度和来源。支持按日期、动作、设备和可信度筛选。

### 8.3 未关联证据

列出无法可靠归属的时间、原始标识、用户、来源和原因。

选择任意记录后，详情区显示：

- 未截断的完整字段；
- 来源路径、日志通道、事件 ID/记录 ID；
- 关联到设备的规则和依据；
- 原始时间与本地时间；
- 可信度解释和冲突信息；
- “系统现有痕迹不代表完整插拔流水”的固定提示。

概览页增加确认、高可信、间接和未关联证据数量，同时继续显示每个数据源状态。

## 9. 权限、隐私和错误处理

- 所有源数据只读打开；
- 普通扫描不自动触发 UAC；
- 管理员扫描必须由用户主动点击；
- 管理员权限只扩大读取范围，不启用监控或写入；
- 各采集器相互独立，一个来源失败不阻止其他来源；
- 访问拒绝、来源不存在、来源为空、格式损坏和达到上限分别显示；
- 每个来源设置记录上限，达到上限时保留已读数据并标记结果不完整；
- 不输出 URL、序列号或用户痕迹到网络；
- 不创建扫描结果数据库或长期临时副本；
- 用户关闭窗口后，不再启动新的采集工作。

## 10. 性能

- 继续在后台线程扫描，Win32 UI 主线程只处理消息和渲染；
- 采集器按来源报告进度，界面显示当前阶段；
- 第一版保持顺序采集，避免引入线程池和复杂同步；
- 设备档案和时间线在内存中构建；
- 大型时间线使用现有虚拟列表方案；
- 所有排序、筛选和关联都必须有确定性的数量上限。

## 11. 测试

永久测试放在 `tests/`，覆盖：

- SetupAPI 安装事件与本地时区；
- 同 VID/PID、不同序列号不串联；
- 相同短序列号、空序列号和占位序列号；
- 直接设备实例关联与盘符/卷标间接关联；
- 连接和断开正确配对及错误顺序不配对；
- 通用 PnP 非 USB 事件正常跳过；
- 日志通道不存在、访问拒绝、损坏和截断；
- 当前用户和管理员全用户范围；
- 详情中的来源和可信度解释；
- Windows 7 x86/x64 编译和 PE 导入检查。

Windows 7 SP1 实机/虚拟机启动、扫描和退出仍是独立发布门禁，不能由编译通过代替。

## 12. 实施阶段

1. 新增统一证据、设备档案和时间线模型；
2. 将现有 USB 注册表、SetupAPI 和事件日志采集器转换为证据记录；
3. 增加设备接口、用户 MountPoints2 和快捷方式只读采集器；
4. 实现集中关联、冲突、可信度和时长配对规则；
5. 实现设备档案、时间线和未关联证据标签页；
6. 增加进度、来源状态、筛选和详情解释；
7. 完成自动测试、Win7 双架构构建、PE 检查和便携包。

## 13. 验收标准

1. 程序仍然免安装、无服务、无监控、无结果落库；
2. 每条时间线记录均能追溯到原始来源；
3. 安装、连接、断开、挂载和访问不混为同一动作；
4. 同型号多只设备不会共享模糊时间；
5. 间接证据明确显示“可能关联”和关联依据；
6. 无法关联的证据不会丢失或强行归入设备；
7. 普通模式不读取其他用户私有配置；
8. 管理员模式的额外读取范围和错误均可见；
9. 一个来源失败时其他结果仍可使用；
10. Windows 7 x86/x64 构建和禁用 API 导入检查通过；
11. README 底部记录新增功能、权限和证据边界。

## 14. 参考

- Microsoft Learn：SetupAPI Device Installation Log Entries  
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/setupapi-device-installation-log-entries
- Microsoft Learn：SetupAPI Text Logs  
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/setupapi-text-logs
- Microsoft Learn：Event ID 219 is logged when a device is plugged in  
  https://learn.microsoft.com/en-us/troubleshoot/windows-client/setup-upgrade-and-drivers/event-id-219-when-device-plugged-in-windows-system
- Microsoft Learn：Identifiers Generated by USBSTOR.SYS  
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/identifiers-generated-by-usbstor-sys
- Microsoft Learn：RegLoadAppKeyW  
  https://learn.microsoft.com/en-us/windows/win32/api/winreg/nf-winreg-regloadappkeyw
- Microsoft Learn：IShellLink  
  https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nn-shobjidl_core-ishelllinkw
