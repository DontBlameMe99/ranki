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

    use ranki_sync::MockResponse;
    use ranki_sync::MockTransport;
    use ranki_sync::SyncMethod;

    use super::ManualSyncError;
    use super::SyncMode;
    use super::manual_sync;
    use crate::sync::TransportRef;
    use crate::sync::credentials::SyncAuth;
    #[cfg(unix)]
    use crate::sync::credentials::SyncEnv;
    #[cfg(unix)]
    use crate::sync::credentials::load_auth;
    use crate::sync::fixtures::collection_with_cards;
    use crate::sync::fixtures::media_begin;
    use crate::sync::fixtures::media_zip;
    use crate::sync::fixtures::meta;
    use crate::sync::fixtures::meta_with_media;
    use crate::sync::fixtures::seed_state;
    use crate::sync::fixtures::settings;

    #[test]
    fn manual_status_reads_remote_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let settings = settings(directory.path());
        let mut transport =
            MockTransport::new().with_response(SyncMethod::Meta, meta(false));
        let report = manual_sync(
            TransportRef(&mut transport),
            &settings,
            Some(&SyncAuth::stored("stored-hkey")),
            SyncMode::Status,
        )
        .unwrap();
        assert!(report.text.starts_with("remote mod=1700000000000"));
        assert_eq!(
            report.json,
            Some(serde_json::json!({
                "remote_mod": 1_700_000_000_000_i64,
                "scm": 1_700_000_000_000_i64,
                "usn": 7,
                "empty": false
            }))
        );
        assert_eq!(transport.request_count(), 1);
    }

    #[test]
    fn manual_sync_without_a_network_stops_with_the_reason() {
        let directory = tempfile::tempdir().unwrap();
        let settings = settings(directory.path());
        let mut transport = MockTransport::new()
            .with_failure(SyncMethod::Meta, ranki_sync::SyncError::Offline);
        let error = manual_sync(
            TransportRef(&mut transport),
            &settings,
            Some(&SyncAuth::stored("stored-hkey")),
            SyncMode::Safe,
        )
        .expect_err("offline sync must not report success");
        assert_eq!(error.to_string(), "no network connection");
        assert_eq!(transport.request_count(), 1);
    }

    #[test]
    fn manual_safe_sync_reuses_media_usn() {
        let directory = tempfile::tempdir().unwrap();
        collection_with_cards(directory.path());
        let settings = settings(directory.path());
        fs::write(
            &settings.paths.sync_state,
            serde_json::json!({
                "version": 1,
                "endpoint": ranki_sync::DEFAULT_ENDPOINT,
                "host_key": "stored-hkey",
                "last_mod": 1_700_000_000_000_i64,
                "last_usn": 0,
                "last_media_usn": 1,
                "media_scan_usn": 1,
                "last_success": null,
                "failures": 0,
            })
            .to_string(),
        )
        .unwrap();
        let mut transport = MockTransport::new()
            .with_response(SyncMethod::Meta, meta_with_media(false, 2))
            .with_response(
                SyncMethod::Upload,
                MockResponse::ok_bytes(b"OK".to_vec()).unwrap(),
            )
            .with_response(SyncMethod::Meta, meta_with_media(false, 2))
            .with_response(
                SyncMethod::MediaChanges,
                MockResponse::ok_json(&serde_json::json!({
                    "data": [["flag.png", 2, "b297e6188e634a5e3ec2d366d8ec7cf3564af58a"]],
                    "err": ""
                }))
                .unwrap(),
            )
            .with_response(SyncMethod::MediaDownload, media_zip());
        let report = manual_sync(
            TransportRef(&mut transport),
            &settings,
            Some(&SyncAuth::stored("stored-hkey")),
            SyncMode::Safe,
        )
        .unwrap();
        assert_eq!(report.text, "uploaded");
        assert!(report.media_error.is_none());
        assert_eq!(
            fs::read(settings.paths.media_dir.join("flag.png")).unwrap(),
            b"new media"
        );
        let methods: Vec<SyncMethod> = transport
            .requests()
            .iter()
            .map(|request| request.method)
            .collect();
        assert_eq!(
            methods,
            [
                SyncMethod::Meta,
                SyncMethod::Upload,
                SyncMethod::Meta,
                SyncMethod::MediaChanges,
                SyncMethod::MediaDownload,
            ]
        );
    }

    #[test]
    fn manual_safe_sync_unchanged_media_skips_media_begin() {
        let directory = tempfile::tempdir().unwrap();
        collection_with_cards(directory.path());
        let settings = settings(directory.path());
        fs::write(
            &settings.paths.sync_state,
            serde_json::json!({
                "version": 1,
                "endpoint": ranki_sync::DEFAULT_ENDPOINT,
                "host_key": "stored-hkey",
                "last_mod": 1_700_000_000_000_i64,
                "last_usn": 0,
                "last_media_usn": 0,
                "last_success": null,
                "failures": 0,
            })
            .to_string(),
        )
        .unwrap();
        let mut transport = MockTransport::new()
            .with_response(SyncMethod::Meta, meta(false))
            .with_response(
                SyncMethod::Upload,
                MockResponse::ok_bytes(b"OK".to_vec()).unwrap(),
            )
            .with_response(SyncMethod::Meta, meta(false));
        let report = manual_sync(
            TransportRef(&mut transport),
            &settings,
            Some(&SyncAuth::stored("stored-hkey")),
            SyncMode::Safe,
        )
        .unwrap();
        assert_eq!(report.text, "uploaded");
        assert!(report.media_error.is_none());
        let methods: Vec<SyncMethod> = transport
            .requests()
            .iter()
            .map(|request| request.method)
            .collect();
        assert_eq!(
            methods,
            [SyncMethod::Meta, SyncMethod::Upload, SyncMethod::Meta]
        );
    }

    #[test]
    fn manual_safe_sync_uploads_new_media() {
        let directory = tempfile::tempdir().unwrap();
        collection_with_cards(directory.path());
        let settings = settings(directory.path());
        fs::create_dir_all(&settings.paths.media_dir).unwrap();
        fs::write(settings.paths.media_dir.join("picture.png"), b"pixels")
            .unwrap();
        fs::write(
            &settings.paths.sync_state,
            serde_json::json!({
                "version": 1,
                "endpoint": ranki_sync::DEFAULT_ENDPOINT,
                "host_key": "stored-hkey",
                "last_mod": 1_700_000_000_000_i64,
                "last_usn": 0,
                "last_media_usn": 0,
                "last_success": null,
                "failures": 0,
            })
            .to_string(),
        )
        .unwrap();
        let mut transport = MockTransport::new()
            .with_response(SyncMethod::Meta, meta(false))
            .with_response(
                SyncMethod::Upload,
                MockResponse::ok_bytes(b"OK".to_vec()).unwrap(),
            )
            .with_response(SyncMethod::Meta, meta(false))
            .with_response(
                SyncMethod::MediaUpload,
                MockResponse::ok_json(&serde_json::json!({
                    "data": [1, 1],
                    "err": ""
                }))
                .unwrap(),
            );
        let report = manual_sync(
            TransportRef(&mut transport),
            &settings,
            Some(&SyncAuth::stored("stored-hkey")),
            SyncMode::Safe,
        )
        .unwrap();
        assert_eq!(report.text, "uploaded");
        assert!(report.media_error.is_none());
        let methods: Vec<SyncMethod> = transport
            .requests()
            .iter()
            .map(|request| request.method)
            .collect();
        assert_eq!(
            methods,
            [
                SyncMethod::Meta,
                SyncMethod::Upload,
                SyncMethod::Meta,
                SyncMethod::MediaUpload,
            ]
        );
        let state: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(&settings.paths.sync_state).unwrap(),
        )
        .unwrap();
        assert_eq!(state["last_media_usn"], 1);
    }

    #[test]
    fn manual_full_upload_is_an_explicit_escape_hatch() {
        let directory = tempfile::tempdir().unwrap();
        collection_with_cards(directory.path());
        let settings = settings(directory.path());
        let mut transport = MockTransport::new()
            .with_response(SyncMethod::Meta, meta(false))
            .with_response(
                SyncMethod::Upload,
                MockResponse::ok_bytes(b"OK".to_vec()).unwrap(),
            )
            .with_response(SyncMethod::Meta, meta(false))
            .with_response(SyncMethod::MediaBegin, media_begin());
        let report = manual_sync(
            TransportRef(&mut transport),
            &settings,
            Some(&SyncAuth::stored("stored-hkey")),
            SyncMode::FullUpload,
        )
        .unwrap();
        assert_eq!(report.text, "uploaded");
        assert!(report.media_error.is_none());
        assert_eq!(transport.requests()[0].method, SyncMethod::Meta);
        assert_eq!(transport.requests()[1].method, SyncMethod::Upload);
        assert_eq!(transport.requests()[2].method, SyncMethod::Meta);
    }

    #[test]
    fn manual_sync_without_credentials_has_a_setup_hint() {
        let directory = tempfile::tempdir().unwrap();
        let settings = settings(directory.path());
        let mut transport = MockTransport::new();
        for mode in [SyncMode::Safe, SyncMode::Status] {
            let error = manual_sync(
                TransportRef(&mut transport),
                &settings,
                None,
                mode,
            )
            .unwrap_err();
            let message = error.to_string();
            assert!(
                [
                    "RANKI_SYNC_HKEY",
                    "RANKI_SYNC_USERNAME",
                    "RANKI_SYNC_PASSWORD",
                    "--sync-hkey-file",
                ]
                .iter()
                .all(|hint| message.contains(hint)),
                "{message}"
            );
        }
        assert_eq!(transport.request_count(), 0);
    }

    #[test]
    fn stored_host_key_allows_explicit_sync_without_new_credentials() {
        let directory = tempfile::tempdir().unwrap();
        let settings = settings(directory.path());
        seed_state(&settings);
        let mut transport =
            MockTransport::new().with_response(SyncMethod::Meta, meta(false));
        let report = manual_sync(
            TransportRef(&mut transport),
            &settings,
            None,
            SyncMode::Status,
        )
        .unwrap();
        assert!(report.text.starts_with("remote mod=1700000000000"));
        assert!(report.media_error.is_none());
    }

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

    #[cfg(unix)]
    #[test]
    fn invalid_key_file_rejects_login_only_manual_sync() {
        let directory = tempfile::tempdir().unwrap();
        let mut settings = settings(directory.path());
        seed_state(&settings);
        let path = directory.path().join("hkey");
        fs::write(&path, "two lines\nsecond").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        settings.sync.hkey_file = Some(path);
        let auth = load_auth(
            &settings,
            &SyncEnv {
                username: Some(String::from("alice")),
                password: Some(String::from("secret")),
                hkey: None,
            },
        )
        .unwrap();
        assert!(auth.host_key.is_none());
        let mut transport = MockTransport::new();

        let error = manual_sync(
            TransportRef(&mut transport),
            &settings,
            Some(&auth),
            SyncMode::Status,
        )
        .unwrap_err();

        assert!(matches!(error, ManualSyncError::NoCredentials));
        assert_eq!(transport.request_count(), 0);
    }

    #[test]
    fn manual_safe_conflict_is_an_error() {
        let directory = tempfile::tempdir().unwrap();
        collection_with_cards(directory.path());
        let settings = settings(directory.path());
        let mut transport =
            MockTransport::new().with_response(SyncMethod::Meta, meta(false));
        let error = manual_sync(
            TransportRef(&mut transport),
            &settings,
            Some(&SyncAuth::stored("stored-hkey")),
            SyncMode::Safe,
        )
        .unwrap_err();
        assert!(matches!(error, ManualSyncError::Conflict(_)));
        assert!(error.to_string().contains("sync conflict"));
    }

    #[test]
    fn manual_safe_retry_later_is_an_error() {
        let directory = tempfile::tempdir().unwrap();
        let settings = settings(directory.path());
        let mut transport = MockTransport::new()
            .with_failure(SyncMethod::Meta, ranki_sync::SyncError::Timeout);
        let error = manual_sync(
            TransportRef(&mut transport),
            &settings,
            Some(&SyncAuth::stored("stored-hkey")),
            SyncMode::Safe,
        )
        .unwrap_err();
        assert!(matches!(error, ManualSyncError::RetryLater(_)));
        assert!(error.to_string().contains("retry later"));
    }

    #[test]
    fn media_failure_keeps_the_collection_success_visible() {
        let directory = tempfile::tempdir().unwrap();
        collection_with_cards(directory.path());
        let settings = settings(directory.path());
        let mut transport = MockTransport::new()
            .with_response(SyncMethod::Meta, meta(false))
            .with_response(
                SyncMethod::Upload,
                MockResponse::ok_bytes(b"OK".to_vec()).unwrap(),
            )
            .with_response(SyncMethod::Meta, meta(false))
            .with_failure(
                SyncMethod::MediaBegin,
                ranki_sync::SyncError::Network(String::from(
                    "media unavailable",
                )),
            );
        let report = manual_sync(
            TransportRef(&mut transport),
            &settings,
            Some(&SyncAuth::stored("stored-hkey")),
            SyncMode::FullUpload,
        )
        .unwrap();
        assert_eq!(report.text, "uploaded");
        assert!(report.media_error.is_some());
        let shown = report.to_string();
        assert!(shown.contains("uploaded"), "{shown}");
        assert!(shown.contains("warning: media sync failed"), "{shown}");
        assert!(shown.contains("media unavailable"), "{shown}");
    }
}
