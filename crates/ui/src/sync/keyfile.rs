//! The sync key: the configured key file, the stored host key, and a key that
//! `AnkiWeb` rejected.

use std::env;

use ranki_model::{read_sync_key, valid_sync_key};
use ranki_sync::{SyncError, SyncOutcome, set_host_key};

use crate::app::State as AppState;

use super::read_state;

pub(super) fn initialize(state: &mut AppState) {
    if state.sync.initialized {
        return;
    }
    let file_key = state
        .options
        .sync
        .hkey_file
        .as_deref()
        .and_then(read_sync_key);
    let key_file_invalid =
        state.options.sync.hkey_file.is_some() && file_key.is_none();
    let configured = env::var("RANKI_SYNC_HKEY")
        .ok()
        .and_then(|key| valid_sync_key(&key).then_some(key))
        .or(file_key);
    let has_configured = configured.is_some();
    let mut key_usable = !key_file_invalid;
    state.sync.auto_disabled = key_file_invalid;
    if let Some(key) = configured
        && let Err(error) = set_host_key(&state.options.paths.sync_state, &key)
    {
        key_usable = false;
        state.sync.auto_disabled = true;
        state.sync.error =
            Some(format!("Cannot use the configured sync key: {error}"));
    }
    let stored = read_state(&state.options.paths.sync_state);
    state.sync.signed_in = key_usable
        && (has_configured
            || stored
                .as_ref()
                .is_some_and(|entry| !entry.host_key.is_empty()));
    state.sync.last_success = stored.and_then(|entry| entry.last_success);
    state.sync.initialized = true;
}

pub(super) fn reject_key(state: &mut AppState) {
    state.sync.auto_disabled = true;
    state.sync.error =
        Some(String::from("Auto sync is off: AnkiWeb rejected the key"));
    if let Ok(mut guard) = state.startup_sync_result.lock() {
        *guard = Some(SyncOutcome::RetryLater {
            reason: SyncError::Auth.to_string(),
        });
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use crate::sync::{fixture::window, read_state};

    use super::initialize;

    #[test]
    fn configured_key_file_signs_the_window_in() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("hkey");
        fs::write(&path, "file-key").expect("write key");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .expect("private key");
        let mut state = window(directory.path());
        state.options.sync.hkey_file = Some(path);

        initialize(&mut state);

        assert!(state.sync.signed_in);
        assert!(!state.sync.auto_disabled);
        assert_eq!(
            read_state(&state.options.paths.sync_state)
                .expect("sync state")
                .host_key,
            "file-key"
        );
    }

    #[test]
    fn invalid_key_file_disables_auto_sync_without_a_stored_key_fallback() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("hkey");
        fs::write(&path, "two lines\nsecond").expect("write key");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .expect("private key");
        let mut state = window(directory.path());
        ranki_sync::set_host_key(&state.options.paths.sync_state, "old-key")
            .expect("stored key");
        state.options.sync.hkey_file = Some(path);

        initialize(&mut state);

        assert!(!state.sync.signed_in);
        assert!(state.sync.auto_disabled);
        assert_eq!(
            read_state(&state.options.paths.sync_state)
                .expect("sync state")
                .host_key,
            "old-key"
        );
    }
}
