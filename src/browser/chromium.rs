//! Chromium 历史数据库读取。

use std::path::Path;

use rusqlite::{Connection, OpenFlags};

use super::{
    BrowserRecordState, BrowserVisit, CacheEvidence, VisitOutcome, chromium_time_to_utc,
    host_from_url,
};

/// 只查询访问表，不读取 downloads 等下载相关表。
pub fn read_history_file(
    database: &Path,
    browser: &'static str,
    profile: &str,
) -> rusqlite::Result<Vec<BrowserVisit>> {
    let connection = Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let mut statement = connection.prepare(
        "
        SELECT urls.url, urls.title, visits.visit_time
        FROM visits
        JOIN urls ON urls.id = visits.url
        WHERE visits.visit_time IS NOT NULL
        ORDER BY visits.visit_time DESC
        LIMIT 100000
        ",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    let mut visits = Vec::new();
    for row in rows {
        let (url, title, raw_time) = row?;
        let Some(time) = chromium_time_to_utc(raw_time) else {
            continue;
        };
        visits.push(BrowserVisit {
            time,
            browser,
            profile: profile.to_string(),
            title: title.filter(|value| !value.trim().is_empty()),
            domain: host_from_url(&url),
            url,
            record_state: BrowserRecordState::HistoryRecorded,
            cache_evidence: CacheEvidence::Unknown,
            outcome: VisitOutcome::Unknown,
            source_path: Some(database.to_path_buf()),
        });
    }
    Ok(visits)
}
