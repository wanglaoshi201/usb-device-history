//! 三类历史页面共享的搜索词和日期范围筛选。

use chrono::{DateTime, Local, NaiveDate, Utc};

use crate::browser::BrowserVisit;
use crate::device::UsbDevice;
use crate::network::NetworkEvent;
use crate::presentation::{browser_row_values, network_row_values, usb_row_values};

#[derive(Debug, Clone, Default)]
pub struct HistoryFilter {
    query: String,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
}

impl HistoryFilter {
    /// 日期为空表示不限制；非空日期必须使用 YYYY-MM-DD 且开始日不得晚于结束日。
    pub fn parse(query: &str, from: &str, to: &str) -> Result<Self, String> {
        let from = parse_date(from, "开始日期")?;
        let to = parse_date(to, "结束日期")?;
        if matches!((from, to), (Some(from), Some(to)) if from > to) {
            return Err("开始日期不能晚于结束日期。".to_string());
        }
        Ok(Self {
            query: query.trim().to_lowercase(),
            from,
            to,
        })
    }

    pub fn matches_usb(&self, device: &UsbDevice) -> bool {
        self.matches_text(&usb_row_values(device))
            && self.matches_date(device.install_time.as_ref())
    }

    pub fn matches_network(&self, event: &NetworkEvent) -> bool {
        self.matches_text(&network_row_values(event)) && self.matches_date(Some(&event.time))
    }

    pub fn matches_browser(&self, visit: &BrowserVisit) -> bool {
        self.matches_text(&browser_row_values(visit)) && self.matches_date(Some(&visit.time))
    }

    fn matches_text(&self, values: &[String; 7]) -> bool {
        self.query.is_empty()
            || values
                .iter()
                .any(|value| value.to_lowercase().contains(&self.query))
    }

    fn matches_date(&self, time: Option<&DateTime<Utc>>) -> bool {
        if self.from.is_none() && self.to.is_none() {
            return true;
        }
        let Some(date) = time.map(|value| value.with_timezone(&Local).date_naive()) else {
            return false;
        };
        self.from.is_none_or(|from| date >= from) && self.to.is_none_or(|to| date <= to)
    }
}

pub(crate) fn parse_date(value: &str, label: &str) -> Result<Option<NaiveDate>, String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map(Some)
        .map_err(|_| format!("{label}必须使用 YYYY-MM-DD 格式。"))
}
