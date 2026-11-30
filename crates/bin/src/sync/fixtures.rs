//! Fixtures shared by the sync module tests.

use std::fs;
use std::path::Path;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use ranki_model::NewNote;
use ranki_model::Settings;
use ranki_model::Store;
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

pub(super) fn media_begin() -> MockResponse {
    MockResponse::ok_json(&serde_json::json!({
        "data": { "usn": 0, "sk": "cached-hkey" },
        "err": ""
    }))
    .unwrap()
}

pub(super) fn media_zip() -> MockResponse {
    const BYTES: &[u8] = &[
        80, 75, 3, 4, 20, 0, 0, 0, 0, 0, 66, 148, 125, 93, 197, 93, 206, 104,
        9, 0, 0, 0, 9, 0, 0, 0, 1, 0, 0, 0, 48, 110, 101, 119, 32, 109, 101,
        100, 105, 97, 80, 75, 3, 4, 20, 0, 0, 0, 0, 0, 66, 148, 125, 93, 243,
        72, 178, 254, 16, 0, 0, 0, 16, 0, 0, 0, 5, 0, 0, 0, 95, 109, 101, 116,
        97, 123, 34, 48, 34, 58, 34, 102, 108, 97, 103, 46, 112, 110, 103, 34,
        125, 80, 75, 1, 2, 20, 3, 20, 0, 0, 0, 0, 0, 66, 148, 125, 93, 197, 93,
        206, 104, 9, 0, 0, 0, 9, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        128, 1, 0, 0, 0, 0, 48, 80, 75, 1, 2, 20, 3, 20, 0, 0, 0, 0, 0, 66,
        148, 125, 93, 243, 72, 178, 254, 16, 0, 0, 0, 16, 0, 0, 0, 5, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 128, 1, 40, 0, 0, 0, 95, 109, 101, 116, 97, 80,
        75, 5, 6, 0, 0, 0, 0, 2, 0, 2, 0, 98, 0, 0, 0, 91, 0, 0, 0, 0, 0,
    ];
    MockResponse::ok_bytes(BYTES.to_vec()).unwrap()
}

pub(super) fn collection_with_cards(path: &Path) {
    let mut collection =
        ranki_storage::Collection::create(&path.join("collection.anki2"))
            .unwrap();
    collection
        .add_note(&NewNote {
            model_id: 1,
            deck_id: 1,
            fields: vec![String::from("front"), String::from("back")],
            tags: Vec::new(),
        })
        .unwrap();
    collection.checkpoint().unwrap();
    collection.close().unwrap();
}

pub(super) fn seed_state(settings: &Settings) {
    let state = serde_json::json!({
        "version": 1,
        "endpoint": ranki_sync::DEFAULT_ENDPOINT,
        "host_key": "stored-hkey",
        "last_mod": null,
        "last_scm": 1_700_000_000_000_i64,
        "last_usn": 0,
        "last_media_usn": 0,
        "last_success": null,
        "failures": 0,
    });
    fs::write(settings.paths.sync_state.clone(), state.to_string()).unwrap();
}
