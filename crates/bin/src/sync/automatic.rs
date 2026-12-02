//! One automatic collection sync per command, and its warnings.

use std::env;
use std::process::Command;
use std::process::Stdio;

use ranki_model::Settings;
use ranki_sync::SyncError;
use ranki_sync::SyncOutcome;
use ranki_sync::SyncTransport;

use super::command::outcome_text;
use super::credentials::SyncAuth;
use super::credentials::build_client;

/// Runs one automatic collection sync. Media is left to explicit `ranki sync`
/// and the window's background refresh, so ordinary commands never wait on a
/// large media library. A missing credential is a silent no-op in the sync
/// client, which leaves any existing state-file host key usable.
///
/// # Errors
/// Returns sync errors for login, transport, or local file failures.
pub(crate) fn sync_once<T: SyncTransport>(
    transport: T,
    settings: &Settings,
    auth: Option<&SyncAuth>,
) -> Result<SyncOutcome, SyncError> {
    let mut client = build_client(transport, settings, auth)?;
    client.sync(auth.and_then(|credentials| credentials.login.clone()))
}

/// Starts the sync the window would otherwise run after it closes.
///
/// Quitting must not wait for the network, so the upload runs in its own
/// process, which reads the same config and inherits the same credentials.
pub(crate) fn after_quit(settings: &Settings) {
    let Ok(binary) = env::current_exe() else {
        eprintln!("ranki: sync: cannot find the binary to sync after quitting");
        return;
    };
    let mut command = Command::new(binary);
    command.arg("sync-after-quit");
    if let Some(dir) = settings.paths.collection.parent() {
        command.arg("--data-dir").arg(dir);
    }
    // The window only owes this sync when syncing was on for its command, and
    // a flag on that command does not reach the config file.
    if settings.sync.enabled {
        command.arg("--sync");
    }
    let spawned = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if spawned.is_err() {
        eprintln!("ranki: sync: cannot start the sync after quitting");
    }
}

/// Prints a warning only for outcomes that need user attention.
pub(crate) fn warn_outcome(outcome: &SyncOutcome) {
    if matches!(
        outcome,
        SyncOutcome::Conflict { .. } | SyncOutcome::RetryLater { .. }
    ) {
        eprintln!("ranki: sync: {}", outcome_text(outcome));
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use ranki_sync::MockResponse;
    use ranki_sync::MockTransport;
    use ranki_sync::SyncMethod;
    use ranki_sync::SyncOutcome;

    use super::sync_once;
    use crate::sync::TransportRef;
    use crate::sync::command::outcome_text;
    use crate::sync::credentials::SyncAuth;
    use crate::sync::credentials::SyncEnv;
    use crate::sync::credentials::load_auth;
    use crate::sync::fixtures::collection_with_cards;
    use crate::sync::fixtures::login;
    use crate::sync::fixtures::meta;
    use crate::sync::fixtures::seed_state;
    use crate::sync::fixtures::settings;

    #[test]
    fn mock_login_caches_only_the_host_key() {
        let directory = tempfile::tempdir().unwrap();
        let settings = settings(directory.path());
        let env = SyncEnv {
            username: Some(String::from("alice")),
            password: Some(String::from("secret")),
            hkey: None,
        };
        let auth = load_auth(&settings, &env).unwrap();
        let mut transport = MockTransport::new()
            .with_response(SyncMethod::HostKey, login())
            .with_response(SyncMethod::Meta, meta(true));
        sync_once(TransportRef(&mut transport), &settings, Some(&auth))
            .unwrap();
        assert_eq!(transport.requests()[0].method, SyncMethod::HostKey);
        assert_eq!(transport.requests()[0].host_key, "");
        let state = fs::read_to_string(&settings.paths.sync_state).unwrap();
        assert!(state.contains("cached-hkey"));
        assert!(!state.contains("secret"));
    }

    #[test]
    fn mock_upload_waits_for_a_choice_when_remote_is_empty() {
        let directory = tempfile::tempdir().unwrap();
        collection_with_cards(directory.path());
        let settings = settings(directory.path());
        seed_state(&settings);
        let mut transport =
            MockTransport::new().with_response(SyncMethod::Meta, meta(true));
        let outcome = sync_once(
            TransportRef(&mut transport),
            &settings,
            Some(&SyncAuth::stored("stored-hkey")),
        )
        .unwrap();
        assert!(matches!(outcome, SyncOutcome::Conflict { .. }));
        let methods: Vec<SyncMethod> = transport
            .requests()
            .iter()
            .map(|request| request.method)
            .collect();
        assert_eq!(methods, [SyncMethod::Meta]);
    }

    #[test]
    fn mock_download_replaces_an_empty_collection() {
        let source = tempfile::tempdir().unwrap();
        collection_with_cards(source.path());
        let bytes = fs::read(source.path().join("collection.anki2")).unwrap();

        let target = tempfile::tempdir().unwrap();
        let settings = settings(target.path());
        seed_state(&settings);
        let mut transport = MockTransport::new()
            .with_response(SyncMethod::Meta, meta(false))
            .with_response(
                SyncMethod::Download,
                MockResponse::ok_bytes(bytes).unwrap(),
            )
            .with_response(SyncMethod::Meta, meta(false));
        let outcome = sync_once(
            TransportRef(&mut transport),
            &settings,
            Some(&SyncAuth::stored("stored-hkey")),
        )
        .unwrap();
        assert_eq!(outcome_text(&outcome), "downloaded");
        assert!(settings.paths.collection.exists());
        let methods: Vec<SyncMethod> = transport
            .requests()
            .iter()
            .map(|request| request.method)
            .collect();
        assert_eq!(methods, [SyncMethod::Meta, SyncMethod::Download]);
    }

    #[test]
    fn mock_conflict_never_overwrites_the_local_collection() {
        let directory = tempfile::tempdir().unwrap();
        collection_with_cards(directory.path());
        let settings = settings(directory.path());
        let before = fs::metadata(&settings.paths.collection).unwrap().len();
        let mut transport =
            MockTransport::new().with_response(SyncMethod::Meta, meta(false));
        let outcome = sync_once(
            TransportRef(&mut transport),
            &settings,
            Some(&SyncAuth::stored("stored-hkey")),
        )
        .unwrap();
        assert!(matches!(outcome, SyncOutcome::Conflict { .. }));
        assert_eq!(transport.request_count(), 1);
        assert_eq!(
            fs::metadata(&settings.paths.collection).unwrap().len(),
            before
        );
    }
}
