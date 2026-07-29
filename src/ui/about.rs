/// 应用身份只在这里定义，窗口标题、关于页和测试均复用同一份事实。
pub(super) const APP_NAME: &str = "本机历史记录查看器";
pub(super) const APP_VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));
pub(super) const APP_AUTHOR: &str = "王森";
pub(super) const APP_UPDATED: &str = "2026-07-29";

pub(super) fn window_title() -> String {
    format!("{APP_NAME} {APP_VERSION}")
}

/// 关于页只解释已有功能和证据边界，不把系统痕迹描述成完整行为流水。
pub(super) fn about_text() -> String {
    format!(
        "{APP_NAME}\r\n版本：{APP_VERSION}\r\n作者：{APP_AUTHOR}\r\n更新日期：{APP_UPDATED}\r\n许可证：MIT License\r\n\r\n\
功能介绍\r\n• 计算机与硬件信息、系统安装时间、启动时间和运行时长\r\n• Windows Update 本地历史与 QFE 补丁清单\r\n• USB 设备痕迹、USB 设备类型、设备位置、制造商与证据时间线\r\n• 手机设备档案及关联历史证据\r\n• 蓝牙设备历史与扫描时实时状态\r\n• 有线与无线网络记录\r\n• IE、Chrome、Edge、Firefox、360安全浏览器、360极速浏览器访问记录；访问结果无法确认时明确标注\r\n• 按关键词、日期、动作和可信度搜索与筛选\r\n• 导出只读 PDF 报告及 SHA-256 防篡改校验\r\n\r\n\
只读原则\r\n本软件只读分析本机已有的 Windows 原生日志、注册表和浏览器数据库，不安装采集服务，也不建立持久化记录。\r\n\r\n\
证据边界\r\n系统留下的证据可能不完整，不能视为完整行为流水；设备安装、出现、挂载或快捷方式修改时间不能单独证明连接、断开或文件成功打开。浏览器历史和缓存不能证明网页成功连接，未连通点击不一定产生可恢复浏览历史。蓝牙连接状态仅是本次扫描快照。VID 注册厂商不等于产品品牌或芯片公司。\r\n\r\n\
兼容范围\r\nWindows 7 x86/x64 已完成编译和 PE 静态检查；未宣称 Windows 7 真机运行验证。"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_and_about_text_use_the_release_constants() {
        assert_eq!(APP_VERSION, "v1.2.2");
        assert_eq!(window_title(), "本机历史记录查看器 v1.2.2");

        let text = about_text();
        for expected in [APP_NAME, APP_VERSION, APP_AUTHOR, APP_UPDATED] {
            assert!(text.contains(expected));
        }
    }

    #[test]
    fn about_text_states_features_and_evidence_limits() {
        let text = about_text();
        for expected in [
            "USB 设备痕迹",
            "有线与无线网络记录",
            "IE、Chrome、Edge、Firefox、360安全浏览器、360极速浏览器",
            "只读",
            "证据可能不完整",
            "未连通点击不一定产生可恢复浏览历史",
            "未宣称 Windows 7 真机运行验证",
        ] {
            assert!(text.contains(expected), "缺少关于页说明：{expected}");
        }
    }
}
