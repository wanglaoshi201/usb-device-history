use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use usb_device_history::browser::{chromium, firefox};

fn temp_dir(name: &str) -> std::path::PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "local-history-viewer-test-{name}-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn reads_chromium_visits_without_download_rows() {
    let directory = temp_dir("chromium");
    let database = directory.join("History");
    let connection = Connection::open(&database).unwrap();
    connection
        .execute_batch(
            "
            CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT, title TEXT);
            CREATE TABLE visits (id INTEGER PRIMARY KEY, url INTEGER, visit_time INTEGER);
            CREATE TABLE downloads (id INTEGER PRIMARY KEY, target_path TEXT);
            INSERT INTO urls VALUES (1, 'https://example.com/path', '示例页面');
            INSERT INTO visits VALUES (1, 1, 13248400000000000);
            INSERT INTO downloads VALUES (1, 'C:\\secret.zip');
            ",
        )
        .unwrap();
    drop(connection);

    let visits = chromium::read_history_file(&database, "Chrome", "Default").unwrap();
    assert_eq!(visits.len(), 1);
    assert_eq!(visits[0].domain.as_deref(), Some("example.com"));
    assert_eq!(visits[0].title.as_deref(), Some("示例页面"));
    assert!(!visits[0].url.contains("secret.zip"));

    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn reads_firefox_places_visits() {
    let directory = temp_dir("firefox");
    let database = directory.join("places.sqlite");
    let connection = Connection::open(&database).unwrap();
    connection
        .execute_batch(
            "
            CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT, title TEXT);
            CREATE TABLE moz_historyvisits (
                id INTEGER PRIMARY KEY,
                place_id INTEGER,
                visit_date INTEGER
            );
            INSERT INTO moz_places VALUES (1, 'https://mozilla.example/docs', '文档');
            INSERT INTO moz_historyvisits VALUES (1, 1, 1602843600000000);
            ",
        )
        .unwrap();
    drop(connection);

    let visits = firefox::read_history_file(&database, "profile.default").unwrap();
    assert_eq!(visits.len(), 1);
    assert_eq!(visits[0].browser, "Firefox");
    assert_eq!(visits[0].profile, "profile.default");
    assert_eq!(visits[0].domain.as_deref(), Some("mozilla.example"));

    fs::remove_dir_all(directory).unwrap();
}
