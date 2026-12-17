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

pub fn sync_once<T: SyncTransport>(
    transport: T,
    settings: &Settings,
    auth: Option<&SyncAuth>,
) -> Result<SyncOutcome, SyncError> {
    let mut client = build_client(transport, settings, auth)?;
    client.sync(auth.and_then(|credentials| credentials.login.clone()))
}

pub struct SyncAttempt<'a> {
    pub settings: &'a Settings,
    pub auth: Option<&'a SyncAuth>,
}

impl SyncAttempt<'_> {
    pub fn run<T: SyncTransport>(
        self,
        transport: T,
    ) -> (Option<SyncOutcome>, bool) {
        match sync_once(transport, self.settings, self.auth) {
            Ok(outcome) => {
                warn_outcome(&outcome);
                (Some(outcome), false)
            }
            Err(error) => {
                let auth_failed = matches!(error, SyncError::Auth);
                eprintln!("ranki: sync: {error}");
                (None, auth_failed)
            }
        }
    }
}

pub fn after_quit(settings: &Settings) {
    let Ok(binary) = env::current_exe() else {
        eprintln!("ranki: sync: cannot find the binary to sync after quitting");
        return;
    };
    let mut command = Command::new(binary);
    command.arg("sync-after-quit");
    if let Some(dir) = settings.paths.collection.parent() {
        command.arg("--data-dir").arg(dir);
    }
    command.arg("--sync");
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

pub fn warn_outcome(outcome: &SyncOutcome) {
    if matches!(
        outcome,
        SyncOutcome::Conflict { .. } | SyncOutcome::RetryLater { .. }
    ) {
        eprintln!("ranki: sync: {}", outcome_text(outcome));
    }
}
