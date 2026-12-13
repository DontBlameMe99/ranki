use crate::error::{Result, SyncError};
use crate::media;
use crate::media_db::{self, MediaDb, MediaFile};
use crate::merge;
use crate::state::SyncState;
use crate::transport::{
    SyncMethod, SyncResponse, SyncTransport, meta_client_version,
    normalize_endpoint,
};
use crate::wire::{self, MAX_COLLECTION_BYTES, SYNC_VERSION};
use rayon::ThreadPoolBuilder;
use rayon::iter::{
    IndexedParallelIterator, IntoParallelRefIterator,
    IntoParallelRefMutIterator, ParallelIterator,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::sleep;
use std::time::Duration;
use tempfile::{Builder, NamedTempFile};

const CLOCK_SKEW_SECONDS: i64 = 300;
const MAX_REDIRECTS: u8 = 3;
const MEDIA_DOWNLOAD_WORKERS: usize = 8;

/// Checkpoint attempts before an upload gives up on folding the log in.
const CHECKPOINT_TRIES: u8 = 3;
const CHECKPOINT_PAUSE: Duration = Duration::from_millis(50);

/// Username and password used only for a single login call.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    username: String,
    password: String,
}

impl Credentials {
    /// Build credentials from caller-provided strings.
    #[must_use]
    pub fn new(
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            username: username.into(),
            password: password.into(),
        }
    }
}

impl fmt::Debug for Credentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Credentials")
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .finish()
    }
}

/// Collection metadata returned by `sync/meta`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteStatus {
    /// Server collection modification time in milliseconds.
    pub mod_time: i64,
    /// Server schema modification time in milliseconds.
    pub schema_mod_time: i64,
    /// Server USN.
    pub usn: i32,
    /// Server Unix time in seconds.
    pub server_time: i64,
    /// Whether the remote collection has no cards.
    pub empty: bool,
    /// Server media USN.
    pub media_usn: i32,
    /// Optional server message.
    pub message: Option<String>,
}

/// What [`SyncClient::sync`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncOutcome {
    /// No host key and no credentials were supplied.
    Disabled,
    /// Both sides already match the last successful sync.
    NoChanges,
    /// The local collection was uploaded.
    Uploaded,
    /// The remote collection replaced the local one.
    Downloaded,
    /// Both copies changed, so the changes here were replayed onto the
    /// downloaded collection.
    Merged,
    /// A one-way sync would risk data loss.
    Conflict {
        /// Reason the automatic sync stopped.
        reason: String,
    },
    /// The device had no network connection, so nothing was attempted.
    Offline,
    /// Transient failures remain after bounded retries.
    RetryLater {
        /// Reason the sync should be retried later.
        reason: String,
    },
}

impl SyncOutcome {
    /// Whether the collection sync left both copies in step, so media can
    /// follow.
    #[must_use]
    pub const fn is_settled(&self) -> bool {
        matches!(
            self,
            Self::NoChanges | Self::Uploaded | Self::Downloaded | Self::Merged
        )
    }
}

/// Collection sync result with the media USN seen by that sync.
#[derive(Debug)]
pub struct SyncedCollection {
    /// What the collection sync did.
    pub outcome: SyncOutcome,
    /// Media USN from the metadata read that chose the sync.
    ///
    /// This is zero when no metadata was read, such as a disabled sync.
    pub media_usn: i32,
    /// The replacement this sync staged for the caller to install.
    ///
    /// Only a client built with [`SyncClient::stage_install`] leaves one.
    pub staged: Option<StagedCollection>,
}

/// A replacement of the live collection that the caller installs.
///
/// A download or merge writes the collection it received next to the live one
/// and then renames it into place. A write that lands between the modification
/// check and that rename goes to the file the rename takes away, which loses
/// it. A client built with [`SyncClient::stage_install`] leaves the replacement
/// here instead, so the thread that writes the collection can install it and
/// the check and the rename run together.
#[derive(Debug)]
pub struct StagedCollection {
    file: NamedTempFile,
    collection: PathBuf,
    expected_local_mod: Option<i64>,
    stamps: Option<SyncState>,
    state_path: PathBuf,
}

impl StagedCollection {
    /// Replaces the live collection with this one.
    ///
    /// # Errors
    ///
    /// Returns [`SyncError::Conflict`] when the live collection changed since
    /// the sync read it, or [`SyncError::Io`] when the backup or the rename
    /// fails. Both copies are then left as they were and the sync's stamps are
    /// not recorded, so the next sync starts from the same base.
    pub fn install(self) -> Result<()> {
        install_collection(
            &self.collection,
            self.file,
            self.expected_local_mod,
        )?;
        // The stamps describe the collection that just landed. A state file
        // that cannot be written costs the next sync an extra transfer, while
        // failing here would report a collection that was already replaced.
        if let Some(stamps) = self.stamps {
            let _ = stamps.save(&self.state_path);
        }
        Ok(())
    }
}

/// How far a media refresh has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaProgress {
    /// Media files downloaded so far.
    pub done: usize,
    /// Media files this refresh found missing locally.
    pub total: usize,
}

/// Receives media progress from a background thread.
pub type MediaProgressFn = Arc<dyn Fn(MediaProgress) + Send + Sync>;

/// Minimal `AnkiWeb` v11 collection sync client.
///
/// The client stores only the host key and sync metadata in its state file.
/// [`SyncClient::sync_media`] keeps the media folder in step with `AnkiWeb`:
/// it downloads files this copy lacks, deletes the ones the server removed,
/// and uploads the ones it added or deleted.
pub struct SyncClient<T: SyncTransport> {
    transport: T,
    state: SyncState,
    collection: PathBuf,
    media_dir: PathBuf,
    state_path: PathBuf,
    media_progress: Option<MediaProgressFn>,
    expected_local_mod: Option<i64>,
    stage_install: bool,
    staged: Option<StagedCollection>,
    media_db: Option<MediaDb>,
}

impl<T: SyncTransport> SyncClient<T> {
    /// Load local state and bind the client to a collection and media directory.
    ///
    /// # Errors
    ///
    /// Returns an error when the state file is unreadable or the stored
    /// endpoint is not a usable HTTPS URL.
    #[expect(
        clippy::too_many_arguments,
        reason = "paths and transport are supplied together"
    )]
    pub fn new(
        transport: T,
        collection: &Path,
        media_dir: &Path,
        state_path: &Path,
    ) -> Result<Self> {
        let mut transport = transport;
        let state = SyncState::load(state_path)?;
        transport.set_endpoint(&state.endpoint)?;
        transport.set_host_key(&state.host_key);
        Ok(Self {
            transport,
            state,
            collection: collection.to_path_buf(),
            media_dir: media_dir.to_path_buf(),
            state_path: state_path.to_path_buf(),
            media_progress: None,
            expected_local_mod: None,
            stage_install: false,
            staged: None,
            media_db: None,
        })
    }

    /// Transport used by this client.
    #[must_use]
    pub const fn transport(&self) -> &T {
        &self.transport
    }

    /// Reports media refresh progress to a background caller.
    pub fn set_media_progress(&mut self, report: MediaProgressFn) {
        self.media_progress = Some(report);
    }

    /// Leaves a download or merge for the caller to install.
    ///
    /// Use this when one thread writes the collection: take the staged
    /// [`StagedCollection`] back to that thread and call
    /// [`StagedCollection::install`] there. Such a caller reads the
    /// replacement from [`Self::sync_with_media_usn`], or from
    /// [`Self::take_staged`] after a one-way transfer; [`Self::sync`] reports
    /// only the outcome and drops it.
    pub const fn stage_install(&mut self) {
        self.stage_install = true;
    }

    /// Takes the replacement the last download or merge staged.
    #[must_use]
    pub const fn take_staged(&mut self) -> Option<StagedCollection> {
        self.staged.take()
    }

    /// Current persisted state.
    #[must_use]
    pub const fn state(&self) -> &SyncState {
        &self.state
    }

    /// Collection path supplied by the caller.
    #[must_use]
    pub fn collection(&self) -> &Path {
        &self.collection
    }

    /// Media directory supplied by the caller.
    ///
    /// A media sync adds, replaces, and deletes files here, following
    /// `AnkiWeb` in both directions.
    #[must_use]
    pub fn media_dir(&self) -> &Path {
        &self.media_dir
    }

    /// Exchange credentials for a host key and persist only that key.
    ///
    /// # Errors
    ///
    /// Returns an error when the login request fails or the state file cannot
    /// be written.
    pub fn login(&mut self, credentials: &Credentials) -> Result<()> {
        self.transport.set_host_key("");
        let request = HostKeyRequest {
            u: &credentials.username,
            p: &credentials.password,
        };
        let body = wire::frame_json(&request)?;
        let response = self.send(SyncMethod::HostKey, &body)?;
        let bytes = wire::decode(&response)?;
        let reply: HostKeyReply = serde_json::from_slice(&bytes)?;
        if reply.key.is_empty() {
            return Err(SyncError::Auth);
        }
        let key = reply.key;
        self.state.host_key.clone_from(&key);
        self.state.failures = 0;
        self.transport.set_host_key(&key);
        self.state.save(&self.state_path)?;
        Ok(())
    }

    /// Read and check remote collection metadata.
    ///
    /// # Errors
    ///
    /// Returns an error when credentials are missing, the request fails, the
    /// response is invalid, or the clocks differ by more than five minutes.
    pub fn status(&mut self) -> Result<RemoteStatus> {
        self.read_status(true)
    }

    /// Reads metadata, optionally without the clock check.
    ///
    /// An upload only needs the server's USN, and a device whose clock is off
    /// still has to be able to replace its collection when the user asks for
    /// it.
    fn read_status(&mut self, check_clock: bool) -> Result<RemoteStatus> {
        self.require_host_key()?;
        let client_version = meta_client_version();
        let request = MetaRequest {
            v: SYNC_VERSION,
            cv: &client_version,
        };
        let body = wire::frame_json(&request)?;
        let response = self.send(SyncMethod::Meta, &body)?;
        let bytes = wire::decode(&response)?;
        let meta: MetaWire = serde_json::from_slice(&bytes)?;
        let message = meta
            .msg
            .clone()
            .filter(|message| !message.trim().is_empty());
        if !meta.flags.cont {
            return Err(SyncError::ServerMessage(
                message.unwrap_or_else(|| "server stopped sync".to_owned()),
            ));
        }
        let limit = u64::try_from(CLOCK_SKEW_SECONDS).unwrap_or_default();
        if check_clock && now_secs()?.abs_diff(meta.ts) > limit {
            return Err(SyncError::ClockSkew);
        }
        Ok(RemoteStatus {
            mod_time: meta.mod_time,
            schema_mod_time: meta.scm,
            usn: meta.usn,
            server_time: meta.ts,
            empty: meta.flags.empty,
            media_usn: meta.media_usn,
            message,
        })
    }

    /// Upload the whole local collection. This is an explicit one-way choice.
    ///
    /// The server copy is replaced, so the other side of the account takes the
    /// upload as a whole, including deletions and rows it would only pull by
    /// change number. The upload is stamped with the current time, which makes
    /// the other side replace its collection rather than pull changes from it.
    ///
    /// # Errors
    ///
    /// Returns an error when the collection cannot be prepared, the upload
    /// fails, or the state file cannot be written.
    pub fn full_upload(&mut self) -> Result<()> {
        let status = self.read_status(false)?;
        self.upload_with_status(&status, Stamp::Renewed)
    }

    fn upload_with_status(
        &mut self,
        status: &RemoteStatus,
        stamp: Stamp,
    ) -> Result<()> {
        self.require_host_key()?;
        let stamps = self.upload_stamps(status, stamp)?;
        let (info, bytes) = self.prepare_collection(&stamps)?;
        self.send_collection(&bytes)?;
        self.adopt_server_stamps(info.mod_time, stamps.usn, stamps.scm)?;
        self.record_success()
    }

    fn send_collection(&mut self, bytes: &[u8]) -> Result<()> {
        let body = wire::frame(bytes)?;
        let response = self.send(SyncMethod::Upload, &body)?;
        let reply = wire::decode(&response)?;
        if String::from_utf8_lossy(&reply).trim() != "OK" {
            return Err(SyncError::ServerMessage(
                "upload was not accepted".to_owned(),
            ));
        }
        Ok(())
    }

    /// The USN, structure stamp and modification time an upload writes.
    ///
    /// Pending rows are relabelled to one USN past the server's, so a client
    /// that only pulls changes sees them. A [`Stamp::Shared`] upload keeps the
    /// structure stamp both copies share when they still agree on it, and
    /// renews it when the local structure moved, which is what makes the other
    /// side replace its collection.
    fn upload_stamps(
        &self,
        status: &RemoteStatus,
        stamp: Stamp,
    ) -> Result<UploadStamps> {
        let local = read_local_info(&self.collection, false)?;
        let shared = local.schema_mod_time == status.schema_mod_time;
        let scm = if stamp == Stamp::Shared && shared {
            local.schema_mod_time
        } else {
            // A collection can hold a stamp ahead of the clock, so the renewed
            // value counts from the one it replaces.
            now_ms()?.max(local.schema_mod_time.saturating_add(1))
        };
        Ok(UploadStamps {
            usn: status.usn.saturating_add(1),
            scm,
            modified: None,
        })
    }

    /// Download the whole remote collection. This is an explicit one-way choice.
    ///
    /// Media is not part of this call. Run [`Self::sync_media`] afterwards, so
    /// the collection lands without waiting for a large media library.
    ///
    /// # Errors
    ///
    /// Returns an error when the download fails, the temporary collection is
    /// invalid, or the atomic replacement fails.
    pub fn full_download(&mut self) -> Result<()> {
        self.require_host_key()?;
        // A one-way download has no earlier decision to carry the stamp, so it
        // takes the live one now: a write that lands while the download runs
        // then keeps the collection instead of going to the replaced file.
        let expected_local_mod = match self.expected_local_mod.take() {
            Some(expected) => Some(expected),
            None => Some(read_local_info(&self.collection, false)?.mod_time),
        };
        let (file, info) = self.fetch_remote_collection()?;
        self.install(file, expected_local_mod)?;
        self.adopt_download_stamps(info);
        self.record_installed();
        Ok(())
    }

    /// Downloads the remote collection into a temporary file and checks it.
    fn fetch_remote_collection(
        &mut self,
    ) -> Result<(NamedTempFile, LocalInfo)> {
        let body = wire::frame(b"{}")?;
        let response = self.send(SyncMethod::Download, &body)?;
        let bytes = wire::decode(&response)?;
        if bytes.is_empty()
            || u64::try_from(bytes.len()).unwrap_or(u64::MAX)
                >= MAX_COLLECTION_BYTES
        {
            return Err(SyncError::TooLarge);
        }
        let parent = self.collection.parent().unwrap_or_else(|| Path::new("."));
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
        let mut file = Builder::new()
            .prefix(".ranki-sync-")
            .suffix(".anki2")
            .tempfile_in(parent)?;
        {
            let writer = file.as_file_mut();
            writer.write_all(&bytes)?;
            writer.flush()?;
        }
        let info = validate_download(file.path())?;
        file.as_file().sync_all()?;
        Ok((file, info))
    }

    /// Replaces the collection with one that carries both sides' changes.
    ///
    /// This is the way past a sync where both copies changed. One copy is
    /// the base, so its deletions stay deleted, and only the rows the
    /// other copy changed since `since_usn` are replayed onto it. The
    /// result is uploaded, so both sides end up with the same collection.
    /// A row both copies changed keeps the later modification time, and a
    /// tie keeps the replayed copy's row. A replay the base cannot take
    /// comes back as a conflict for the user to decide.
    #[expect(
        clippy::too_many_arguments,
        reason = "the merge reads the server status, its base USN, and the direction"
    )]
    fn merge_with_remote(
        &mut self,
        status: &RemoteStatus,
        since_usn: i32,
        base: MergeBase,
    ) -> Result<SyncOutcome> {
        self.require_host_key()?;
        let expected_local_mod = self.expected_local_mod.take();
        let (file, downloaded) = self.fetch_remote_collection()?;
        if downloaded.schema_mod_time != status.schema_mod_time {
            // Another upload landed between the meta read and the
            // download. The next sync re-reads the stamps and decides
            // again, which is all a forced choice would add here. A
            // competing upload at the same USN with the same structure
            // stamp is not rejected here: the merged upload takes the
            // next number after the meta read, and the same-USN echo
            // guard reconciles the collision on the next sync.
            return Ok(SyncOutcome::RetryLater {
                reason: "the other collection changed while this sync read it"
                    .to_owned(),
            });
        }
        let (pending, target, scm) = match base {
            MergeBase::Remote => (
                merge::read_pending(&self.collection, since_usn)?,
                file,
                status.schema_mod_time,
            ),
            MergeBase::Local => {
                let pending = merge::read_pending(file.path(), since_usn)?;
                let target = self.copy_local_collection()?;
                // The stamp comes from the copy itself, so the upload
                // describes the file it carries even if a structure edit
                // landed after the decision read the live collection. The
                // install guard still refuses the replacement then, and
                // the next sync merges again from there.
                let scm =
                    read_local_info(target.path(), false)?.schema_mod_time;
                (pending, target, scm)
            }
        };
        let stamps = UploadStamps {
            usn: status.usn.saturating_add(1),
            scm,
            modified: Some(now_ms()?),
        };
        match merge::apply(&merge::Merge {
            path: target.path(),
            pending: &pending,
            since_usn,
            stamps: &stamps,
        }) {
            Ok(()) => {}
            Err(SyncError::Conflict(reason)) => return Ok(conflict(&reason)),
            Err(error) => return Err(error),
        }
        let info = read_local_info(target.path(), false)?;
        // The upload comes first: if it fails, the local collection keeps its
        // pending rows and the next sync merges them again instead of reading
        // them as already published.
        let bytes = fs::read(target.path())?;
        self.send_collection(&bytes)?;
        self.adopt_server_stamps(info.mod_time, stamps.usn, stamps.scm)?;
        self.install(target, expected_local_mod)?;
        self.record_installed();
        Ok(SyncOutcome::Merged)
    }

    /// A checkpointed copy of the live collection, as the file a merge
    /// replays the download's rows onto when the local structure moved.
    fn copy_local_collection(&self) -> Result<NamedTempFile> {
        {
            let connection = Connection::open(&self.collection)?;
            checkpoint(&connection)?;
        }
        let parent = self.collection.parent().unwrap_or_else(|| Path::new("."));
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
        let mut file = Builder::new()
            .prefix(".ranki-sync-")
            .suffix(".anki2")
            .tempfile_in(parent)?;
        fs::copy(&self.collection, file.path())?;
        file.as_file_mut().sync_all()?;
        Ok(file)
    }

    /// Keeps local media in step with `AnkiWeb`.
    ///
    /// Callers run this after the collection sync, so a large media library
    /// never holds up the collection itself. The folder is compared with its
    /// media database first, then files the server added or replaced are
    /// downloaded and files it deleted are removed here, and files this copy
    /// added, changed, or deleted are uploaded.
    ///
    /// Only manifest changes newer than the last checkpoint are fetched, unless
    /// the media folder is empty and needs a refill, or the folder has never
    /// been compared with `AnkiWeb` and needs one walk of the whole manifest.
    /// Each completed group of changes advances the checkpoint, so a refresh
    /// that is closed part way through resumes from there. Batches, which
    /// `AnkiWeb` caps at 25 files, download in parallel when the transport can
    /// clone itself.
    ///
    /// # Errors
    ///
    /// Returns an error when a media request fails, a ZIP cannot be read, or
    /// the state file cannot be written.
    pub fn sync_media(&mut self) -> Result<()> {
        self.require_host_key()?;
        let server_usn = self.media_server_usn()?;
        self.sync_media_with_usn(server_usn)
    }

    /// Keeps local media in step with a server USN the caller already fetched.
    ///
    /// Pass [`RemoteStatus::media_usn`] from [`Self::status`] to avoid another
    /// media begin request. Checkpoints and refills follow the same rules as
    /// [`Self::sync_media`].
    ///
    /// # Errors
    ///
    /// Returns an error when a media request fails, a ZIP cannot be read, or
    /// the state file cannot be written.
    pub fn sync_media_with_usn(&mut self, server_usn: i32) -> Result<()> {
        self.require_host_key()?;
        let empty = self.media_dir_is_empty();
        let untracked = self.scan_media()?;
        let pending = self.media_db()?.has_pending()?;
        let matching = server_usn == self.state.last_media_usn;
        if matching && !self.state.media_refill_needed && !empty && !pending {
            return Ok(());
        }
        if untracked && !empty && self.state.media_scan_usn != 0 {
            // Files that predate the change log were never compared with
            // AnkiWeb. Walk the whole manifest once, so the library the server
            // already has is matched instead of uploaded again.
            self.restart_media_walk()?;
        }
        fs::create_dir_all(&self.media_dir)?;

        let start_usn = self.media_start_usn(server_usn, empty);
        if start_usn < server_usn {
            self.refresh_media(start_usn, server_usn, empty)?;
        }
        let usn = self.send_media_changes(server_usn)?;
        self.finish_media_refresh(usn)
    }

    fn restart_media_walk(&mut self) -> Result<()> {
        self.state.media_scan_usn = 0;
        self.state.media_refill_needed = true;
        self.state.save(&self.state_path)
    }

    /// Manifest cursor the refresh starts from.
    ///
    /// A refill that already reached a checkpoint resumes there, so a download
    /// that lost the network does not walk the whole manifest again. Only an
    /// empty media folder, or a server that moved behind the checkpoint,
    /// restarts the walk.
    const fn media_start_usn(&self, server_usn: i32, empty: bool) -> i32 {
        if empty || self.state.media_scan_usn > server_usn {
            0
        } else {
            self.state.media_scan_usn
        }
    }

    fn scan_media(&mut self) -> Result<bool> {
        let directory = self.media_dir.clone();
        let database = self.media_db()?;
        let untracked = database.untracked()?;
        database.scan(&directory)?;
        Ok(untracked)
    }

    fn media_db(&mut self) -> Result<&mut MediaDb> {
        if self.media_db.is_none() {
            let path = media_db::db_path(&self.media_dir);
            self.media_db = Some(MediaDb::open(&path)?);
        }
        self.media_db.as_mut().map_or_else(
            || {
                Err(SyncError::Io(
                    "media database could not be opened".to_owned(),
                ))
            },
            Ok,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "a refresh needs its cursor, the server's, and the folder state"
    )]
    fn refresh_media(
        &mut self,
        start_usn: i32,
        server_usn: i32,
        empty: bool,
    ) -> Result<()> {
        if empty {
            // Nothing is left on disk, so every server file has to come back
            // even though the rows say this copy already had them.
            self.media_db()?.clear()?;
        }
        if start_usn == 0 {
            self.restart_media_walk()?;
        }
        let missing = self.plan_media_changes(start_usn, server_usn)?;
        let mut plan = DownloadPlan::new(&missing)?;
        self.report_media(MediaProgress {
            done: 0,
            total: plan.total,
        });
        let mut next_group = 0_usize;
        advance_media_checkpoint(self, &plan.groups, &mut next_group)?;
        let workers = (0..MEDIA_DOWNLOAD_WORKERS)
            .filter_map(|_| self.transport.media_download_worker())
            .collect::<Vec<_>>();
        if workers.len() > 1 && plan.bodies.len() > 1 {
            self.download_media_parallel(&mut plan, workers, &mut next_group)?;
        } else {
            self.download_media_sequential(&mut plan, &mut next_group)?;
        }
        // The refill wrote files and dropped the folder's stamp, so record
        // where the folder stands now. Without it the next sync reads the
        // folder as never compared and walks the manifest it just walked.
        self.scan_media()?;
        Ok(())
    }

    fn finish_media_refresh(&mut self, usn: i32) -> Result<()> {
        self.state.last_media_usn = usn;
        self.state.media_scan_usn = usn;
        self.state.media_refill_needed = false;
        self.state.save(&self.state_path)?;
        self.media_db()?.set_usn(usn)
    }

    fn download_media_sequential(
        &mut self,
        plan: &mut DownloadPlan,
        next_group: &mut usize,
    ) -> Result<()> {
        let mut progress = MediaProgress {
            done: 0,
            total: plan.total,
        };
        let bodies = &plan.bodies;
        let expected = &plan.expected;
        let batch_groups = &plan.batch_groups;
        let groups = &mut plan.groups;
        for (index, body) in bodies.iter().enumerate() {
            let response = self.send(SyncMethod::MediaDownload, body)?;
            let batch_expected = batch_expected(expected, index)?;
            let (written, remaining) =
                self.extract(&response, batch_expected)?;
            progress.done = progress.done.saturating_add(written);
            self.report_media(progress);
            self.download_missing(remaining, &mut progress)?;
            finish_media_batch(
                self,
                groups,
                batch_group(batch_groups, index)?,
                next_group,
            )?;
        }
        Ok(())
    }

    #[expect(
        clippy::excessive_nesting,
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "the pool, the batch loop and its bookkeeping stay together"
    )]
    fn download_media_parallel(
        &mut self,
        plan: &mut DownloadPlan,
        workers: Vec<Box<dyn SyncTransport>>,
        next_group: &mut usize,
    ) -> Result<()> {
        let endpoint = self.state.endpoint.clone();
        let mut media_workers = workers
            .into_iter()
            .map(|transport| MediaWorker {
                transport,
                endpoint: endpoint.clone(),
            })
            .collect::<Vec<_>>();
        let width = media_workers.len();
        let pool = ThreadPoolBuilder::new()
            .num_threads(width)
            .build()
            .map_err(|error| SyncError::Io(error.to_string()))?;
        let bodies = &plan.bodies;
        let expected = &plan.expected;
        let batch_groups = &plan.batch_groups;
        let groups = &mut plan.groups;
        let mut progress = MediaProgress {
            done: 0,
            total: plan.total,
        };
        let mut failure = None;
        for (offset, chunk) in bodies.chunks(width).enumerate() {
            let results = pool.install(|| {
                chunk
                    .par_iter()
                    .zip(media_workers.par_iter_mut())
                    .map(|(body, worker)| worker.download(body))
                    .collect::<Vec<_>>()
            });
            let mut shorts: Vec<(usize, media::ExpectedFiles)> = Vec::new();
            for (position, result) in results.into_iter().enumerate() {
                let index =
                    offset.saturating_mul(width).saturating_add(position);
                match result {
                    Ok(response) => {
                        let batch_expected =
                            expected.get(index).ok_or_else(|| {
                                SyncError::Decode(
                                    "media batch has no expected files"
                                        .to_owned(),
                                )
                            })?;
                        let (written, remaining) =
                            self.extract(&response, batch_expected)?;
                        progress.done = progress.done.saturating_add(written);
                        self.report_media(progress);
                        if remaining.is_empty() {
                            finish_media_batch(
                                self,
                                groups,
                                batch_group(batch_groups, index)?,
                                next_group,
                            )?;
                        } else {
                            shorts.push((index, remaining));
                        }
                    }
                    Err(error) => {
                        failure.get_or_insert(error);
                    }
                }
            }
            if let Some(error) = failure {
                return Err(error);
            }
            for (index, remaining) in shorts {
                self.download_missing(remaining, &mut progress)?;
                finish_media_batch(
                    self,
                    groups,
                    batch_group(batch_groups, index)?,
                    next_group,
                )?;
            }
        }
        let redirected = media_workers
            .iter()
            .map(|worker| worker.endpoint.as_str())
            .find(|endpoint| *endpoint != self.state.endpoint);
        if let Some(endpoint) = redirected {
            self.state.endpoint = endpoint.to_owned();
            self.state.save(&self.state_path)?;
        }
        Ok(())
    }

    fn checkpoint_media(&mut self, usn: i32) -> Result<()> {
        if usn <= self.state.media_scan_usn {
            return Ok(());
        }
        self.state.media_scan_usn = usn;
        self.state.save(&self.state_path)
    }

    /// Writes one download ZIP and returns the count written plus the
    /// requested files the server did not include.
    fn extract(
        &mut self,
        response: &SyncResponse,
        expected: &[(String, String)],
    ) -> Result<(usize, media::ExpectedFiles)> {
        let zip = wire::decode(response)?;
        let (files, remaining) =
            media::extract_files(&self.media_dir, &zip, expected)?;
        let directory = self.media_dir.clone();
        self.media_db()?.record_downloaded(&directory, &files)?;
        Ok((files.len(), remaining))
    }

    /// Asks again for the files a short download ZIP left out.
    ///
    /// The server stops at about 2.5 MiB per ZIP, so a batch of 25 files
    /// often comes back with only the first part. Each round writes at
    /// least one file, because a ZIP with none of the requested files is
    /// rejected in [`Self::extract`].
    fn download_missing(
        &mut self,
        mut remaining: media::ExpectedFiles,
        progress: &mut MediaProgress,
    ) -> Result<()> {
        while !remaining.is_empty() {
            let body = wire::frame_json(&media::DownloadRequest {
                files: remaining.iter().map(|(name, _)| name.clone()).collect(),
            })?;
            let response = self.send(SyncMethod::MediaDownload, &body)?;
            let (written, rest) = self.extract(&response, &remaining)?;
            progress.done = progress.done.saturating_add(written);
            self.report_media(*progress);
            remaining = rest;
        }
        Ok(())
    }

    fn media_server_usn(&mut self) -> Result<i32> {
        let body = wire::frame_json(&media::BeginRequest {
            v: meta_client_version(),
        })?;
        let response = self.send(SyncMethod::MediaBegin, &body)?;
        media::parse_begin(&wire::decode(&response)?)
    }

    /// Collects the files each manifest batch tells this copy to download,
    /// applying the deletions and the rows the server already matches.
    #[expect(
        clippy::excessive_nesting,
        reason = "the manifest walk keeps its cursor and errors local"
    )]
    fn plan_media_changes(
        &mut self,
        start_usn: i32,
        server_usn: i32,
    ) -> Result<Vec<MediaChangesGroup>> {
        let mut groups = Vec::new();
        let mut last_usn = start_usn;
        // The newest record per name across the whole walk. A download a
        // later record supersedes (above all a deletion) must not run, or
        // the file comes back after the server deleted it.
        let mut final_sha1: BTreeMap<String, (i32, String)> = BTreeMap::new();
        while last_usn < server_usn {
            let batch = self.media_changes(last_usn)?;
            if batch.is_empty() {
                break;
            }
            let highest = batch
                .iter()
                .map(|change| change.usn)
                .max()
                .unwrap_or_default();
            if highest <= last_usn {
                return Err(SyncError::Decode(
                    "media changes did not advance".to_owned(),
                ));
            }
            last_usn = highest;
            for change in &batch {
                if let Some(name) = media::safe_media_name(&change.fname) {
                    let stale = final_sha1
                        .get(name)
                        .is_none_or(|(usn, _)| change.usn >= *usn);
                    if stale {
                        final_sha1.insert(
                            name.to_owned(),
                            (change.usn, change.sha1.clone()),
                        );
                    }
                }
            }
            let downloads = self.apply_media_changes(&batch)?;
            groups.push(MediaChangesGroup {
                end_usn: highest,
                downloads,
            });
        }
        if last_usn != server_usn {
            return Err(SyncError::Decode(
                "media changes did not reach the server usn".to_owned(),
            ));
        }
        for group in &mut groups {
            group.downloads.retain(|download| {
                final_sha1.get(&download.name).is_some_and(|(_, sha1)| {
                    sha1.eq_ignore_ascii_case(&download.sha1)
                })
            });
        }
        // A name added, deleted, and added again with the same bytes while
        // this copy was away lands here twice. Download it once, from the
        // last group that asked for it.
        let mut seen: HashSet<String> = HashSet::new();
        for group in groups.iter_mut().rev() {
            group
                .downloads
                .retain(|download| seen.insert(download.name.clone()));
        }
        Ok(groups)
    }

    fn media_changes(
        &mut self,
        last_usn: i32,
    ) -> Result<Vec<media::MediaChange>> {
        let body = wire::frame_json(&media::ChangesRequest { last_usn })?;
        let response = self.send(SyncMethod::MediaChanges, &body)?;
        media::parse_changes(&wire::decode(&response)?)
    }

    /// Moves the files the server removed to the trash, records the rows it
    /// already matches, and returns the names to download.
    fn apply_media_changes(
        &mut self,
        batch: &[media::MediaChange],
    ) -> Result<Vec<MediaDownload>> {
        let mut actions = ChangesToApply::default();
        for change in batch {
            self.sort_change(change, &mut actions)?;
        }
        for name in &actions.deletions {
            trash_media(&self.media_dir, name)?;
        }
        let database = self.media_db()?;
        database.forget(&actions.deletions)?;
        database.mark_clean(&actions.clean)?;
        Ok(actions.downloads)
    }

    fn sort_change(
        &mut self,
        change: &media::MediaChange,
        actions: &mut ChangesToApply,
    ) -> Result<()> {
        let Some(name) = media::safe_media_name(&change.fname) else {
            return Ok(());
        };
        let local = self.media_db()?.entry(name)?;
        match required_change(local.as_ref(), &change.sha1) {
            RequiredChange::Nothing => {}
            RequiredChange::Download => actions.downloads.push(MediaDownload {
                name: name.to_owned(),
                sha1: change.sha1.clone(),
            }),
            RequiredChange::Delete => actions.deletions.push(name.to_owned()),
            RequiredChange::Clean => actions.clean.push(name.to_owned()),
        }
        Ok(())
    }

    /// Uploads pending media in batches and returns the server USN it reached.
    #[expect(
        clippy::excessive_nesting,
        reason = "the batch loop exits on three different results"
    )]
    fn send_media_changes(&mut self, mut usn: i32) -> Result<i32> {
        loop {
            let pending = self.media_db()?.pending(media::UPLOAD_BATCH)?;
            if pending.is_empty() {
                return Ok(usn);
            }
            match self.send_media_batch(&pending, usn)? {
                Some(next) => usn = next,
                None => return Ok(usn),
            }
        }
    }

    /// Sends one batch, returning the server USN, or `None` when the server
    /// stopped before it took anything and another batch would not help.
    fn send_media_batch(
        &mut self,
        pending: &[MediaFile],
        usn: i32,
    ) -> Result<Option<i32>> {
        let Some(batch) = self.upload_batch(pending)? else {
            return Ok(Some(usn));
        };
        let body = wire::frame(&media::zip_upload(&batch.entries)?)?;
        let response = self.send(SyncMethod::MediaUpload, &body)?;
        let reply = media::parse_upload(&wire::decode(&response)?)?;
        let processed = reply.processed.min(batch.entries.len());
        let accepted = batch.entries.get(..processed).ok_or_else(|| {
            SyncError::Decode("upload was not counted".to_owned())
        })?;
        let names = |kept: bool| {
            accepted
                .iter()
                .filter(move |entry| entry.data.is_some() == kept)
                .map(|entry| entry.name.clone())
                .collect::<Vec<_>>()
        };
        let clean = names(true);
        let gone = names(false);
        let database = self.media_db()?;
        database.mark_clean(&clean)?;
        // AnkiWeb has no use for a row whose file is gone on both sides.
        database.forget(&gone)?;
        if processed == 0 {
            return Ok(None);
        }
        let count = i32::try_from(processed).unwrap_or(i32::MAX);
        if reply.current_usn == usn.saturating_add(count) {
            return Ok(Some(reply.current_usn));
        }
        Ok(Some(usn))
    }

    /// Reads one batch for upload, dropping entries the server would refuse.
    ///
    /// The batch stops at `AnkiWeb`'s file count or once it holds more bytes
    /// than one upload should, so a folder of large images never sits in
    /// memory at once.
    #[expect(
        clippy::excessive_nesting,
        reason = "the batch stops on a file count, a byte budget, or a refusal"
    )]
    fn upload_batch(
        &mut self,
        pending: &[MediaFile],
    ) -> Result<Option<UploadBatch>> {
        let mut batch = UploadBatch::default();
        let mut refused = Vec::new();
        let mut bytes = 0_usize;
        for file in pending {
            if bytes > media::UPLOAD_TARGET_BYTES {
                break;
            }
            let added = self.add_upload_entry(file, &mut batch, &mut refused);
            bytes = bytes.saturating_add(added);
        }
        if !refused.is_empty() {
            self.media_db()?.forget(&refused)?;
        }
        Ok((!batch.entries.is_empty()).then_some(batch))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one entry needs its row, both output lists, and the batch"
    )]
    fn add_upload_entry(
        &self,
        file: &MediaFile,
        batch: &mut UploadBatch,
        refused: &mut Vec<String>,
    ) -> usize {
        let data = match upload_contents(self.media_dir.join(&file.name), file)
        {
            UploadContents::Data(data) => Some(data),
            UploadContents::Delete => None,
            UploadContents::Refused => {
                refused.push(file.name.clone());
                return 0;
            }
        };
        let added = data.as_ref().map_or(0, Vec::len);
        batch.entries.push(media::UploadEntry {
            name: file.name.clone(),
            data,
        });
        added
    }

    fn report_media(&self, progress: MediaProgress) {
        if let Some(report) = &self.media_progress {
            report(progress);
        }
    }

    /// Whether the folder holds no file `AnkiWeb` carries.
    ///
    /// A stray `.DS_Store` or a leftover staging file must not make a wiped
    /// folder look full, because a folder with known rows and no files is read
    /// as a refill, while a full folder would turn every row into a deletion
    /// and upload that to `AnkiWeb`.
    fn media_dir_is_empty(&self) -> bool {
        let entries = match fs::read_dir(&self.media_dir) {
            Ok(entries) => entries,
            Err(error) => return error.kind() == ErrorKind::NotFound,
        };
        !entries.flatten().any(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(media_db::syncable_name)
        })
    }

    /// Run one safe automatic sync.
    ///
    /// Credentials are used for login only when no host key is stored. Both
    /// sides changing merges automatically when one side kept the shared
    /// structure. The method asks only when the merged result would need a
    /// choice no stamp can make.
    ///
    /// # Errors
    ///
    /// Returns an error when login or metadata retrieval fails for a
    /// non-retryable reason.
    pub fn sync(
        &mut self,
        credentials: Option<Credentials>,
    ) -> Result<SyncOutcome> {
        self.sync_with_media_usn(credentials)
            .map(|synced| synced.outcome)
    }

    /// Run one safe automatic sync and keep the media USN it observed.
    ///
    /// The USN comes from the metadata read that drove this sync, so callers
    /// can pass it to [`Self::sync_media_with_usn`] without another media begin
    /// request. Callers that only need the outcome use [`Self::sync`].
    ///
    /// # Errors
    ///
    /// Returns an error when login or metadata retrieval fails for a
    /// non-retryable reason.
    pub fn sync_with_media_usn(
        &mut self,
        credentials: Option<Credentials>,
    ) -> Result<SyncedCollection> {
        if self.state.host_key.is_empty() && credentials.is_none() {
            return Ok(SyncedCollection {
                outcome: SyncOutcome::Disabled,
                media_usn: 0,
                staged: None,
            });
        }
        if self.state.host_key.is_empty()
            && let Some(supplied) = credentials
        {
            self.login(&supplied)?;
        }
        match self.decide_and_sync() {
            Ok((outcome, media_usn)) => Ok(SyncedCollection {
                outcome,
                media_usn,
                staged: self.take_staged(),
            }),
            Err(SyncError::Offline) => Ok(SyncedCollection {
                outcome: SyncOutcome::Offline,
                media_usn: 0,
                staged: None,
            }),
            Err(error) if error.is_retryable() => {
                self.state.failures = self.state.failures.saturating_add(1);
                self.state.save(&self.state_path)?;
                Ok(SyncedCollection {
                    outcome: SyncOutcome::RetryLater {
                        reason: error.to_string(),
                    },
                    media_usn: 0,
                    staged: None,
                })
            }
            Err(error) => Err(error),
        }
    }

    #[expect(
        clippy::excessive_nesting,
        reason = "the decision order reads top to bottom"
    )]
    fn decide_and_sync(&mut self) -> Result<(SyncOutcome, i32)> {
        // The automatic sync reads without the clock check. Every decision
        // below compares stamps the two copies reported, so a device clock
        // that disagrees with the server cannot steer a choice, and
        // refusing to sync would only wait for the user to fix a clock.
        // `status()` keeps the check for callers that ask directly.
        let status = self.read_status(false)?;
        let media_usn = status.media_usn;
        let last_mod = self.state.last_mod;
        let awaiting_restore = self.state.last_local_mod == Some(0);
        let local = read_local_info(
            &self.collection,
            last_mod.is_none() || awaiting_restore,
        )?;
        self.expected_local_mod = Some(local.mod_time);
        // A restore writes a zero local stamp and clears the remote one,
        // which no recorded stamp matches. The restored copy is not what
        // the server holds, so it takes the no-stamp decision below: an
        // empty or identical side still resolves on its own, and two
        // populated copies ask.
        let Some(last) = last_mod.filter(|_| !awaiting_restore) else {
            return self
                .sync_without_stamp(&status, local)
                .map(|outcome| (outcome, media_usn));
        };
        // Two copies that read the same server USN both upload as the next one,
        // and the later upload replaces the earlier. The number cannot show
        // that, because both writes used it, but the stamp for that number can:
        // the server reports this copy's own stamp until another upload
        // replaces the collection. The local copy is then read as changed from
        // one number below the upload's own, so the rows and the deletions the
        // other copy wrote at that number count as new instead of as history.
        if status.usn == self.state.last_usn && status.mod_time != last {
            let since_usn = self.state.last_usn.saturating_sub(1);
            return self
                .both_changed(&status, local, since_usn)
                .map(|outcome| (outcome, media_usn));
        }
        let local_changed =
            local.mod_time != self.state.last_local_mod.unwrap_or(last);
        let remote_changed = status.mod_time != last;
        if local_changed && remote_changed {
            return self
                .both_changed(&status, local, self.state.last_usn)
                .map(|outcome| (outcome, media_usn));
        }
        if !local_changed && !remote_changed {
            if local.schema_mod_time == status.schema_mod_time {
                self.state.last_scm = Some(local.schema_mod_time);
            }
            self.state.failures = 0;
            self.state.last_success = Some(now_secs()?);
            self.state.save(&self.state_path)?;
            return Ok((SyncOutcome::NoChanges, media_usn));
        }
        if local_changed {
            self.upload_with_status(&status, Stamp::Shared)?;
            return Ok((SyncOutcome::Uploaded, media_usn));
        }
        // Only the remote side moved, and the local stamp still equals
        // the one the last sync covered, so nothing here can be lost by
        // taking the server copy. An older server stamp is a clock
        // artifact on the other device, not a reason to ask.
        self.full_download()?;
        Ok((SyncOutcome::Downloaded, media_usn))
    }

    /// Reconciles the two copies after they both changed.
    ///
    /// A merge replays one side's changed rows onto the other side's copy,
    /// so the side whose structure moved is the base and keeps its
    /// structure. The recorded shared stamp says which side moved. When
    /// neither stamp matches it, both sides changed structure, or none was
    /// recorded, and no replay direction is provably safe.
    ///
    /// The rows are read from `since_usn`, which is the last sync's USN
    /// unless another copy replaced this one's upload.
    #[expect(
        clippy::too_many_arguments,
        reason = "the merge reads the server status, the local stamp, and its base USN"
    )]
    fn both_changed(
        &mut self,
        status: &RemoteStatus,
        local: LocalInfo,
        since_usn: i32,
    ) -> Result<SyncOutcome> {
        if local.schema_mod_time == status.schema_mod_time {
            return self.merge_with_remote(
                status,
                since_usn,
                MergeBase::Remote,
            );
        }
        match self.state.last_scm {
            Some(last) if last == local.schema_mod_time => {
                self.merge_with_remote(status, since_usn, MergeBase::Remote)
            }
            Some(last) if last == status.schema_mod_time => {
                self.merge_with_remote(status, since_usn, MergeBase::Local)
            }
            _ => Ok(conflict(
                "both collections changed their deck or note type structure since the last sync",
            )),
        }
    }

    #[expect(
        clippy::excessive_nesting,
        reason = "the empty and identical cases stay with the decision"
    )]
    fn sync_without_stamp(
        &mut self,
        status: &RemoteStatus,
        local: LocalInfo,
    ) -> Result<SyncOutcome> {
        if local.cards == 0 && status.empty {
            if local.schema_mod_time == status.schema_mod_time {
                self.state.last_scm = Some(local.schema_mod_time);
            }
            self.state.last_mod = Some(status.mod_time);
            self.state.last_local_mod = Some(local.mod_time);
            self.state.last_usn = status.usn;
            self.record_success()?;
            return Ok(SyncOutcome::NoChanges);
        }
        if local.cards == 0 {
            self.full_download()?;
            return Ok(SyncOutcome::Downloaded);
        }
        if status.empty {
            // The server holds no cards, so uploading loses nothing there.
            self.upload_with_status(status, Stamp::Shared)?;
            return Ok(SyncOutcome::Uploaded);
        }
        if local.mod_time == status.mod_time
            && local.schema_mod_time == status.schema_mod_time
            && local.usn == status.usn
        {
            // Both stamps describe the same collection, so neither side
            // holds a change the other lacks. Record the stamps and stop.
            self.state.last_mod = Some(status.mod_time);
            self.state.last_usn = status.usn;
            self.state.last_local_mod = Some(local.mod_time);
            self.state.last_scm = Some(local.schema_mod_time);
            self.record_success()?;
            return Ok(SyncOutcome::NoChanges);
        }
        Ok(conflict(
            "choose whether to keep the local or AnkiWeb collection",
        ))
    }
    const fn require_host_key(&self) -> Result<()> {
        if self.state.host_key.is_empty() {
            Err(SyncError::NoCredentials)
        } else {
            Ok(())
        }
    }

    /// Adopts the server's own stamps after a full upload.
    ///
    /// `AnkiWeb` re-stamps `col.mod` when it stores a collection, so the value
    /// the client sent is not the value the next `sync/meta` reports. Recording
    /// the server's stamp, next to the local one it covers, keeps the next
    /// decision from reading that re-stamp as a second, remote change.
    ///
    /// The USN is the value this upload wrote, so a different one means another
    /// device stored a collection in between. That write is not covered by this
    /// sync, and the next one has to fetch it, so the remote stamp is left
    /// where it was.
    ///
    /// Two devices can write the same number. When the replacing upload lands
    /// between this one and the read below, the stamp recorded here belongs to
    /// that upload, and the next sync reads neither a local nor a remote change
    /// from it. Nothing in the protocol tells the two writes apart, so that one
    /// request wide window stays for the modification stamp. The structure
    /// stamp closes its share of the window: it is adopted only when it
    /// matches the stamp this upload wrote, so a competing upload recorded at
    /// the same number never becomes the shared baseline.
    #[expect(
        clippy::too_many_arguments,
        reason = "adoption reads the local stamp, the upload USN, and its structure stamp together"
    )]
    fn adopt_server_stamps(
        &mut self,
        local_mod: i64,
        usn: i32,
        uploaded_scm: i64,
    ) -> Result<()> {
        let status = self.read_status(false)?;
        // Re-read once when the USN matches. A stamp that moves between
        // the two reads belongs to another device's upload, so leave
        // `last_mod` stale: the same-USN echo guard then routes the next
        // sync into a merge instead of reading no change at all.
        // A confirm read that fails keeps the first read's stamps.
        let adopt =
            status.usn == usn && self.stamp_stable(usn, status.mod_time);
        if adopt {
            self.state.last_mod = Some(status.mod_time);
            self.state.last_scm = (status.schema_mod_time == uploaded_scm)
                .then_some(status.schema_mod_time)
                .or(self.state.last_scm);
        }
        if status.usn == usn {
            self.state.last_usn = status.usn;
        }
        self.state.last_local_mod = Some(local_mod);
        Ok(())
    }

    /// Whether a second read still reports the upload's stamp. A failed
    /// confirm read keeps the first read's stamps.
    fn stamp_stable(&mut self, usn: i32, mod_time: i64) -> bool {
        match self.read_status(false) {
            Ok(confirm) => confirm.usn == usn && confirm.mod_time == mod_time,
            Err(_) => true,
        }
    }
    const fn adopt_download_stamps(&mut self, info: LocalInfo) {
        self.state.last_mod = Some(info.mod_time);
        self.state.last_usn = info.usn;
        self.state.last_local_mod = Some(info.mod_time);
        self.state.last_scm = Some(info.schema_mod_time);
    }

    /// Records a sync whose collection is installed, or hands the stamps to
    /// the replacement the caller installs.
    ///
    /// A checkpoint that cannot be written leaves the next sync with older
    /// stamps, which costs an extra transfer, while failing here would hide a
    /// collection that was already replaced.
    ///
    /// A staged replacement takes the stamps instead, because they describe a
    /// collection the caller has not installed yet. Writing them here would
    /// leave the next sync reading a collection this copy never had, which
    /// turns a refused install into an upload over the server's copy.
    fn record_installed(&mut self) {
        let Some(staged) = &mut self.staged else {
            let _ = self.record_success();
            return;
        };
        if let Ok(stamp) = now_secs() {
            self.state.last_success = Some(stamp);
        }
        self.state.failures = 0;
        staged.stamps = Some(self.state.clone());
    }

    fn record_success(&mut self) -> Result<()> {
        self.state.last_success = Some(now_secs()?);
        self.state.failures = 0;
        self.state.save(&self.state_path)
    }

    fn send(
        &mut self,
        method: SyncMethod,
        body: &[u8],
    ) -> Result<SyncResponse> {
        let request = Request { method, body };
        let (response, redirected) = send_transport(
            &mut self.transport,
            &mut self.state.endpoint,
            request,
        )?;
        if redirected {
            self.state.save(&self.state_path)?;
        }
        Ok(response)
    }

    fn prepare_collection(
        &self,
        stamps: &UploadStamps,
    ) -> Result<(LocalInfo, Vec<u8>)> {
        let mut connection = Connection::open(&self.collection)?;
        register_collations(&connection)?;
        {
            let transaction = connection.transaction()?;
            stamp_for_upload(&transaction, stamps)?;
            transaction.commit()?;
        }
        checkpoint(&connection)?;
        let info = local_info(&connection, false)?;
        connection
            .close()
            .map_err(|(_, error)| SyncError::Database(error.to_string()))?;
        let bytes = fs::read(&self.collection)?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX)
            >= MAX_COLLECTION_BYTES
        {
            return Err(SyncError::TooLarge);
        }
        Ok((info, bytes))
    }

    /// Puts a replacement in place here, or keeps it for the caller.
    ///
    /// A staged replacement also takes the stamps this sync produced, which
    /// [`StagedCollection::install`] writes after the rename.
    fn install(
        &mut self,
        file: NamedTempFile,
        expected_local_mod: Option<i64>,
    ) -> Result<()> {
        if self.stage_install {
            self.staged = Some(StagedCollection {
                file,
                collection: self.collection.clone(),
                expected_local_mod,
                stamps: None,
                state_path: self.state_path.clone(),
            });
            return Ok(());
        }
        install_collection(&self.collection, file, expected_local_mod)
    }
}

/// Replaces the live collection with a staged one.
///
/// The backup is a link to the live file, so anything written before the
/// replacement is in it. The modification check sits next to the rename, which
/// leaves no room for a write to land between them when the caller installs
/// from the thread that writes the collection.
fn install_collection(
    collection: &Path,
    file: NamedTempFile,
    expected_local_mod: Option<i64>,
) -> Result<()> {
    backup_collection(collection)?;
    if let Some(expected) = expected_local_mod
        && read_local_info(collection, false)?.mod_time != expected
    {
        return Err(SyncError::Conflict(String::from(
            "local collection changed during sync",
        )));
    }
    file.persist(collection)
        .map_err(|error| SyncError::Io(error.to_string()))?;
    Ok(())
}

/// Keeps the collection a replacement is about to take away.
fn backup_collection(collection: &Path) -> Result<()> {
    if !collection.exists() {
        return Ok(());
    }
    let backup = collection.with_extension("ranki-sync.bak");
    {
        let connection = Connection::open(collection)?;
        checkpoint(&connection)?;
    }
    if backup.exists() {
        fs::remove_file(&backup)?;
    }
    if fs::hard_link(collection, &backup).is_err() {
        fs::copy(collection, &backup)?;
    }
    Ok(())
}

#[derive(Serialize)]
struct HostKeyRequest<'a> {
    u: &'a str,
    p: &'a str,
}

#[derive(Deserialize)]
struct HostKeyReply {
    key: String,
}

#[derive(Serialize)]
struct MetaRequest<'a> {
    v: u8,
    cv: &'a str,
}

#[derive(Deserialize)]
struct MetaWire {
    #[serde(rename = "mod")]
    mod_time: i64,
    scm: i64,
    usn: i32,
    ts: i64,
    #[serde(flatten)]
    flags: MetaFlags,
    #[serde(default)]
    msg: Option<String>,
    #[serde(rename = "media_usn", default)]
    media_usn: i32,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "the two meta flags are independent server switches"
)]
#[derive(Clone, Copy, Deserialize)]
struct MetaFlags {
    #[serde(default)]
    empty: bool,
    #[serde(default = "true_default")]
    cont: bool,
}

const fn true_default() -> bool {
    true
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LocalInfo {
    mod_time: i64,
    schema_mod_time: i64,
    usn: i32,
    cards: u64,
}

/// Which copy a merge keeps as its base. The base supplies the structure
/// and the deletions, and the other side's changed rows replay onto it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MergeBase {
    /// The download is the base and the local rows replay onto it.
    Remote,
    /// A copy of the local collection is the base and the downloaded
    /// rows replay onto it.
    Local,
}

/// Whether an upload may keep the structure stamp both copies share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stamp {
    /// Keep the shared stamp unless the local structure moved.
    Shared,
    /// Always stamp the current time, for an explicit replacement.
    Renewed,
}

/// What an upload writes into the collection's stamps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadStamps {
    /// The server USN this upload labels its rows with.
    pub usn: i32,
    scm: i64,
    modified: Option<i64>,
}

/// One framed request, ready to send.
#[derive(Clone, Copy)]
struct Request<'a> {
    method: SyncMethod,
    body: &'a [u8],
}

fn send_transport<T: SyncTransport + ?Sized>(
    transport: &mut T,
    endpoint: &mut String,
    request: Request<'_>,
) -> Result<(SyncResponse, bool)> {
    let starting_endpoint = endpoint.clone();
    let mut redirects = 0_u8;
    loop {
        let response = attempt_transport(transport, request)?;
        if response.status != 308 {
            ensure_success(&response, request.method)?;
            return Ok((response, *endpoint != starting_endpoint));
        }
        follow_redirect(transport, endpoint, &response)?;
        redirects = redirects.saturating_add(1);
        if redirects > MAX_REDIRECTS {
            return Err(SyncError::TooManyRedirects);
        }
    }
}

fn follow_redirect<T: SyncTransport + ?Sized>(
    transport: &mut T,
    endpoint: &mut String,
    response: &SyncResponse,
) -> Result<()> {
    let location = response.header("location").ok_or_else(|| {
        SyncError::Network("redirect response has no location".to_owned())
    })?;
    let redirected_endpoint = normalize_endpoint(location)?;
    transport.set_endpoint(&redirected_endpoint)?;
    *endpoint = redirected_endpoint;
    Ok(())
}

fn attempt_transport<T: SyncTransport + ?Sized>(
    transport: &mut T,
    request: Request<'_>,
) -> Result<SyncResponse> {
    let policy = transport.retry_policy();
    let mut attempt = 0_u8;
    let Request { method, body } = request;
    loop {
        let result = transport.call(method, body);
        let retry =
            is_retryable_result(&result, method) && attempt < policy.retries;
        if !retry {
            return result;
        }
        let delay = policy
            .backoff
            .saturating_mul(u32::from(attempt).saturating_add(1));
        sleep(delay);
        attempt = attempt.saturating_add(1);
    }
}

/// What one server manifest change asks of this copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RequiredChange {
    /// The two copies already agree.
    Nothing,
    /// This copy lacks the server's file, or has an older version of it.
    Download,
    /// The server deleted a file this copy still had.
    Delete,
    /// This copy's pending upload is already the server's copy.
    Clean,
}

/// Picks what a manifest change needs, matching Anki's rules.
///
/// A file both copies changed keeps the server's version, unless this copy has
/// a deletion pending: then the deletion is uploaded and the server's copy is
/// taken, depending on which side still has a file.
fn required_change(
    known: Option<&MediaFile>,
    remote_sha1: &str,
) -> RequiredChange {
    let Some(file) = known else {
        return if remote_sha1.is_empty() {
            RequiredChange::Nothing
        } else {
            RequiredChange::Download
        };
    };
    let server_deleted = remote_sha1.is_empty();
    if file.sha1.is_none() {
        return if server_deleted {
            RequiredChange::Delete
        } else {
            RequiredChange::Download
        };
    }
    if server_deleted {
        return if file.pending {
            RequiredChange::Nothing
        } else {
            RequiredChange::Delete
        };
    }
    let same = file
        .sha1
        .as_deref()
        .is_some_and(|sha1| sha1.eq_ignore_ascii_case(remote_sha1));
    match (same, file.pending) {
        (true, true) => RequiredChange::Clean,
        (true, false) => RequiredChange::Nothing,
        (false, _) => RequiredChange::Download,
    }
}

/// One batch of media files and deletions ready for upload.
#[derive(Default)]
struct UploadBatch {
    entries: Vec<media::UploadEntry>,
}

/// What one manifest batch asks this copy to do.
#[derive(Default)]
struct ChangesToApply {
    downloads: Vec<MediaDownload>,
    deletions: Vec<String>,
    clean: Vec<String>,
}

/// What an upload batch carries for one file.
enum UploadContents {
    Data(Vec<u8>),
    Delete,
    Refused,
}

/// Reads a pending file's bytes for upload.
///
/// A file that is gone counts as a deletion, because the server may still have
/// it. An empty or oversized file is refused, since `AnkiWeb` would reject the
/// whole batch. A file this process cannot read, or one whose name the server
/// cannot carry, is refused too: Anki drops the same entries rather than
/// stopping every later sync on them.
fn upload_contents(path: PathBuf, file: &MediaFile) -> UploadContents {
    if file.sha1.is_none() {
        return UploadContents::Delete;
    }
    if !unicode_normalization::is_nfc(&file.name) {
        return UploadContents::Refused;
    }
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return UploadContents::Delete;
        }
        Err(_) => return UploadContents::Refused,
    };
    let usable = !data.is_empty()
        && u64::try_from(data.len()).unwrap_or(u64::MAX)
            <= media::MAX_UPLOAD_FILE_BYTES;
    if usable {
        UploadContents::Data(data)
    } else {
        UploadContents::Refused
    }
}

/// Moves a file the server dropped into the trash folder beside the media
/// folder, as Anki does.
///
/// The file stays recoverable there, so a deletion another device made is not
/// the one place this change destroys something without an undo.
fn trash_media(media_dir: &Path, name: &str) -> Result<()> {
    let trash = media_dir.with_file_name("media.trash");
    fs::create_dir_all(&trash)?;
    match fs::rename(media_dir.join(name), trash.join(name)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// One file to download, with the hash the manifest says it must have.
#[derive(Clone)]
struct MediaDownload {
    name: String,
    sha1: String,
}

/// One manifest batch of files to download, tagged with its last USN.
struct MediaChangesGroup {
    end_usn: i32,
    downloads: Vec<MediaDownload>,
}

/// Download state for one manifest batch.
struct MediaGroup {
    end_usn: i32,
    remaining: usize,
    done: bool,
}

/// Media batches and their framed requests for one refresh.
struct DownloadPlan {
    bodies: Vec<Vec<u8>>,
    expected: Vec<Vec<(String, String)>>,
    batch_groups: Vec<usize>,
    groups: Vec<MediaGroup>,
    total: usize,
}

impl DownloadPlan {
    #[expect(
        clippy::excessive_nesting,
        reason = "each manifest group builds its own framed batches"
    )]
    fn new(missing: &[MediaChangesGroup]) -> Result<Self> {
        let mut bodies = Vec::new();
        let mut expected = Vec::new();
        let mut batch_groups = Vec::new();
        let mut groups = Vec::new();
        let mut total = 0_usize;
        for (index, group) in missing.iter().enumerate() {
            let count = group.downloads.len().div_ceil(media::DOWNLOAD_BATCH);
            for files in group.downloads.chunks(media::DOWNLOAD_BATCH) {
                bodies.push(wire::frame_json(&media::DownloadRequest {
                    files: files.iter().map(|file| file.name.clone()).collect(),
                })?);
                expected.push(
                    files
                        .iter()
                        .map(|file| (file.name.clone(), file.sha1.clone()))
                        .collect(),
                );
                batch_groups.push(index);
            }
            total = total.saturating_add(group.downloads.len());
            groups.push(MediaGroup {
                end_usn: group.end_usn,
                remaining: count,
                done: count == 0,
            });
        }
        Ok(Self {
            bodies,
            expected,
            batch_groups,
            groups,
            total,
        })
    }
}

fn batch_group(groups: &[usize], index: usize) -> Result<usize> {
    groups.get(index).copied().ok_or_else(|| {
        SyncError::Decode("media batch has no manifest group".to_owned())
    })
}

fn batch_expected(
    expected: &[Vec<(String, String)>],
    index: usize,
) -> Result<&[(String, String)]> {
    expected.get(index).map(Vec::as_slice).ok_or_else(|| {
        SyncError::Decode("media batch has no expected files".to_owned())
    })
}

/// One parallel media download worker: a transport and the endpoint it saw.
struct MediaWorker {
    transport: Box<dyn SyncTransport>,
    endpoint: String,
}

impl MediaWorker {
    fn download(&mut self, body: &[u8]) -> Result<SyncResponse> {
        let request = Request {
            method: SyncMethod::MediaDownload,
            body,
        };
        let (response, _) =
            send_transport(&mut *self.transport, &mut self.endpoint, request)?;
        Ok(response)
    }
}

fn advance_media_checkpoint<T: SyncTransport>(
    client: &mut SyncClient<T>,
    groups: &[MediaGroup],
    next_group: &mut usize,
) -> Result<()> {
    while let Some(group) = groups.get(*next_group) {
        if !group.done {
            break;
        }
        client.checkpoint_media(group.end_usn)?;
        *next_group = next_group.saturating_add(1);
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "checkpoint state travels with the media refresh"
)]
fn finish_media_batch<T: SyncTransport>(
    client: &mut SyncClient<T>,
    groups: &mut [MediaGroup],
    group_index: usize,
    next_group: &mut usize,
) -> Result<()> {
    let Some(group) = groups.get_mut(group_index) else {
        return Err(SyncError::Decode(
            "media batch has no manifest group".to_owned(),
        ));
    };
    group.remaining = group.remaining.saturating_sub(1);
    if group.remaining == 0 {
        group.done = true;
    }
    advance_media_checkpoint(client, groups, next_group)
}

fn conflict(reason: &str) -> SyncOutcome {
    SyncOutcome::Conflict {
        reason: reason.to_owned(),
    }
}

fn is_retryable_result(
    result: &Result<SyncResponse>,
    method: SyncMethod,
) -> bool {
    match result {
        Ok(response) => {
            is_server_error(response.status) && method != SyncMethod::Upload
        }
        Err(error) => error.is_retryable() && method != SyncMethod::Upload,
    }
}

fn ensure_success(response: &SyncResponse, method: SyncMethod) -> Result<()> {
    if (200..300).contains(&response.status) {
        Ok(())
    } else {
        Err(map_status(response.status, &response.body, method))
    }
}

/// Stamps a collection for upload.
///
/// Pending rows are relabelled to the upload's USN so a client that only pulls
/// changes sees them. Graves are kept, for the same reason. The structure stamp
/// is written as given, and only `modified` rewrites the collection's own
/// modification time.
pub fn stamp_for_upload(
    connection: &Connection,
    stamps: &UploadStamps,
) -> Result<()> {
    for table in ["notes", "cards", "revlog"] {
        if table_exists(connection, table)? {
            let statement =
                format!("UPDATE {table} SET usn = ?1 WHERE usn = -1");
            connection.execute(&statement, params![stamps.usn])?;
        }
    }
    if table_exists(connection, "graves")? {
        connection.execute(
            "UPDATE graves SET usn = ?1 WHERE usn = -1",
            params![stamps.usn],
        )?;
    }
    let now = now_ms()?;
    match stamps.modified {
        Some(modified) => connection.execute(
            "UPDATE col SET usn = ?1, scm = ?2, ls = ?3, mod = ?4 WHERE id = 1",
            params![stamps.usn, stamps.scm, now, modified],
        )?,
        None => connection.execute(
            "UPDATE col SET usn = ?1, scm = ?2, ls = ?3 WHERE id = 1",
            params![stamps.usn, stamps.scm, now],
        )?,
    };
    Ok(())
}

/// Folds the write-ahead log into the collection file before it is read.
///
/// A blocked checkpoint leaves committed rows in the log only, and the file
/// read that follows would then carry an older collection. The window keeps
/// its own connection open, so a checkpoint can be briefly blocked by a
/// reader; retry a few times before calling the upload unsafe.
pub fn checkpoint(connection: &Connection) -> Result<()> {
    for attempt in 0..CHECKPOINT_TRIES {
        let busy: i64 = connection.query_row(
            "PRAGMA wal_checkpoint(TRUNCATE)",
            [],
            |row| row.get(0),
        )?;
        if busy == 0 {
            return Ok(());
        }
        if attempt.saturating_add(1) < CHECKPOINT_TRIES {
            sleep(CHECKPOINT_PAUSE);
        }
    }
    Err(SyncError::Database("wal checkpoint was busy".to_owned()))
}

fn read_local_info(path: &Path, count_cards: bool) -> Result<LocalInfo> {
    if !path.exists() {
        return Ok(LocalInfo::default());
    }
    let connection =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    register_collations(&connection)?;
    local_info(&connection, count_cards)
}

pub fn register_collations(connection: &Connection) -> Result<()> {
    connection.create_collation("unicase", |left, right| {
        unicase::UniCase::new(left).cmp(&unicase::UniCase::new(right))
    })?;
    Ok(())
}
fn local_info(connection: &Connection, count_cards: bool) -> Result<LocalInfo> {
    let (mod_time, schema_mod_time, usn): (i64, i64, i32) = connection
        .query_row("SELECT mod, scm, usn FROM col WHERE id = 1", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
    let cards = if count_cards && table_exists(connection, "cards")? {
        let count: i64 =
            connection.query_row("SELECT count(*) FROM cards", [], |row| {
                row.get(0)
            })?;
        u64::try_from(count).unwrap_or_default()
    } else {
        0
    };
    Ok(LocalInfo {
        mod_time,
        schema_mod_time,
        usn,
        cards,
    })
}

fn table_exists(connection: &Connection, name: &str) -> Result<bool> {
    let found = connection
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |_| Ok(()),
        )
        .optional()?;
    Ok(found.is_some())
}

fn validate_download(path: &Path) -> Result<LocalInfo> {
    let connection =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    register_collations(&connection)?;
    let check: String =
        connection.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if !check.eq_ignore_ascii_case("ok") {
        return Err(SyncError::Database(
            "downloaded collection failed quick_check".to_owned(),
        ));
    }
    let info = local_info(&connection, false)?;
    connection.execute("UPDATE col SET ls = mod WHERE id = 1", [])?;
    connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
        row.get::<_, i64>(0)
    })?;
    connection
        .close()
        .map_err(|(_, error)| SyncError::Database(error.to_string()))?;
    Ok(info)
}

fn map_status(status: u16, body: &[u8], method: SyncMethod) -> SyncError {
    let message = server_message(body);
    match status {
        401 | 403 => SyncError::Auth,
        400 => SyncError::DatabaseCheck(message),
        409 => SyncError::Conflict(message),
        501 => SyncError::ClientTooOld,
        500..=599 => SyncError::Server { status, message },
        _ => {
            if method == SyncMethod::Upload && message.is_empty() {
                SyncError::ServerMessage("upload was not accepted".to_owned())
            } else {
                SyncError::ServerMessage(message)
            }
        }
    }
}

fn server_message(body: &[u8]) -> String {
    String::from_utf8_lossy(body)
        .trim()
        .chars()
        .take(256)
        .collect()
}

fn is_server_error(status: u16) -> bool {
    (500..600).contains(&status)
}

fn now_secs() -> Result<i64> {
    ranki_model::now_secs().map_err(|clock_error| match clock_error {
        ranki_model::ClockError::BeforeEpoch(error) => {
            SyncError::State(error.to_string())
        }
        ranki_model::ClockError::OutOfRange => {
            SyncError::State("clock is out of range".to_owned())
        }
    })
}

fn now_ms() -> Result<i64> {
    ranki_model::now_ms().map_err(|clock_error| match clock_error {
        ranki_model::ClockError::BeforeEpoch(error) => {
            SyncError::State(error.to_string())
        }
        ranki_model::ClockError::OutOfRange => {
            SyncError::State("clock is out of range".to_owned())
        }
    })
}
