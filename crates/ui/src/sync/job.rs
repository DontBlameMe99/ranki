//! Background sync jobs: the worker thread, its runners, and the shared slot
//! the thread publishes into.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, atomic::AtomicBool};
use std::thread;
use std::time::Duration;

use ranki_model::DataPaths;
use ranki_sync::{
    Credentials, HttpTransport, MediaProgress, MediaProgressFn,
    StagedCollection, SyncClient, SyncError, SyncOutcome, SyncedCollection,
    TransportConfig,
};
use rune::Tx;

use crate::app::State as AppState;

use super::SyncActivity;

/// Injectable collection sync runner, matching the old window's test seam.
/// Injectable collection sync runner, matching the old window's test seam.
pub type SyncRun = dyn Fn(
        &Path,
        &Path,
        &Path,
        u8,
        u64,
        &Arc<AtomicBool>,
    ) -> Result<SyncedCollection, String>
    + Send
    + Sync;

/// Injectable conflict resolution runner: replace one whole copy with the other.
pub type ConflictRun = dyn Fn(
        &Path,
        &Path,
        &Path,
        u8,
        u64,
        bool,
        &Arc<AtomicBool>,
    ) -> Result<SyncedCollection, String>
    + Send
    + Sync;

/// Injectable media refresh runner. `None` keeps the full refresh behavior.
pub type MediaRun = dyn Fn(
        &Path,
        &Path,
        &Path,
        u8,
        u64,
        Option<i32>,
        MediaProgressFn,
        &Arc<AtomicBool>,
    ) -> Result<(), SyncError>
    + Send
    + Sync;

pub(super) enum Job {
    SignIn {
        username: String,
        password: String,
    },
    Sync {
        signed_in: bool,
        quiet: bool,
        fallback_conflict: Option<String>,
    },
    Conflict {
        keep_local: bool,
        fallback_conflict: Option<String>,
    },
    Media {
        media_usn: Option<i32>,
    },
}

impl Job {
    const fn activity(&self) -> SyncActivity {
        match self {
            Self::SignIn { .. } => SyncActivity::SigningIn,
            Self::Sync { .. } => SyncActivity::Syncing,
            Self::Conflict {
                keep_local: true, ..
            } => SyncActivity::KeepingLocal,
            Self::Conflict { .. } => SyncActivity::KeepingRemote,
            Self::Media { .. } => SyncActivity::DownloadingMedia,
        }
    }
}

pub(super) enum JobResult {
    SignIn {
        username: String,
        result: Result<SyncOutcome, String>,
        media_usn: Option<i32>,
    },
    Outcome {
        result: Result<SyncOutcome, String>,
        media_usn: Option<i32>,
        signed_in: bool,
        quiet: bool,
        fallback_conflict: Option<String>,
    },
    Media {
        result: Result<(), SyncError>,
    },
    Failure {
        error: String,
    },
}

/// What a running job publishes for the window to read.
#[derive(Default)]
pub(super) struct Shared {
    pub(super) activity: Option<SyncActivity>,
    pub(super) media: Option<MediaProgress>,
    pub(super) result: Option<JobResult>,
    pub(super) staged: Option<StagedCollection>,
    pub(super) cancel: Arc<AtomicBool>,
}

/// Poll interval while a background job runs.
pub(super) const POLL_SECONDS: f64 = 0.1;

pub(super) fn shared(lock: &Arc<Mutex<Shared>>) -> MutexGuard<'_, Shared> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

#[expect(
    clippy::too_many_arguments,
    reason = "the runner seam mirrors the sync client's path and retry inputs"
)]
fn build_client(
    collection: &Path,
    media_dir: &Path,
    state_path: &Path,
    retries: u8,
    backoff_ms: u64,
    cancel: &Arc<AtomicBool>,
) -> Result<SyncClient<HttpTransport>, String> {
    let state = ranki_sync::SyncState::load(state_path)
        .unwrap_or_else(|_| ranki_sync::SyncState::default());
    let endpoint = state.endpoint;
    let mut transport = HttpTransport::with_config(
        endpoint,
        TransportConfig {
            retry_policy: ranki_sync::RetryPolicy {
                retries,
                backoff: Duration::from_millis(backoff_ms),
            },
            ..TransportConfig::default()
        },
    );
    transport.set_cancel_token(Arc::clone(cancel));
    let mut client =
        SyncClient::new(transport, collection, media_dir, state_path)
            .map_err(|error| error.to_string())?;
    // The window writes the collection on its own thread, so a download or
    // merge is installed there: the modification check and the replacement run
    // with no writer between them.
    client.stage_install();
    Ok(client)
}

#[expect(
    clippy::too_many_arguments,
    reason = "the runner seam mirrors the sync client's path and retry inputs"
)]
pub(super) fn run_sync(
    collection: &Path,
    media_dir: &Path,
    state_path: &Path,
    retries: u8,
    backoff_ms: u64,
    cancel: &Arc<AtomicBool>,
) -> Result<SyncedCollection, String> {
    let mut client = build_client(
        collection, media_dir, state_path, retries, backoff_ms, cancel,
    )?;
    client
        .sync_with_media_usn(None)
        .map_err(|error| error.to_string())
}

const fn conflict_outcome(keep_local: bool) -> SyncOutcome {
    if keep_local {
        SyncOutcome::Uploaded
    } else {
        SyncOutcome::Downloaded
    }
}

fn apply_conflict(
    client: &mut SyncClient<HttpTransport>,
    keep_local: bool,
) -> ranki_sync::Result<()> {
    if keep_local {
        client.full_upload()
    } else {
        client.full_download()
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the runner seam mirrors the sync client's path and retry inputs"
)]
pub(super) fn run_conflict(
    collection: &Path,
    media_dir: &Path,
    state_path: &Path,
    retries: u8,
    backoff_ms: u64,
    keep_local: bool,
    cancel: &Arc<AtomicBool>,
) -> Result<SyncedCollection, String> {
    let mut client = build_client(
        collection, media_dir, state_path, retries, backoff_ms, cancel,
    )?;
    apply_conflict(&mut client, keep_local)
        .map_err(|error| error.to_string())?;
    Ok(SyncedCollection {
        outcome: conflict_outcome(keep_local),
        media_usn: 0,
        staged: client.take_staged(),
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "the runner seam mirrors the sync client's path and retry inputs"
)]
pub(super) fn run_media(
    collection: &Path,
    media_dir: &Path,
    state_path: &Path,
    retries: u8,
    backoff_ms: u64,
    media_usn: Option<i32>,
    progress: MediaProgressFn,
    cancel: &Arc<AtomicBool>,
) -> ranki_sync::Result<()> {
    let mut client = build_client(
        collection, media_dir, state_path, retries, backoff_ms, cancel,
    )
    .map_err(SyncError::State)?;
    client.set_media_progress(progress);
    match media_usn {
        Some(usn) => client.sync_media_with_usn(usn),
        None => client.sync_media(),
    }
}

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "the job carries paths, retry settings, and shared progress slots"
)]
fn run_job(
    job: Job,
    paths: &DataPaths,
    retries: u8,
    backoff_ms: u64,
    slot: &Arc<Mutex<Shared>>,
    sync_run: &Arc<SyncRun>,
    media_run: &Arc<MediaRun>,
    conflict_run: &Arc<ConflictRun>,
    cancel: &Arc<AtomicBool>,
) -> (JobResult, Option<StagedCollection>) {
    let collection = paths.collection.as_path();
    let media_dir = paths.media_dir.as_path();
    let state_path = paths.sync_state.as_path();
    match job {
        Job::SignIn { username, password } => {
            let synced = (|| -> Result<SyncedCollection, String> {
                let mut client = build_client(
                    collection, media_dir, state_path, retries, backoff_ms,
                    cancel,
                )?;
                client
                    .login(&Credentials::new(username.clone(), password))
                    .map_err(|error| error.to_string())?;
                client
                    .sync_with_media_usn(None)
                    .map_err(|error| error.to_string())
            })();
            let Split {
                result,
                media_usn,
                staged,
            } = split_sync(synced);
            (
                JobResult::SignIn {
                    username,
                    result,
                    media_usn,
                },
                staged,
            )
        }
        Job::Sync {
            signed_in,
            quiet,
            fallback_conflict,
        } => {
            let synced = (*sync_run)(
                collection, media_dir, state_path, retries, backoff_ms, cancel,
            );
            let Split {
                result,
                media_usn,
                staged,
            } = split_sync(synced);
            (
                JobResult::Outcome {
                    result,
                    media_usn,
                    signed_in,
                    quiet,
                    fallback_conflict,
                },
                staged,
            )
        }
        Job::Conflict {
            keep_local,
            fallback_conflict,
        } => {
            let synced = (*conflict_run)(
                collection, media_dir, state_path, retries, backoff_ms,
                keep_local, cancel,
            );
            let Split { result, staged, .. } = split_sync(synced);
            (
                JobResult::Outcome {
                    result,
                    media_usn: None,
                    signed_in: false,
                    quiet: false,
                    fallback_conflict,
                },
                staged,
            )
        }
        Job::Media { media_usn } => {
            let progress_slot = Arc::clone(slot);
            let progress: MediaProgressFn = Arc::new(move |update| {
                shared(&progress_slot).media = Some(update);
            });
            (
                JobResult::Media {
                    result: (*media_run)(
                        collection, media_dir, state_path, retries, backoff_ms,
                        media_usn, progress, cancel,
                    ),
                },
                None,
            )
        }
    }
}

/// What a sync result gives the job and the frame.
struct Split {
    result: Result<SyncOutcome, String>,
    media_usn: Option<i32>,
    staged: Option<StagedCollection>,
}

/// Splits a sync result into its outcome, the media USN, and the replacement
/// the frame installs.
fn split_sync(synced: Result<SyncedCollection, String>) -> Split {
    match synced {
        Ok(SyncedCollection {
            outcome,
            media_usn,
            staged,
        }) => Split {
            result: Ok(outcome),
            media_usn: Some(media_usn),
            staged,
        },
        Err(error) => Split {
            result: Err(error),
            media_usn: None,
            staged: None,
        },
    }
}

pub(super) fn spawn_job(state: &mut AppState, job: Job, tx: &mut Tx) {
    if state.sync.busy() {
        return;
    }
    let activity = job.activity();
    let slot = Arc::clone(&state.sync.shared);
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut guard = shared(&slot);
        guard.activity = Some(activity);
        guard.media = None;
        guard.result = None;
        guard.staged = None;
        guard.cancel = Arc::clone(&cancel);
    }
    state.sync.running = Some(activity);
    state.sync.media = None;
    state.sync.completed_at = None;
    let deadline = state.clock + POLL_SECONDS;
    state.sync.deadline = Some(deadline);
    tx.wake_at(deadline);
    tx.request_poll();

    let paths = state.options.paths.clone();
    let retries = state.options.sync.retries;
    let backoff_ms = state.options.sync.backoff_ms;
    let sync_run = Arc::clone(&state.sync.sync_run);
    let media_run = Arc::clone(&state.sync.media_run);
    let conflict_run = Arc::clone(&state.sync.conflict_run);
    let spawned = thread::Builder::new()
        .name(String::from("ranki-sync"))
        .spawn(move || {
            let (result, staged) = run_job(
                job,
                &paths,
                retries,
                backoff_ms,
                &slot,
                &sync_run,
                &media_run,
                &conflict_run,
                &cancel,
            );
            let mut guard = shared(&slot);
            guard.activity = None;
            guard.result = Some(result);
            guard.staged = staged;
        });
    if let Err(error) = spawned {
        shared(&state.sync.shared).result = Some(JobResult::Failure {
            error: format!("Could not start sync: {error}"),
        });
    }
}
