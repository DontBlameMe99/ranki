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
use std::result::Result as StdResult;
use std::sync::Arc;
use std::thread::sleep;
use std::time::Duration;
use tempfile::{Builder, NamedTempFile};

const CLOCK_SKEW_SECONDS: i64 = 300;
const MAX_REDIRECTS: u8 = 3;
const MEDIA_DOWNLOAD_WORKERS: usize = 8;

const CHECKPOINT_TRIES: u8 = 3;
const CHECKPOINT_PAUSE: Duration = Duration::from_millis(50);

#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    username: String,
    password: String,
}

impl Credentials {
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteStatus {
    /// In milliseconds.
    pub mod_time: i64,
    /// In milliseconds.
    pub schema_mod_time: i64,
    pub usn: i32,
    /// Unix seconds.
    pub server_time: i64,
    pub empty: bool,
    pub media_usn: i32,
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncOutcome {
    Disabled,
    NoChanges,
    Uploaded,
    Downloaded,
    Merged,
    Conflict { reason: String },
    Offline,
    RetryLater { reason: String },
}

impl SyncOutcome {
    #[must_use]
    pub const fn is_settled(&self) -> bool {
        matches!(
            self,
            Self::NoChanges | Self::Uploaded | Self::Downloaded | Self::Merged
        )
    }
}

#[derive(Debug)]
pub struct SyncedCollection {
    pub outcome: SyncOutcome,
    /// Zero when no metadata read chose this sync.
    pub media_usn: i32,
    pub staged: Option<StagedCollection>,
}

/// A write between the modification check and the rename goes to the replaced file and is lost.
/// `stage_install` leaves it for the writer thread, so check and rename run together.
#[derive(Debug)]
pub struct StagedCollection {
    file: NamedTempFile,
    collection: PathBuf,
    expected_local_mod: Option<i64>,
    stamps: Option<SyncState>,
    state_path: PathBuf,
}

impl StagedCollection {
    /// Conflict if the live collection changed since the sync read it;
    /// both copies are then left as they were.
    pub fn install(self) -> Result<()> {
        install_collection(
            &self.collection,
            self.file,
            self.expected_local_mod,
        )?;
        // A state file that cannot be written costs the next sync an extra transfer; failing here would hide a collection already replaced.
        if let Some(stamps) = self.stamps {
            let _ = stamps.save(&self.state_path);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaProgress {
    pub done: usize,
    pub total: usize,
}

pub type MediaProgressFn = Arc<dyn Fn(MediaProgress) + Send + Sync>;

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

    #[must_use]
    pub const fn transport(&self) -> &T {
        &self.transport
    }

    pub fn set_media_progress(&mut self, report: MediaProgressFn) {
        self.media_progress = Some(report);
    }

    /// Take the staged replacement back to the thread that writes the collection and install it there.
    pub const fn stage_install(&mut self) {
        self.stage_install = true;
    }

    #[must_use]
    pub const fn take_staged(&mut self) -> Option<StagedCollection> {
        self.staged.take()
    }

    #[must_use]
    pub const fn state(&self) -> &SyncState {
        &self.state
    }

    #[must_use]
    pub fn collection(&self) -> &Path {
        &self.collection
    }

    #[must_use]
    pub fn media_dir(&self) -> &Path {
        &self.media_dir
    }

    /// Only the host key is persisted; credentials never reach disk.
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

    pub fn status(&mut self) -> Result<RemoteStatus> {
        self.read_status(true)
    }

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

    /// Replaces the server copy whole, including deletions.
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
            // A collection can hold a stamp ahead of the clock, so the renewed value counts from the one it replaces.
            now_ms()?.max(local.schema_mod_time.saturating_add(1))
        };
        Ok(UploadStamps {
            usn: status.usn.saturating_add(1),
            scm,
            modified: None,
        })
    }

    /// Media is not part of this call; run `sync_media` afterwards.
    pub fn full_download(&mut self) -> Result<()> {
        self.require_host_key()?;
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

    /// The base side keeps its structure and deletions; only rows the other side changed
    /// since the last sync replay onto it.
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
            // A same-USN competing upload is reconciled by the echo guard on the next sync, not rejected here.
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
        // Upload first: if it fails, local pending rows stay pending instead of reading as already published.
        let bytes = fs::read(target.path())?;
        self.send_collection(&bytes)?;
        self.adopt_server_stamps(info.mod_time, stamps.usn, stamps.scm)?;
        self.install(target, expected_local_mod)?;
        self.record_installed();
        Ok(SyncOutcome::Merged)
    }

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

    /// Run after the collection sync, so a large media library never holds up the collection.
    pub fn sync_media(&mut self) -> Result<()> {
        self.require_host_key()?;
        let server_usn = self.media_server_usn()?;
        self.sync_media_with_usn(server_usn)
    }

    /// Pass the media USN already observed to avoid a second media begin request.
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
            // Files predating the change log were never compared with AnkiWeb: walk the whole manifest once instead of re-uploading the library.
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

    /// `AnkiWeb` stops a download ZIP at about 2.5 MiB, so batches usually come back short.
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
        // Only the newest record per name may run: a download a later record supersedes (above all a deletion) would resurrect the file.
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

    /// A stray `.DS_Store` or staging file must not make a wiped folder look full.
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

    /// Credentials log in only when no host key is stored.
    pub fn sync(
        &mut self,
        credentials: Option<Credentials>,
    ) -> Result<SyncOutcome> {
        self.sync_with_media_usn(credentials)
            .map(|synced| synced.outcome)
    }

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
        // The automatic sync compares only stamps both copies reported, so a device clock off from the server cannot steer it.
        let status = self.read_status(false)?;
        let media_usn = status.media_usn;
        let last_mod = self.state.last_mod;
        let awaiting_restore = self.state.last_local_mod == Some(0);
        let local = read_local_info(
            &self.collection,
            last_mod.is_none() || awaiting_restore,
        )?;
        self.expected_local_mod = Some(local.mod_time);
        // A restore writes a zero local stamp that no recorded stamp matches, so it takes the no-stamp decision below.
        let Some(last) = last_mod.filter(|_| !awaiting_restore) else {
            return self
                .sync_without_stamp(&status, local)
                .map(|outcome| (outcome, media_usn));
        };
        // Two copies that read the same USN both upload as the next number, and the later replaces the earlier.
        // The stamp for that number, reported as this copy's own until replaced, is what tells them apart.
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
        self.full_download()?;
        Ok((SyncOutcome::Downloaded, media_usn))
    }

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
            self.upload_with_status(status, Stamp::Shared)?;
            return Ok(SyncOutcome::Uploaded);
        }
        if local.mod_time == status.mod_time
            && local.schema_mod_time == status.schema_mod_time
            && local.usn == status.usn
        {
            self.state.last_mod = Some(status.mod_time);
            self.state.last_usn = status.usn;
            self.state.last_local_mod = Some(local.mod_time);
            self.state.last_scm = Some(local.schema_mod_time);
            self.record_success()?;
            return Ok(SyncOutcome::NoChanges);
        }
        // Our own upload whose stamp confirmation failed left no recorded
        // server stamp, but the local copy has not moved since that upload
        // and both sides report the uploaded USN. Merge the copies back
        // instead of asking for a manual choice.
        if self.state.last_usn > 0
            && self.state.last_usn == status.usn
            && self.state.last_local_mod == Some(local.mod_time)
            && local.schema_mod_time == status.schema_mod_time
        {
            let since_usn = status.usn.saturating_sub(1);
            return self.both_changed(status, local, since_usn);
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

    /// `AnkiWeb` re-stamps col.mod when it stores a collection, so adopt the server's stamp.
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
        // Re-read once when the USN matches; a stamp that moves between reads belongs to another upload, so leave last_mod stale for the echo guard. A failed confirm read counts as moved.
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

    fn stamp_stable(&mut self, usn: i32, mod_time: i64) -> bool {
        match self.read_status(false) {
            Ok(confirm) => confirm.usn == usn && confirm.mod_time == mod_time,
            Err(_) => false,
        }
    }
    const fn adopt_download_stamps(&mut self, info: LocalInfo) {
        self.state.last_mod = Some(info.mod_time);
        self.state.last_usn = info.usn;
        self.state.last_local_mod = Some(info.mod_time);
        self.state.last_scm = Some(info.schema_mod_time);
    }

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum MergeBase {
    Remote,
    Local,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stamp {
    Shared,
    Renewed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadStamps {
    pub usn: i32,
    scm: i64,
    modified: Option<i64>,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RequiredChange {
    Nothing,
    Download,
    Delete,
    Clean,
}

/// A file both copies changed keeps the server version, unless this copy has a deletion pending.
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

#[derive(Default)]
struct UploadBatch {
    entries: Vec<media::UploadEntry>,
}

#[derive(Default)]
struct ChangesToApply {
    downloads: Vec<MediaDownload>,
    deletions: Vec<String>,
    clean: Vec<String>,
}

enum UploadContents {
    Data(Vec<u8>),
    Delete,
    Refused,
}

/// A file gone from disk counts as a deletion; empty or oversized refuses,
/// since `AnkiWeb` would reject the whole batch.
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

fn trash_media(media_dir: &Path, name: &str) -> Result<()> {
    let trash = media_dir.with_file_name("media.trash");
    fs::create_dir_all(&trash)?;
    match fs::rename(media_dir.join(name), trash.join(name)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[derive(Clone)]
struct MediaDownload {
    name: String,
    sha1: String,
}

struct MediaChangesGroup {
    end_usn: i32,
    downloads: Vec<MediaDownload>,
}

struct MediaGroup {
    end_usn: i32,
    remaining: usize,
    done: bool,
}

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

/// Pending rows are relabelled to the upload USN, and graves are kept, so change-pullers see them.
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

/// A blocked checkpoint leaves committed rows in the WAL only,
/// and a file read after it would carry an older collection.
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

fn clock_seen(value: StdResult<i64, ranki_model::ClockError>) -> Result<i64> {
    value.map_err(|clock_error| match clock_error {
        ranki_model::ClockError::BeforeEpoch(error) => {
            SyncError::State(error.to_string())
        }
        ranki_model::ClockError::OutOfRange => {
            SyncError::State("clock is out of range".to_owned())
        }
    })
}

fn now_secs() -> Result<i64> {
    clock_seen(ranki_model::now_secs())
}

fn now_ms() -> Result<i64> {
    clock_seen(ranki_model::now_ms())
}
