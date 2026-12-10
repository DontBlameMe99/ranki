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
use crate::config::cli_sync_overrides;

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
    // A flag that turned syncing on for the window command does not reach the
    // config file, so the child is told the same thing.
    command.arg("--sync");
    // The endpoint flag has the same problem: the child resolves settings
    // again. A config endpoint needs no forwarding: the child reads the
    // same config from the same data directory.
    if let Some(endpoint) = &cli_sync_overrides().endpoint {
        command.arg("--sync-endpoint").arg(endpoint);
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

    use ranki_sync::MockTransport;
    use ranki_sync::SyncMethod;

    use super::sync_once;
    use crate::sync::TransportRef;

    use crate::sync::credentials::SyncEnv;
    use crate::sync::credentials::load_auth;

    use crate::sync::fixtures::login;
    use crate::sync::fixtures::meta;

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
}
