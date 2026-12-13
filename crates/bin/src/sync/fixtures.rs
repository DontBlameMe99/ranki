//! Fixtures shared by the sync module tests.

use std::fs;
use std::path::Path;

use ranki_model::Settings;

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
