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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncMode {
    Safe,
    Status,
    FullUpload,
    FullDownload,
}

#[derive(Debug, Error)]
pub enum ManualSyncError {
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

#[derive(Debug)]
pub struct ManualSyncReport {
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

pub struct ManualSync<'a> {
    pub settings: &'a Settings,
    pub auth: Option<&'a SyncAuth>,
    pub mode: SyncMode,
}

impl ManualSync<'_> {
    pub fn run<T: SyncTransport>(
        self,
        transport: T,
    ) -> Result<ManualSyncReport, ManualSyncError> {
        let has_host_key = self
            .auth
            .is_some_and(|credentials| credentials.host_key.is_some());
        if (configured_key_unusable(self.settings) && !has_host_key)
            || (self.auth.is_none() && !has_stored_key(self.settings))
        {
            return Err(ManualSyncError::NoCredentials);
        }
        let mut client = build_client(transport, self.settings, self.auth)?;
        match self.mode {
            SyncMode::Status => {
                let info = client.status()?;
                Ok(ManualSyncReport {
                    text: format!(
                        "remote mod={} scm={} usn={} empty={}",
                        info.mod_time,
                        info.schema_mod_time,
                        info.usn,
                        info.empty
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
                let synced =
                    client
                        .sync_with_media_usn(self.auth.and_then(
                            |credentials| credentials.login.clone(),
                        ))?;
                let outcome = synced.outcome;
                ensure_settled_outcome(&outcome)?;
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
}

fn ensure_settled_outcome(
    outcome: &SyncOutcome,
) -> Result<(), ManualSyncError> {
    match outcome {
        SyncOutcome::Conflict { reason } => {
            Err(ManualSyncError::Conflict(reason.clone()))
        }
        SyncOutcome::Offline => Err(ManualSyncError::Sync(SyncError::Offline)),
        SyncOutcome::RetryLater { reason } => {
            Err(ManualSyncError::RetryLater(reason.clone()))
        }
        SyncOutcome::Disabled
        | SyncOutcome::NoChanges
        | SyncOutcome::Uploaded
        | SyncOutcome::Downloaded
        | SyncOutcome::Merged => Ok(()),
    }
}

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

#[must_use]
pub fn outcome_text(outcome: &SyncOutcome) -> String {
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

    use super::ManualSync;
    use super::ManualSyncError;
    use super::SyncMode;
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

        let error = ManualSync {
            settings: &settings,
            auth: None,
            mode: SyncMode::Status,
        }
        .run(TransportRef(&mut transport))
        .unwrap_err();

        assert!(matches!(error, ManualSyncError::NoCredentials));
        assert_eq!(transport.request_count(), 0);
    }
}
