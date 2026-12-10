//! The explicit `ranki sync` command: modes, errors, and result text.

use std::fmt;

use thiserror::Error;

use ranki_model::Settings;
use ranki_sync::SyncClient;
use ranki_sync::SyncError;
use ranki_sync::SyncOutcome;
use ranki_sync::SyncTransport;

use super::credentials::SyncAuth;
use super::credentials::build_client;
use super::credentials::configured_key_unusable;
use super::credentials::has_stored_key;

/// What the explicit `ranki sync` command should do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SyncMode {
    Safe,
    Status,
    FullUpload,
    FullDownload,
}

/// Errors from an explicit `ranki sync` command.
#[derive(Debug, Error)]
pub(crate) enum ManualSyncError {
    #[error(
        "no sync credentials are available. Set RANKI_SYNC_HKEY, set RANKI_SYNC_USERNAME and RANKI_SYNC_PASSWORD, or pass --sync-hkey-file <path>"
    )]
    NoCredentials,
    #[error("sync conflict: {0}")]
    Conflict(String),
    #[error("sync will retry later: {0}")]
    RetryLater(String),
    #[error(transparent)]
    Sync(#[from] SyncError),
}

/// Collection result from an explicit sync, with any later media failure.
#[derive(Debug)]
pub(crate) struct ManualSyncReport {
    pub text: String,
    pub media_error: Option<SyncError>,
    pub json: Option<serde_json::Value>,
}

impl fmt::Display for ManualSyncReport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.text)?;
        if let Some(error) = &self.media_error {
            write!(formatter, "\nwarning: media sync failed: {error}")?;
        }
        Ok(())
    }
}

/// Performs the explicit `ranki sync` operation and returns its display text.
///
/// Explicit sync needs credentials or a stored host key, even for status.
/// Safe sync conflicts and retries are errors so the command exits nonzero.
///
/// # Errors
/// Returns an error when credentials are missing, a safe sync needs a user
/// decision or retry, or a request or local file operation fails.
#[expect(
    clippy::too_many_arguments,
    reason = "transport, settings, credentials and mode are distinct inputs"
)]
pub(crate) fn manual_sync<T: SyncTransport>(
    transport: T,
    settings: &Settings,
    auth: Option<&SyncAuth>,
    mode: SyncMode,
) -> Result<ManualSyncReport, ManualSyncError> {
    let has_host_key =
        auth.is_some_and(|credentials| credentials.host_key.is_some());
    if (configured_key_unusable(settings) && !has_host_key)
        || (auth.is_none() && !has_stored_key(settings))
    {
        return Err(ManualSyncError::NoCredentials);
    }
    let mut client = build_client(transport, settings, auth)?;
    match mode {
        SyncMode::Status => {
            let info = client.status()?;
            Ok(ManualSyncReport {
                text: format!(
                    "remote mod={} scm={} usn={} empty={}",
                    info.mod_time, info.schema_mod_time, info.usn, info.empty
                ),
                media_error: None,
                json: Some(serde_json::json!({
                    "remote_mod": info.mod_time,
                    "scm": info.schema_mod_time,
                    "usn": info.usn,
                    "empty": info.empty
                })),
            })
        }
        SyncMode::FullUpload => {
            client.full_upload()?;
            Ok(ManualSyncReport {
                text: String::from("uploaded"),
                media_error: client.sync_media().err(),
                json: None,
            })
        }
        SyncMode::FullDownload => {
            client.full_download()?;
            Ok(ManualSyncReport {
                text: String::from("downloaded"),
                media_error: client.sync_media().err(),
                json: None,
            })
        }
        SyncMode::Safe => {
            let synced = client.sync_with_media_usn(
                auth.and_then(|credentials| credentials.login.clone()),
            )?;
            let outcome = synced.outcome;
            match &outcome {
                SyncOutcome::Conflict { reason } => {
                    return Err(ManualSyncError::Conflict(reason.clone()));
                }
                SyncOutcome::Offline => {
                    return Err(ManualSyncError::Sync(SyncError::Offline));
                }
                SyncOutcome::RetryLater { reason } => {
                    return Err(ManualSyncError::RetryLater(reason.clone()));
                }
                SyncOutcome::Disabled
                | SyncOutcome::NoChanges
                | SyncOutcome::Uploaded
                | SyncOutcome::Downloaded
                | SyncOutcome::Merged => {}
            }
            Ok(ManualSyncReport {
                text: outcome_text(&outcome),
                media_error: refresh_media(
                    &mut client,
                    &outcome,
                    synced.media_usn,
                )
                .err(),
                json: None,
            })
        }
    }
}

/// Refreshes media after a collection sync that left both copies in step.
fn refresh_media<T: SyncTransport>(
    client: &mut SyncClient<T>,
    outcome: &SyncOutcome,
    media_usn: i32,
) -> Result<(), SyncError> {
    if outcome.is_settled() {
        client.sync_media_with_usn(media_usn)?;
    }
    Ok(())
}

/// Human-readable result of an automatic sync.
#[must_use]
pub(super) fn outcome_text(outcome: &SyncOutcome) -> String {
    match outcome {
        SyncOutcome::Disabled => String::from("sync disabled"),
        SyncOutcome::NoChanges => String::from("no changes"),
        SyncOutcome::Uploaded => String::from("uploaded"),
        SyncOutcome::Downloaded => String::from("downloaded"),
        SyncOutcome::Merged => String::from("merged both sides' changes"),
        SyncOutcome::Conflict { reason } => format!("conflict: {reason}"),
        SyncOutcome::Offline => String::from("offline"),
        SyncOutcome::RetryLater { reason } => format!("retry later: {reason}"),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    use ranki_sync::MockTransport;

    use super::ManualSyncError;
    use super::SyncMode;
    use super::manual_sync;
    use crate::sync::TransportRef;

    use crate::sync::fixtures::seed_state;
    use crate::sync::fixtures::settings;

    #[cfg(unix)]
    #[test]
    fn invalid_key_file_blocks_manual_fallback_to_stored_key() {
        let directory = tempfile::tempdir().unwrap();
        let mut settings = settings(directory.path());
        seed_state(&settings);
        let path = directory.path().join("hkey");
        fs::write(&path, "two lines\nsecond").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        settings.sync.hkey_file = Some(path);
        let mut transport = MockTransport::new();

        let error = manual_sync(
            TransportRef(&mut transport),
            &settings,
            None,
            SyncMode::Status,
        )
        .unwrap_err();

        assert!(matches!(error, ManualSyncError::NoCredentials));
        assert_eq!(transport.request_count(), 0);
    }
}
