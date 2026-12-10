//! Fixtures shared by the sync module tests.

use std::fs;
use std::path::Path;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use ranki_model::Settings;
use ranki_sync::MockResponse;

pub(super) fn settings(path: &Path) -> Settings {
    Settings {
        paths: ranki_model::DataPaths {
            collection: path.join("collection.anki2"),
            media_dir: path.join("collection.media"),
            sync_state: path.join("ranki-sync.json"),
        },
        sync: ranki_model::SyncSettings {
            enabled: true,
            ..ranki_model::SyncSettings::default()
        },
        ..Settings::default()
    }
}

fn now_secs() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    )
    .unwrap_or(0)
}

pub(super) fn meta(empty: bool) -> MockResponse {
    meta_with_media(empty, 0)
}

pub(super) fn meta_with_media(empty: bool, media_usn: i32) -> MockResponse {
    MockResponse::ok_json(&serde_json::json!({
        "mod": 1_700_000_000_000_i64,
        "scm": 1_700_000_000_000_i64,
        "usn": 7,
        "ts": now_secs(),
        "empty": empty,
        "media_usn": media_usn,
    }))
    .unwrap()
}

pub(super) fn login() -> MockResponse {
    MockResponse::ok_json(&serde_json::json!({"key": "cached-hkey"})).unwrap()
}

pub(super) fn seed_state(settings: &Settings) {
    let state = serde_json::json!({
        "version": 1,
        "endpoint": ranki_sync::DEFAULT_ENDPOINT,
        "host_key": "stored-hkey",
        "last_mod": null,
        "last_usn": 0,
        "last_media_usn": 0,
        "last_success": null,
        "failures": 0,
    });
    fs::write(settings.paths.sync_state.clone(), state.to_string()).unwrap();
}
