//! Firefox places.sqlite 读取。

use std::path::Path;

use rusqlite::{Connection, OpenFlags};

use super::{
    BrowserRecordState, BrowserVisit, CacheEvidence, VisitOutcome, firefox_time_to_utc,
    host_from_url,
};

/// 读取 Firefox 的页面访问表；不查询与下载相关的注释或附件表。
pub fn read_history_file(database: &Path, profile: &str) -> rusqlite::Result<Vec<BrowserVisit>> {
    let connection = Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let mut statement = connection.prepare(
        "
        SELECT moz_places.url, moz_places.title, moz_historyvisits.visit_date
        FROM moz_historyvisits
        JOIN moz_places ON moz_places.id = moz_historyvisits.place_id
        WHERE moz_historyvisits.visit_date IS NOT NULL
        ORDER BY moz_historyvisits.visit_date DESC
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
        let Some(time) = firefox_time_to_utc(raw_time) else {
            continue;
        };
        visits.push(BrowserVisit {
            time,
            browser: "Firefox",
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
