use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{Error, HRESULT, PCWSTR, Result, w};

/// 确保正式应用只在管理员进程中打开界面。
///
/// 返回 `true` 表示当前进程已经提升；返回 `false` 表示管理员子进程已启动，
/// 调用方应立即结束当前普通权限进程。UAC 被拒绝或启动失败时返回错误，不降级扫描。
pub fn ensure_administrator() -> Result<bool> {
    if unsafe { IsUserAnAdmin().as_bool() } {
        return Ok(true);
    }

    let executable = std::env::current_exe().map_err(Error::from)?;
    let executable = wide(&executable.to_string_lossy());
    let result = unsafe {
        ShellExecuteW(
            HWND::default(),
            w!("runas"),
            PCWSTR(executable.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        return Err(Error::new(
            HRESULT(0x80070005_u32 as i32),
            "未获得管理员权限，程序未启动。",
        ));
    }
    Ok(false)
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
