//! Internet Explorer URL History COM 读取。

use std::io;
use std::mem::size_of;

use chrono::{DateTime, Utc};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::CLSID_CUrlHistory;
use windows::Win32::Web::InternetExplorer::{IUrlHistoryStg2, STATURL, STATURLFLAG_ISCACHED};

use super::{BrowserRecordState, BrowserVisit, CacheEvidence, VisitOutcome, host_from_url};

const FILETIME_TO_UNIX_TICKS: u64 = 116_444_736_000_000_000;
const MAX_IE_VISITS: usize = 100_000;

/// 通过 Windows 自带 URL History COM 枚举当前用户的 IE 历史。
pub fn collect() -> io::Result<Vec<BrowserVisit>> {
    let result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    result
        .ok()
        .map_err(|error| io_error("无法初始化 IE 历史 COM", error))?;
    let _apartment = ComApartment;

    let history: IUrlHistoryStg2 = unsafe {
        CoCreateInstance(
            &CLSID_CUrlHistory,
            None::<&windows::core::IUnknown>,
            CLSCTX_INPROC_SERVER,
        )
    }
    .map_err(|error| io_error("系统未提供 IE URL History", error))?;
    let enumerator =
        unsafe { history.EnumUrls() }.map_err(|error| io_error("无法枚举 IE 历史", error))?;

    let mut visits = Vec::new();
    while visits.len() < MAX_IE_VISITS {
        let mut item = STATURL {
            cbSize: size_of::<STATURL>() as u32,
            ..Default::default()
        };
        let mut fetched = 0u32;
        unsafe { enumerator.Next(1, &mut item, &mut fetched) }
            .map_err(|error| io_error("读取 IE 历史失败", error))?;
        if fetched == 0 {
            break;
        }

        let url = string_and_free(item.pwcsUrl);
        let title = string_and_free(item.pwcsTitle);
        let Some(url) = url else {
            continue;
        };
        let Some(domain) = host_from_url(&url) else {
            continue;
        };
        let ticks = (u64::from(item.ftLastVisited.dwHighDateTime) << 32)
            | u64::from(item.ftLastVisited.dwLowDateTime);
        let Some(time) = filetime_ticks_to_utc(ticks) else {
            continue;
        };

        visits.push(BrowserVisit {
            time,
            browser: "Internet Explorer",
            profile: "当前用户".to_string(),
            title: title.filter(|value| !value.trim().is_empty()),
            domain: Some(domain),
            url,
            record_state: BrowserRecordState::HistoryRecorded,
            cache_evidence: if item.dwFlags & STATURLFLAG_ISCACHED != 0 {
                CacheEvidence::Present
            } else {
                CacheEvidence::Unknown
            },
            outcome: VisitOutcome::Unknown,
            source_path: None,
        });
    }
    Ok(visits)
}

/// 将 Windows FILETIME 的 100 纳秒计数转换为 UTC 时间。
pub fn filetime_ticks_to_utc(ticks: u64) -> Option<DateTime<Utc>> {
    let unix_ticks = ticks.checked_sub(FILETIME_TO_UNIX_TICKS)?;
    let seconds = (unix_ticks / 10_000_000) as i64;
    let nanoseconds = ((unix_ticks % 10_000_000) * 100) as u32;
    DateTime::from_timestamp(seconds, nanoseconds)
}

fn string_and_free(value: windows::core::PWSTR) -> Option<String> {
    if value.0.is_null() {
        return None;
    }
    let text = unsafe { value.to_string().ok() };
    unsafe { CoTaskMemFree(Some(value.0.cast())) };
    text
}

fn io_error(context: &str, error: windows::core::Error) -> io::Error {
    let kind = match error.code().0 as u32 {
        0x8007_2ee4 | 0x8004_0154 => io::ErrorKind::NotFound,
        0x8007_0005 => io::ErrorKind::PermissionDenied,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, format!("{context}: {error}"))
}

struct ComApartment;

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}
