#[test]
fn browser_scan_configures_both_360_history_roots() {
    let source = include_str!("../src/browser/mod.rs");
    for expected in [
        "360安全浏览器",
        r"360se6\User Data",
        "360极速浏览器",
        r"360Chrome\Chrome\User Data",
    ] {
        assert!(source.contains(expected), "缺少 360 浏览器来源：{expected}");
    }
}
