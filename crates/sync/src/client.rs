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
use rayon::iter::{
    IndexedParallelIterator, IntoParallelRefIterator,
    IntoParallelRefMutIterator, ParallelIterator,
};
use rayon::{ThreadPool, ThreadPoolBuilder};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs;
use std::io::{ErrorKind, Write};
use std::mem;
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

#[derive(Clone, Debug)]
pub struct SyncPaths {
    collection: PathBuf,
    media_dir: PathBuf,
    state_path: PathBuf,
}

impl SyncPaths {
    #[must_use]
    pub fn new(collection: &Path, media_dir: &Path, state_path: &Path) -> Self {
        Self {
            collection: collection.to_path_buf(),
            media_dir: media_dir.to_path_buf(),
            state_path: state_path.to_path_buf(),
        }
    }

    #[must_use]
    pub fn collection(&self) -> &Path {
        &self.collection
    }

    #[must_use]
    pub fn media_dir(&self) -> &Path {
        &self.media_dir
    }

    #[must_use]
    pub fn state_path(&self) -> &Path {
        &self.state_path
    }

    fn load_state(&self) -> Result<SyncState> {
        SyncState::load(&self.state_path)
    }

    fn save_state(&self, state: &SyncState) -> Result<()> {
        state.save(&self.state_path)
    }

    fn media_db_path(&self) -> PathBuf {
        media_db::db_path(&self.media_dir)
    }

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

    fn read_local_info(&self, count_cards: bool) -> Result<LocalInfo> {
        read_local_info(&self.collection, count_cards)
    }

    fn stage_file(&self) -> Result<NamedTempFile> {
        let parent = self.collection.parent().unwrap_or_else(|| Path::new("."));
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
        Ok(Builder::new()
            .prefix(".ranki-sync-")
            .suffix(".anki2")
            .tempfile_in(parent)?)
    }

    fn stage_copy(&self) -> Result<NamedTempFile> {
        {
            let connection = Connection::open(&self.collection)?;
            checkpoint(&connection)?;
        }
        let mut file = self.stage_file()?;
        fs::copy(&self.collection, file.path())?;
        file.as_file_mut().sync_all()?;
        Ok(file)
    }

    fn backup(&self) -> Result<()> {
        if !self.collection.exists() {
            return Ok(());
        }
        let backup = self.collection.with_extension("ranki-sync.bak");
        {
            let connection = Connection::open(&self.collection)?;
            checkpoint(&connection)?;
        }
        if backup.exists() {
            fs::remove_file(&backup)?;
        }
        if fs::hard_link(&self.collection, &backup).is_err() {
            fs::copy(&self.collection, &backup)?;
        }
        Ok(())
    }

    fn install(
        &self,
        file: NamedTempFile,
        expected_local_mod: Option<i64>,
    ) -> Result<()> {
        self.backup()?;
        if let Some(expected) = expected_local_mod
            && read_local_info(&self.collection, false)?.mod_time != expected
        {
            return Err(SyncError::Conflict(String::from(
                "local collection changed during sync",
            )));
        }
        file.persist(&self.collection)
            .map_err(|error| SyncError::Io(error.to_string()))?;
        Ok(())
    }
}

/// A write between the modification check and the rename goes to the replaced file and is lost.
/// `stage_install` leaves it for the writer thread, so check and rename run together.
#[derive(Debug)]
pub struct StagedCollection {
    file: NamedTempFile,
    paths: SyncPaths,
    expected_local_mod: Option<i64>,
    stamps: Option<SyncState>,
}

impl StagedCollection {
    /// Conflict if the live collection changed since the sync read it;
    /// both copies are then left as they were.
    pub fn install(self) -> Result<()> {
        self.paths.install(self.file, self.expected_local_mod)?;
        // A state file that cannot be written costs the next sync an extra transfer; failing here would hide a collection already replaced.
        if let Some(stamps) = self.stamps {
            let _ = self.paths.save_state(&stamps);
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
    paths: SyncPaths,
    media_progress: Option<MediaProgressFn>,
    expected_local_mod: Option<i64>,
    stage_install: bool,
    staged: Option<StagedCollection>,
    media_db: Option<MediaDb>,
}

impl<T: SyncTransport> SyncClient<T> {
    pub fn new(transport: T, paths: SyncPaths) -> Result<Self> {
        let mut transport = transport;
        let state = paths.load_state()?;
        transport.set_endpoint(&state.endpoint)?;
        transport.set_host_key(&state.host_key);
        Ok(Self {
            transport,
            state,
            paths,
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
        self.paths.collection()
    }

    #[must_use]
    pub fn media_dir(&self) -> &Path {
        self.paths.media_dir()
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
        self.paths.save_state(&self.state)?;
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
        self.adopt_server_stamps(info.mod_time, &stamps)?;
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
        let local = self.paths.read_local_info(false)?;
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
        self.expected_local_mod =
            Some(self.paths.read_local_info(false)?.mod_time);
        // The redirect host answers download with 303 and no location, so follow the meta redirect first.
        self.read_status(false)?;
        self.download_after_status()
    }

    fn download_after_status(&mut self) -> Result<()> {
        let expected_local_mod = match self.expected_local_mod.take() {
            Some(expected) => Some(expected),
            None => Some(self.paths.read_local_info(false)?.mod_time),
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
        let mut file = self.paths.stage_file()?;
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
    fn merge_with_remote(
        &mut self,
        status: &RemoteStatus,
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
        let since_usn = base.since_usn;
        let (pending, target, scm) = match base.side {
            MergeSide::Remote => (
                merge::read_pending(self.paths.collection(), since_usn)?,
                file,
                status.schema_mod_time,
            ),
            MergeSide::Local => {
                let pending = merge::read_pending(file.path(), since_usn)?;
                let target = self.paths.stage_copy()?;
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
        self.adopt_server_stamps(info.mod_time, &stamps)?;
        self.install(target, expected_local_mod)?;
        self.record_installed();
        Ok(SyncOutcome::Merged)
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
        let empty = self.paths.media_dir_is_empty();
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
        fs::create_dir_all(self.paths.media_dir())?;

        let refresh =
            MediaRefresh::new(server_usn, self.state.media_scan_usn, empty);
        if refresh.needed() {
            self.refresh_media(refresh)?;
        }
        let usn = self.send_media_changes(server_usn)?;
        self.finish_media_refresh(usn)
    }

    fn restart_media_walk(&mut self) -> Result<()> {
        self.state.media_scan_usn = 0;
        self.state.media_refill_needed = true;
        self.paths.save_state(&self.state)
    }

    fn scan_media(&mut self) -> Result<bool> {
        let directory = self.paths.media_dir().to_path_buf();
        let database = self.media_db()?;
        let untracked = database.untracked()?;
        database.scan(&directory)?;
        Ok(untracked)
    }

    fn media_db(&mut self) -> Result<&mut MediaDb> {
        if self.media_db.is_none() {
            let path = self.paths.media_db_path();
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

    fn refresh_media(&mut self, refresh: MediaRefresh) -> Result<()> {
        if refresh.empty {
            self.media_db()?.clear()?;
        }
        if refresh.start_usn == 0 {
            self.restart_media_walk()?;
        }
        let missing =
            self.plan_media_changes(refresh.start_usn, refresh.server_usn)?;
        let workers = (0..MEDIA_DOWNLOAD_WORKERS)
            .filter_map(|_| self.transport.media_download_worker())
            .collect::<Vec<_>>();
        let run = MediaDownloadRun::new(self, &missing)?;
        run.download(workers)?;
        self.scan_media()?;
        Ok(())
    }

    fn finish_media_refresh(&mut self, usn: i32) -> Result<()> {
        self.state.last_media_usn = usn;
        self.state.media_scan_usn = usn;
        self.state.media_refill_needed = false;
        self.paths.save_state(&self.state)?;
        self.media_db()?.set_usn(usn)
    }

    fn checkpoint_media(&mut self, usn: i32) -> Result<()> {
        if usn <= self.state.media_scan_usn {
            return Ok(());
        }
        self.state.media_scan_usn = usn;
        self.paths.save_state(&self.state)
    }

    fn adopt_endpoint(&mut self, endpoint: &str) -> Result<()> {
        if self.state.endpoint == endpoint {
            return Ok(());
        }
        endpoint.clone_into(&mut self.state.endpoint);
        self.paths.save_state(&self.state)
    }

    fn extract(
        &mut self,
        response: &SyncResponse,
        expected: &[(String, String)],
    ) -> Result<(usize, media::ExpectedFiles)> {
        let zip = wire::decode(response)?;
        let (files, remaining) =
            media::extract_files(self.paths.media_dir(), &zip, expected)?;
        let directory = self.paths.media_dir().to_path_buf();
        self.media_db()?.record_downloaded(&directory, &files)?;
        Ok((files.len(), remaining))
    }

    fn media_server_usn(&mut self) -> Result<i32> {
        let body = wire::frame_json(&media::BeginRequest {
            v: meta_client_version(),
        })?;
        let response = self.send(SyncMethod::MediaBegin, &body)?;
        media::parse_begin(&wire::decode(&response)?)
    }

    fn next_media_batch(
        &mut self,
        manifest: &mut MediaManifest,
        server_usn: i32,
    ) -> Result<Option<MediaBatch>> {
        if manifest.cursor() >= server_usn {
            return Ok(None);
        }
        let changes = self.media_changes(manifest.cursor())?;
        let Some(end_usn) = manifest.advance(&changes)? else {
            return Ok(None);
        };
        Ok(Some(MediaBatch { changes, end_usn }))
    }

    fn plan_media_changes(
        &mut self,
        start_usn: i32,
        server_usn: i32,
    ) -> Result<Vec<MediaChangesGroup>> {
        let mut manifest = MediaManifest::new(start_usn);
        while let Some(batch) =
            self.next_media_batch(&mut manifest, server_usn)?
        {
            let downloads = self.apply_media_changes(&batch.changes)?;
            manifest.record(MediaChangesGroup {
                end_usn: batch.end_usn,
                downloads,
            });
        }
        manifest.finish(server_usn)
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
            trash_media(self.paths.media_dir(), name)?;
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

    fn send_media_changes(&mut self, mut usn: i32) -> Result<i32> {
        while let Some(next) = self.next_media_upload(usn)? {
            usn = next;
        }
        Ok(usn)
    }

    fn next_media_upload(&mut self, usn: i32) -> Result<Option<i32>> {
        let pending = self.media_db()?.pending(media::UPLOAD_BATCH)?;
        if pending.is_empty() {
            return Ok(None);
        }
        self.send_media_batch(&pending, usn)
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

    fn upload_batch(
        &mut self,
        pending: &[MediaFile],
    ) -> Result<Option<UploadBatch>> {
        let mut batch = UploadBatch::default();
        let mut index = 0_usize;
        while let Some(file) =
            pending.get(index).filter(|_| batch.within_target())
        {
            let contents =
                upload_contents(self.paths.media_dir().join(&file.name), file);
            batch.add(file, contents);
            index = index.saturating_add(1);
        }
        self.media_db()?.forget(&batch.refused)?;
        Ok(batch.into_ready())
    }

    fn report_media(&self, progress: MediaProgress) {
        if let Some(report) = &self.media_progress {
            report(progress);
        }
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
                self.paths.save_state(&self.state)?;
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

    fn decide_and_sync(&mut self) -> Result<(SyncOutcome, i32)> {
        // The automatic sync compares only stamps both copies reported, so a device clock off from the server cannot steer it.
        let status = self.read_status(false)?;
        let media_usn = status.media_usn;
        let count_cards = self.state.last_mod.is_none()
            || self.state.last_local_mod == Some(0);
        let local = self.paths.read_local_info(count_cards)?;
        self.expected_local_mod = Some(local.mod_time);
        let plan = self.state.plan(&local, &status);
        let outcome = match plan {
            SyncPlan::WithoutStamp => {
                self.sync_without_stamp(&status, local)?
            }
            SyncPlan::BothChanged { since_usn } => {
                self.both_changed(BothChanged::new(&status, local, since_usn))?
            }
            SyncPlan::NoChanges => {
                self.remember_matching_scm(&local, &status);
                self.record_success()?;
                SyncOutcome::NoChanges
            }
            SyncPlan::Upload => {
                self.upload_with_status(&status, Stamp::Shared)?;
                SyncOutcome::Uploaded
            }
            SyncPlan::Download => {
                self.download_after_status()?;
                SyncOutcome::Downloaded
            }
        };
        Ok((outcome, media_usn))
    }

    fn both_changed(
        &mut self,
        changes: BothChanged<'_>,
    ) -> Result<SyncOutcome> {
        let Some(base) = changes.base(self.state.last_scm) else {
            return Ok(conflict(
                "both collections changed their deck or note type structure since the last sync",
            ));
        };
        self.merge_with_remote(changes.status, base)
    }

    const fn remember_matching_scm(
        &mut self,
        local: &LocalInfo,
        status: &RemoteStatus,
    ) {
        if local.schema_mod_time == status.schema_mod_time {
            self.state.last_scm = Some(local.schema_mod_time);
        }
    }

    fn sync_without_stamp(
        &mut self,
        status: &RemoteStatus,
        local: LocalInfo,
    ) -> Result<SyncOutcome> {
        if local.cards == 0 && status.empty {
            self.remember_matching_scm(&local, status);
            self.state.last_mod = Some(status.mod_time);
            self.state.last_local_mod = Some(local.mod_time);
            self.state.last_usn = status.usn;
            self.record_success()?;
            return Ok(SyncOutcome::NoChanges);
        }
        if local.cards == 0 {
            self.download_after_status()?;
            return Ok(SyncOutcome::Downloaded);
        }
        if status.empty {
            self.upload_with_status(status, Stamp::Shared)?;
            return Ok(SyncOutcome::Uploaded);
        }
        if local.matches_remote(status) {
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
        if self.state.reconciles_own_upload(&local, status) {
            let since_usn = status.usn.saturating_sub(1);
            return self
                .both_changed(BothChanged::new(status, local, since_usn));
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
    fn adopt_server_stamps(
        &mut self,
        local_mod: i64,
        stamps: &UploadStamps,
    ) -> Result<()> {
        let status = self.read_status(false)?;
        let usn = stamps.usn;
        // Re-read once when the USN matches; a stamp that moves between reads belongs to another upload, so leave last_mod stale for the echo guard. A failed confirm read counts as moved.
        let adopt =
            status.usn == usn && self.stamp_stable(usn, status.mod_time);
        if adopt {
            self.state.last_mod = Some(status.mod_time);
            self.state.last_scm = (status.schema_mod_time == stamps.scm)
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
        self.paths.save_state(&self.state)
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
            self.paths.save_state(&self.state)?;
        }
        Ok(response)
    }

    fn prepare_collection(
        &self,
        stamps: &UploadStamps,
    ) -> Result<(LocalInfo, Vec<u8>)> {
        let mut connection = Connection::open(self.paths.collection())?;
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
        let bytes = fs::read(self.paths.collection())?;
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
                paths: self.paths.clone(),
                expected_local_mod,
                stamps: None,
            });
            return Ok(());
        }
        self.paths.install(file, expected_local_mod)
    }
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

impl LocalInfo {
    const fn matches_remote(&self, status: &RemoteStatus) -> bool {
        self.mod_time == status.mod_time
            && self.schema_mod_time == status.schema_mod_time
            && self.usn == status.usn
    }
}

#[derive(Clone, Copy)]
struct BothChanged<'a> {
    status: &'a RemoteStatus,
    local: LocalInfo,
    since_usn: i32,
}

impl<'a> BothChanged<'a> {
    const fn new(
        status: &'a RemoteStatus,
        local: LocalInfo,
        since_usn: i32,
    ) -> Self {
        Self {
            status,
            local,
            since_usn,
        }
    }

    fn base(&self, last_scm: Option<i64>) -> Option<MergeBase> {
        if self.local.schema_mod_time == self.status.schema_mod_time {
            return Some(MergeBase::remote(self.since_usn));
        }
        let last = last_scm?;
        if last == self.local.schema_mod_time {
            Some(MergeBase::remote(self.since_usn))
        } else if last == self.status.schema_mod_time {
            Some(MergeBase::local(self.since_usn))
        } else {
            None
        }
    }
}

#[derive(Clone, Copy)]
struct MergeBase {
    side: MergeSide,
    since_usn: i32,
}

impl MergeBase {
    const fn remote(since_usn: i32) -> Self {
        Self {
            side: MergeSide::Remote,
            since_usn,
        }
    }

    const fn local(since_usn: i32) -> Self {
        Self {
            side: MergeSide::Local,
            since_usn,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MergeSide {
    Remote,
    Local,
}

enum SyncPlan {
    WithoutStamp,
    BothChanged { since_usn: i32 },
    NoChanges,
    Upload,
    Download,
}

impl SyncState {
    fn plan(&self, local: &LocalInfo, status: &RemoteStatus) -> SyncPlan {
        let awaiting_restore = self.last_local_mod == Some(0);
        let Some(last) = self.last_mod.filter(|_| !awaiting_restore) else {
            return SyncPlan::WithoutStamp;
        };
        // Two copies that read the same USN both upload as the next number, and the later replaces the earlier.
        // The stamp for that number, reported as this copy's own until replaced, is what tells them apart.
        if status.usn == self.last_usn && status.mod_time != last {
            return SyncPlan::BothChanged {
                since_usn: self.last_usn.saturating_sub(1),
            };
        }
        let local_changed =
            local.mod_time != self.last_local_mod.unwrap_or(last);
        let remote_changed = status.mod_time != last;
        match (local_changed, remote_changed) {
            (true, true) => SyncPlan::BothChanged {
                since_usn: self.last_usn,
            },
            (false, false) => SyncPlan::NoChanges,
            (true, false) => SyncPlan::Upload,
            (false, true) => SyncPlan::Download,
        }
    }

    fn reconciles_own_upload(
        &self,
        local: &LocalInfo,
        status: &RemoteStatus,
    ) -> bool {
        self.last_usn > 0
            && self.last_usn == status.usn
            && self.last_local_mod == Some(local.mod_time)
            && local.schema_mod_time == status.schema_mod_time
    }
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
    refused: Vec<String>,
    bytes: usize,
}

impl UploadBatch {
    const fn within_target(&self) -> bool {
        self.bytes <= media::UPLOAD_TARGET_BYTES
    }

    fn add(&mut self, file: &MediaFile, contents: UploadContents) {
        let data = match contents {
            UploadContents::Data(data) => Some(data),
            UploadContents::Delete => None,
            UploadContents::Refused => {
                self.refused.push(file.name.clone());
                return;
            }
        };
        self.bytes =
            self.bytes.saturating_add(data.as_ref().map_or(0, Vec::len));
        self.entries.push(media::UploadEntry {
            name: file.name.clone(),
            data,
        });
    }

    fn into_ready(self) -> Option<Self> {
        (!self.entries.is_empty()).then_some(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MediaRefresh {
    start_usn: i32,
    server_usn: i32,
    empty: bool,
}

impl MediaRefresh {
    const fn new(server_usn: i32, saved_scan_usn: i32, empty: bool) -> Self {
        let start_usn = if empty || saved_scan_usn > server_usn {
            0
        } else {
            saved_scan_usn
        };
        Self {
            start_usn,
            server_usn,
            empty,
        }
    }

    const fn needed(&self) -> bool {
        self.start_usn < self.server_usn
    }
}

struct MediaBatch {
    changes: Vec<media::MediaChange>,
    end_usn: i32,
}

struct MediaManifest {
    last_usn: i32,
    latest: BTreeMap<String, (i32, String)>,
    groups: Vec<MediaChangesGroup>,
}

impl MediaManifest {
    const fn new(start_usn: i32) -> Self {
        Self {
            last_usn: start_usn,
            latest: BTreeMap::new(),
            groups: Vec::new(),
        }
    }

    const fn cursor(&self) -> i32 {
        self.last_usn
    }

    fn advance(&mut self, batch: &[media::MediaChange]) -> Result<Option<i32>> {
        if batch.is_empty() {
            return Ok(None);
        }
        let highest = batch
            .iter()
            .map(|change| change.usn)
            .max()
            .unwrap_or_default();
        if highest <= self.last_usn {
            return Err(SyncError::Decode(
                "media changes did not advance".to_owned(),
            ));
        }
        self.last_usn = highest;
        for change in batch {
            self.remember(change);
        }
        Ok(Some(highest))
    }

    fn remember(&mut self, change: &media::MediaChange) {
        let Some(name) = media::safe_media_name(&change.fname) else {
            return;
        };
        // Only the newest record per name may run: a download a later record supersedes (above all a deletion) would resurrect the file.
        let stale = self
            .latest
            .get(name)
            .is_none_or(|(usn, _)| change.usn >= *usn);
        if stale {
            self.latest
                .insert(name.to_owned(), (change.usn, change.sha1.clone()));
        }
    }

    fn record(&mut self, group: MediaChangesGroup) {
        self.groups.push(group);
    }

    fn finish(mut self, server_usn: i32) -> Result<Vec<MediaChangesGroup>> {
        if self.last_usn != server_usn {
            return Err(SyncError::Decode(
                "media changes did not reach the server usn".to_owned(),
            ));
        }
        self.retain_latest();
        self.retain_newest();
        Ok(self.groups)
    }

    fn retain_latest(&mut self) {
        let latest = &self.latest;
        for group in &mut self.groups {
            group
                .downloads
                .retain(|download| Self::is_latest(latest, download));
        }
    }

    fn is_latest(
        latest: &BTreeMap<String, (i32, String)>,
        download: &MediaDownload,
    ) -> bool {
        let Some((_, sha1)) = latest.get(&download.name) else {
            return false;
        };
        sha1.eq_ignore_ascii_case(&download.sha1)
    }

    fn retain_newest(&mut self) {
        let mut seen: HashSet<String> = HashSet::new();
        for group in self.groups.iter_mut().rev() {
            group
                .downloads
                .retain(|download| seen.insert(download.name.clone()));
        }
    }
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
    fn new(missing: &[MediaChangesGroup]) -> Result<Self> {
        let mut plan = Self {
            bodies: Vec::new(),
            expected: Vec::new(),
            batch_groups: Vec::new(),
            groups: Vec::new(),
            total: 0,
        };
        for (index, group) in missing.iter().enumerate() {
            plan.add_group(index, group)?;
        }
        Ok(plan)
    }

    fn add_group(
        &mut self,
        index: usize,
        group: &MediaChangesGroup,
    ) -> Result<()> {
        let count = group.downloads.len().div_ceil(media::DOWNLOAD_BATCH);
        for files in group.downloads.chunks(media::DOWNLOAD_BATCH) {
            self.add_batch(index, files)?;
        }
        self.total = self.total.saturating_add(group.downloads.len());
        self.groups.push(MediaGroup {
            end_usn: group.end_usn,
            remaining: count,
            done: count == 0,
        });
        Ok(())
    }

    fn add_batch(
        &mut self,
        index: usize,
        files: &[MediaDownload],
    ) -> Result<()> {
        self.bodies.push(wire::frame_json(&media::DownloadRequest {
            files: files.iter().map(|file| file.name.clone()).collect(),
        })?);
        self.expected.push(
            files
                .iter()
                .map(|file| (file.name.clone(), file.sha1.clone()))
                .collect(),
        );
        self.batch_groups.push(index);
        Ok(())
    }

    fn batch_group(&self, index: usize) -> Result<usize> {
        self.batch_groups.get(index).copied().ok_or_else(|| {
            SyncError::Decode("media batch has no manifest group".to_owned())
        })
    }

    fn expected_batch(&self, index: usize) -> Result<&[(String, String)]> {
        self.expected.get(index).map(Vec::as_slice).ok_or_else(|| {
            SyncError::Decode("media batch has no expected files".to_owned())
        })
    }
    fn body(&self, index: usize) -> Result<&[u8]> {
        self.bodies.get(index).map(Vec::as_slice).ok_or_else(|| {
            SyncError::Decode("media batch is missing".to_owned())
        })
    }

    fn body_chunk(&self, start: usize, end: usize) -> Result<&[Vec<u8>]> {
        self.bodies.get(start..end).ok_or_else(|| {
            SyncError::Decode("media batch range is missing".to_owned())
        })
    }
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

struct MediaWorkerPool {
    pool: ThreadPool,
    workers: Vec<MediaWorker>,
}

impl MediaWorkerPool {
    fn new(
        workers: Vec<Box<dyn SyncTransport>>,
        endpoint: &str,
    ) -> Result<Self> {
        let media_workers = workers
            .into_iter()
            .map(|transport| MediaWorker {
                transport,
                endpoint: endpoint.to_owned(),
            })
            .collect::<Vec<_>>();
        let width = media_workers.len();
        let pool = ThreadPoolBuilder::new()
            .num_threads(width)
            .build()
            .map_err(|error| SyncError::Io(error.to_string()))?;
        Ok(Self {
            pool,
            workers: media_workers,
        })
    }

    const fn width(&self) -> usize {
        self.workers.len()
    }

    fn download_chunk(
        &mut self,
        bodies: &[Vec<u8>],
    ) -> Vec<Result<SyncResponse>> {
        let workers = &mut self.workers;
        self.pool.install(|| {
            bodies
                .par_iter()
                .zip(workers.par_iter_mut())
                .map(|(body, worker)| worker.download(body))
                .collect::<Vec<_>>()
        })
    }

    fn redirected_endpoint(&self, current: &str) -> Option<String> {
        self.workers
            .iter()
            .map(|worker| worker.endpoint.as_str())
            .find(|endpoint| *endpoint != current)
            .map(str::to_owned)
    }
}

struct MediaDownloadRun<'a, T: SyncTransport> {
    client: &'a mut SyncClient<T>,
    plan: DownloadPlan,
    progress: MediaProgress,
    next_group: usize,
    shorts: Vec<(usize, media::ExpectedFiles)>,
    failure: Option<SyncError>,
}

impl<'a, T: SyncTransport> MediaDownloadRun<'a, T> {
    fn new(
        client: &'a mut SyncClient<T>,
        missing: &[MediaChangesGroup],
    ) -> Result<Self> {
        let plan = DownloadPlan::new(missing)?;
        let progress = MediaProgress {
            done: 0,
            total: plan.total,
        };
        Ok(Self {
            client,
            plan,
            progress,
            next_group: 0,
            shorts: Vec::new(),
            failure: None,
        })
    }

    fn download(mut self, workers: Vec<Box<dyn SyncTransport>>) -> Result<()> {
        self.client.report_media(self.progress);
        self.advance_checkpoint()?;
        if workers.len() > 1 && self.plan.bodies.len() > 1 {
            self.download_parallel(workers)
        } else {
            self.download_sequential()
        }
    }

    fn next_done_group(&self) -> Option<i32> {
        let group = self.plan.groups.get(self.next_group)?;
        group.done.then_some(group.end_usn)
    }

    fn advance_checkpoint(&mut self) -> Result<()> {
        while let Some(end_usn) = self.next_done_group() {
            self.next_group = self.next_group.saturating_add(1);
            self.client.checkpoint_media(end_usn)?;
        }
        Ok(())
    }

    fn finish_batch(&mut self, batch_index: usize) -> Result<()> {
        let group_index = self.plan.batch_group(batch_index)?;
        let Some(group) = self.plan.groups.get_mut(group_index) else {
            return Err(SyncError::Decode(
                "media batch has no manifest group".to_owned(),
            ));
        };
        group.remaining = group.remaining.saturating_sub(1);
        if group.remaining == 0 {
            group.done = true;
        }
        self.advance_checkpoint()
    }

    fn record_extracted(&mut self, written: usize) {
        self.progress.done = self.progress.done.saturating_add(written);
        self.client.report_media(self.progress);
    }

    fn extract_batch(
        &mut self,
        index: usize,
        response: &SyncResponse,
    ) -> Result<media::ExpectedFiles> {
        let expected = self.plan.expected_batch(index)?;
        let (written, remaining) = self.client.extract(response, expected)?;
        self.record_extracted(written);
        Ok(remaining)
    }

    fn download_sequential(&mut self) -> Result<()> {
        for index in 0..self.plan.bodies.len() {
            let body = self.plan.body(index)?;
            let response = self.client.send(SyncMethod::MediaDownload, body)?;
            let remaining = self.extract_batch(index, &response)?;
            self.download_missing(remaining)?;
            self.finish_batch(index)?;
        }
        Ok(())
    }

    fn download_parallel(
        &mut self,
        workers: Vec<Box<dyn SyncTransport>>,
    ) -> Result<()> {
        let endpoint = self.client.state.endpoint.clone();
        let mut pool = MediaWorkerPool::new(workers, &endpoint)?;
        let width = pool.width();
        let batch_count = self.plan.bodies.len();
        let mut offset = 0_usize;
        while offset < batch_count {
            let end = offset.saturating_add(width).min(batch_count);
            let chunk = self.plan.body_chunk(offset, end)?;
            let results = pool.download_chunk(chunk);
            self.process_parallel_chunk(offset, results)?;
            offset = end;
        }
        if let Some(endpoint) =
            pool.redirected_endpoint(&self.client.state.endpoint)
        {
            self.client.adopt_endpoint(&endpoint)?;
        }
        Ok(())
    }

    fn process_parallel_chunk(
        &mut self,
        offset: usize,
        results: Vec<Result<SyncResponse>>,
    ) -> Result<()> {
        for (position, result) in results.into_iter().enumerate() {
            let index = offset.saturating_add(position);
            self.accept_parallel_result(index, result)?;
        }
        if let Some(error) = self.failure.take() {
            return Err(error);
        }
        for (index, remaining) in mem::take(&mut self.shorts) {
            self.download_missing(remaining)?;
            self.finish_batch(index)?;
        }
        Ok(())
    }

    fn accept_parallel_result(
        &mut self,
        index: usize,
        result: Result<SyncResponse>,
    ) -> Result<()> {
        let response = match result {
            Ok(response) => response,
            Err(error) => {
                self.failure.get_or_insert(error);
                return Ok(());
            }
        };
        if let Some(remaining) =
            self.accept_parallel_response(index, &response)?
        {
            self.shorts.push((index, remaining));
        }
        Ok(())
    }

    fn accept_parallel_response(
        &mut self,
        index: usize,
        response: &SyncResponse,
    ) -> Result<Option<media::ExpectedFiles>> {
        let remaining = self.extract_batch(index, response)?;
        if remaining.is_empty() {
            self.finish_batch(index)?;
            Ok(None)
        } else {
            Ok(Some(remaining))
        }
    }

    /// `AnkiWeb` stops a download ZIP at about 2.5 MiB, so batches usually come back short.
    fn download_missing(
        &mut self,
        mut remaining: media::ExpectedFiles,
    ) -> Result<()> {
        while !remaining.is_empty() {
            let body = wire::frame_json(&media::DownloadRequest {
                files: remaining.iter().map(|(name, _)| name.clone()).collect(),
            })?;
            let response =
                self.client.send(SyncMethod::MediaDownload, &body)?;
            let (written, rest) = self.client.extract(&response, &remaining)?;
            self.record_extracted(written);
            remaining = rest;
        }
        Ok(())
    }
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
