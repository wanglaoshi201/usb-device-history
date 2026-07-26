use usb_device_history::app::SourceState;
use usb_device_history::system_info::{
    SystemInfoItem, collect_system_info, format_bytes, normalize_value,
};

#[test]
fn system_values_are_normalized_without_inventing_missing_data() {
    let item = SystemInfoItem::new("硬盘", "序列号", Some("  ABC123  ".to_string()));

    assert_eq!(item.group, "硬盘");
    assert_eq!(item.name, "序列号");
    assert_eq!(item.value, "ABC123");
    assert_eq!(normalize_value(Some("  ".to_string())), "未提供");
    assert_eq!(format_bytes(Some(16 * 1024 * 1024 * 1024)), "16.00 GB");
    assert_eq!(format_bytes(None), "未提供");
}

#[test]
fn system_items_keep_source_order_and_mac_text() {
    let items = [
        SystemInfoItem::new("操作系统", "名称", Some("Windows".to_string())),
        SystemInfoItem::new("网卡", "物理地址", Some("AA-BB-CC-DD-EE-FF".to_string())),
        SystemInfoItem::new("硬盘", "序列号", Some("DISK-001".to_string())),
    ];

    assert_eq!(
        items.iter().map(|item| item.group).collect::<Vec<_>>(),
        ["操作系统", "网卡", "硬盘"]
    );
    assert_eq!(items[1].value, "AA-BB-CC-DD-EE-FF");
}

#[test]
fn live_collection_always_explains_its_wmi_sources() {
    let report = collect_system_info();

    // 连接失败时有一条总状态；连接成功后八类查询各有一条状态。
    assert!(
        report.sources.len() == 1 || report.sources.len() == 8,
        "意外的数据源数量：{}",
        report.sources.len()
    );
    if report
        .sources
        .iter()
        .any(|source| source.state == SourceState::Available)
    {
        assert!(!report.items.is_empty(), "WMI 返回记录后没有生成可显示信息");
    }
}
