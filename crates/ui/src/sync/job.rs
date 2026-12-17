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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OutcomeMode {
    SignedIn,
    Local,
    LocalQuiet,
}

impl OutcomeMode {
    pub(super) const fn signed_in(self) -> bool {
        matches!(self, Self::SignedIn)
    }
    pub(super) const fn quiet(self) -> bool {
        matches!(self, Self::LocalQuiet)
    }
}

pub struct SyncContext<'a> {
    paths: &'a DataPaths,
    retries: u8,
    backoff_ms: u64,
    pub(crate) cancel: &'a Arc<AtomicBool>,
    slot: &'a Arc<Mutex<Shared>>,
}

impl SyncContext<'_> {
    fn build(&self) -> Result<SyncClient<HttpTransport>, String> {
        let state = ranki_sync::SyncState::load(&self.paths.sync_state)
            .unwrap_or_else(|_| ranki_sync::SyncState::default());
        let endpoint = state.endpoint;
        let mut transport = HttpTransport::with_config(
            endpoint,
            TransportConfig {
                retry_policy: ranki_sync::RetryPolicy {
                    retries: self.retries,
                    backoff: Duration::from_millis(self.backoff_ms),
                },
                ..TransportConfig::default()
            },
        );
        transport.set_cancel_token(Arc::clone(self.cancel));
        let mut client = SyncClient::new(
            transport,
            ranki_sync::SyncPaths::new(
                &self.paths.collection,
                &self.paths.media_dir,
                &self.paths.sync_state,
            ),
        )
        .map_err(|error| error.to_string())?;
        // Installed on the writer thread, so the modification check and the rename have no writer between them.
        client.stage_install();
        Ok(client)
    }

    fn sign_in(
        &self,
        credentials: &Credentials,
    ) -> Result<SyncedCollection, String> {
        let mut client = self.build()?;
        client
            .login(credentials)
            .map_err(|error| error.to_string())?;
        client
            .sync_with_media_usn(None)
            .map_err(|error| error.to_string())
    }

    fn sync(&self) -> Result<SyncedCollection, String> {
        let mut client = self.build()?;
        client
            .sync_with_media_usn(None)
            .map_err(|error| error.to_string())
    }

    fn conflict(&self, keep_local: bool) -> Result<SyncedCollection, String> {
        let mut client = self.build()?;
        if keep_local {
            client.full_upload()
        } else {
            client.full_download()
        }
        .map_err(|error| error.to_string())?;
        Ok(SyncedCollection {
            outcome: conflict_outcome(keep_local),
            media_usn: 0,
            staged: client.take_staged(),
        })
    }

    fn media(
        &self,
        media_usn: Option<i32>,
        progress: MediaProgressFn,
    ) -> ranki_sync::Result<()> {
        let mut client = self.build().map_err(SyncError::State)?;
        client.set_media_progress(progress);
        match media_usn {
            Some(usn) => client.sync_media_with_usn(usn),
            None => client.sync_media(),
        }
    }

    fn progress(&self) -> MediaProgressFn {
        let slot = Arc::clone(self.slot);
        Arc::new(move |update| {
            shared(&slot).media = Some(update);
        })
    }
}

const fn conflict_outcome(keep_local: bool) -> SyncOutcome {
    if keep_local {
        SyncOutcome::Uploaded
    } else {
        SyncOutcome::Downloaded
    }
}

pub type SyncRun = dyn for<'a> Fn(&SyncContext<'a>) -> Result<SyncedCollection, String>
    + Send
    + Sync;

pub type ConflictRun = dyn for<'a> Fn(&SyncContext<'a>, bool) -> Result<SyncedCollection, String>
    + Send
    + Sync;

pub type MediaRun = dyn for<'a> Fn(
        &SyncContext<'a>,
        Option<i32>,
        MediaProgressFn,
    ) -> Result<(), SyncError>
    + Send
    + Sync;

pub(super) fn run_sync(
    context: &SyncContext<'_>,
) -> Result<SyncedCollection, String> {
    context.sync()
}

pub(super) fn run_conflict(
    context: &SyncContext<'_>,
    keep_local: bool,
) -> Result<SyncedCollection, String> {
    context.conflict(keep_local)
}

pub(super) fn run_media(
    context: &SyncContext<'_>,
    media_usn: Option<i32>,
    progress: MediaProgressFn,
) -> ranki_sync::Result<()> {
    context.media(media_usn, progress)
}

pub(super) enum Job {
    SignIn {
        username: String,
        password: String,
    },
    Sync {
        mode: OutcomeMode,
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
        mode: OutcomeMode,
        fallback_conflict: Option<String>,
    },
    Media {
        result: Result<(), SyncError>,
    },
    Failure {
        error: String,
    },
}

#[derive(Default)]
pub(super) struct Shared {
    pub(super) activity: Option<SyncActivity>,
    pub(super) media: Option<MediaProgress>,
    pub(super) result: Option<JobResult>,
    pub(super) staged: Option<StagedCollection>,
    pub(crate) cancel: Arc<AtomicBool>,
}

pub(super) const POLL_SECONDS: f64 = 0.1;

pub(super) fn shared(lock: &Arc<Mutex<Shared>>) -> MutexGuard<'_, Shared> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Split {
    result: Result<SyncOutcome, String>,
    media_usn: Option<i32>,
    staged: Option<StagedCollection>,
}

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

type Hooks<'a> = (&'a SyncRun, &'a MediaRun, &'a ConflictRun);

fn execute_job(
    context: &SyncContext<'_>,
    job: Job,
    hooks: Hooks<'_>,
) -> (JobResult, Option<StagedCollection>) {
    match job {
        Job::SignIn { username, password } => {
            let synced =
                context.sign_in(&Credentials::new(username.clone(), password));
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
            mode,
            fallback_conflict,
        } => {
            let synced = (hooks.0)(context);
            let Split {
                result,
                media_usn,
                staged,
            } = split_sync(synced);
            (
                JobResult::Outcome {
                    result,
                    media_usn,
                    mode,
                    fallback_conflict,
                },
                staged,
            )
        }
        Job::Conflict {
            keep_local,
            fallback_conflict,
        } => {
            let synced = (hooks.2)(context, keep_local);
            let Split { result, staged, .. } = split_sync(synced);
            (
                JobResult::Outcome {
                    result,
                    media_usn: None,
                    mode: OutcomeMode::Local,
                    fallback_conflict,
                },
                staged,
            )
        }
        Job::Media { media_usn } => {
            let result = (hooks.1)(context, media_usn, context.progress());
            (JobResult::Media { result }, None)
        }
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
            let context = SyncContext {
                paths: &paths,
                retries,
                backoff_ms,
                cancel: &cancel,
                slot: &slot,
            };
            let (result, staged) = execute_job(
                &context,
                job,
                (&*sync_run, &*media_run, &*conflict_run),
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
