# Win7 可选系统 DLL 兼容修复设计

## 问题与证据

v1.2.0 的 Win7 x86、x64 发布程序都在 PE 导入表中直接依赖
`bluetoothapis.dll`，并静态导入七个 Bluetooth Win32 函数。目标 Win7
缺少该 DLL 时，Windows 装载器会在进入 `main` 之前终止程序，因此用户即使
不查看蓝牙页面也无法启动软件。

上一次发布门禁只排除了已知的 WinRT 和高版本 Windows API 名称，没有检查
蓝牙这个可选功能 DLL。编译成功只能证明构建机具有对应导入库，不能证明目标
Win7 一定安装了该系统组件。

## 修复范围

1. 蓝牙实时枚举改为运行时按需加载 `bluetoothapis.dll` 和所需函数。
2. DLL 或任一函数不存在时，仅把“Windows 蓝牙 API（扫描时状态）”标记为
   不可用；程序继续启动，BTHPORT 注册表历史继续读取。
3. Win7 x86、x64 构建后自动检查发布程序，不允许再次静态导入
   `bluetoothapis.dll`、WinRT 或当前已知的 Windows 8/10 专属 API。
4. 审计当前发布物的全部直接依赖；保留 Win7 基础组件，移除当前唯一会因
   可选功能缺失而阻止启动的蓝牙 DLL 依赖。
5. 修复版版本号为 v1.2.1，更新 README 底部记录并重新发布便携包。

不随程序分发 Windows 系统 DLL，不删除蓝牙页面，也不把注册表记忆痕迹解释为
完整连接流水。

## 实现设计

蓝牙模块复用现有 Windows `LoadLibraryW`、`GetProcAddress` 和 `FreeLibrary`
能力，不增加第三方依赖。加载成功后把七个函数保存为明确签名的函数指针，
现有无线电、设备枚举及资源释放流程保持不变；加载失败统一转换为
`io::ErrorKind::NotFound`。

构建门禁复用现有 `scripts/build-win7.ps1`：每个目标完成 release 构建后，
直接检查对应 EXE 的导入名称。测试先证明当前 v1.2.0 因
`bluetoothapis.dll` 静态导入而失败，再实施动态加载，确保修复不是只修改
提示文字。

## 错误处理与界面

- 蓝牙 DLL 缺失：主程序正常启动，实时蓝牙来源显示“不可用”。
- 某个蓝牙函数缺失：按同一策略降级，不执行部分函数集合。
- BTHPORT 读取成功：历史设备仍展示。
- BTHPORT 也不可用：保留现有来源状态和证据边界说明。

界面布局不改动，只修正数据源状态；PDF 和导出沿用同一来源状态。

## 验收条件

1. 回归测试证明 Win7 发布程序不再静态依赖 `bluetoothapis.dll`。
2. `cargo fmt --all -- --check`、`cargo test --locked` 全部通过。
3. Win7 x86、x64 release 构建成功。
4. 两个 PE 导入表均不含蓝牙 DLL、WinRT 及既有高版本 API 禁止项。
5. 当前 Windows 上程序启动检查通过；Win7 真机最终启动结果仍由真实机器
   复测，不以编译通过代替。
6. v1.2.1 ZIP、SHA-256、Git 提交、标签和 GitHub Release 相互一致。
