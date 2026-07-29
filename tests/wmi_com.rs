use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};

fn scan_system_info() {
    let _ = usb_device_history::system_info::collect_system_info();
}

fn scan_removable_drives() {
    let _ = usb_device_history::wmi_query::get_removable_drives();
}

fn scan_windows_updates() {
    let _ = usb_device_history::windows_update::collect_windows_updates();
}

/// 每个真实 WMI 入口都放在新线程中验证，避免某个失败用例残留的 COM 状态污染下一个用例。
fn assert_sta_available_after(scan: fn()) {
    std::thread::spawn(move || {
        scan();
        let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        initialized.ok().expect("WMI 采集结束后线程仍被固定为 MTA");
        unsafe { CoUninitialize() };
    })
    .join()
    .expect("COM 回归线程异常退出");
}

#[test]
fn wmi_collectors_restore_the_thread_com_mode() {
    for scan in [
        scan_system_info as fn(),
        scan_removable_drives,
        scan_windows_updates,
    ] {
        assert_sta_available_after(scan);
    }
}
