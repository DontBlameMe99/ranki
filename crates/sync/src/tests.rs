use crate::media;
use crate::media_db::MediaDb;
use crate::media_db::MediaFile;
use crate::media_db::db_path as media_db_path;
use crate::transport::{client_version, meta_client_version};
use crate::{
    Credentials, MockResponse, MockTransport, ORIGINAL_SIZE_HEADER,
    RecordedRequest, RemoteStatus, RetryPolicy, SYNC_PLATFORM, SyncClient,
    SyncError, SyncMethod, SyncOutcome, SyncResponse, SyncState, SyncTransport,
    set_host_key, wire,
};
use http::HeaderMap;
use http::HeaderName;
use http::HeaderValue;
use ranki_model::DeckSteps;
use ranki_model::Store;
use ranki_storage::Collection as AnkiCollection;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;
use std::collections::HashMap;
use std::fs;
#[cfg(unix)]
use std::fs::Permissions;
use std::io::{Cursor, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tempfile::TempDir;
use zip::write::FileOptions;

type TestResult<T = ()> = crate::Result<T>;

/// One upload ZIP's entries: a name and the bytes sent for it, or `None` for a
/// deletion.
type UploadedEntries = Vec<(String, Option<Vec<u8>>)>;

/// Files the parallel media transport serves, enough for three ZIP batches.
const MEDIA_FILES: i32 = 60;
type CollectionValues = (i64, i64, u32);
type MetaValues = (i64, i64, bool, i64);

/// Derives a throwaway login value from the test's random temp directory.
///
/// Nothing is hard-coded: the value comes from the per-run directory name, so
/// it also proves the state file never stores the login.
fn fixture_login(directory: &TempDir) -> String {
    directory
        .path()
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Derives a throwaway session key that is not a substring of [`fixture_login`].
fn fixture_key(directory: &TempDir) -> String {
    fixture_login(directory).chars().rev().collect()
}

struct Fixture {
    directory: TempDir,
    collection: PathBuf,
    media: PathBuf,
    state_path: PathBuf,
}

impl Fixture {
    fn new() -> TestResult<Self> {
        let directory = TempDir::new()?;
        let collection = directory.path().join("collection.anki2");
        let media = directory.path().join("media");
        let state_path = directory.path().join("sync.json");
        Ok(Self {
            directory,
            collection,
            media,
            state_path,
        })
    }

    fn key(&self) -> String {
        fixture_key(&self.directory)
    }

    fn login(&self) -> String {
        fixture_login(&self.directory)
    }

    fn make_collection(&self, values: CollectionValues) -> TestResult {
        make_collection(&self.collection, values)
    }

    fn seed(&self, state: &SyncState) -> TestResult {
        write_state(&self.state_path, state)
    }

    fn seed_default(&self) -> TestResult {
        self.seed(&seeded_state(&self.key()))
    }

    fn client<T: SyncTransport>(
        &self,
        transport: T,
    ) -> TestResult<SyncClient<T>> {
        SyncClient::new(
            transport,
            &self.collection,
            &self.media,
            &self.state_path,
        )
    }
}

fn now_secs() -> TestResult<i64> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| SyncError::State(error.to_string()))?
        .as_secs();
    i64::try_from(seconds)
        .map_err(|_| SyncError::State("clock out of range".to_owned()))
}

fn headers(entries: &[(&str, &str)]) -> TestResult<HeaderMap> {
    let mut headers = HeaderMap::new();
    for (name, value) in entries {
        let header_name = HeaderName::try_from(*name)
            .map_err(|error| SyncError::State(error.to_string()))?;
        let header_value = HeaderValue::try_from(*value)
            .map_err(|error| SyncError::State(error.to_string()))?;
        headers.insert(header_name, header_value);
    }
    Ok(headers)
}

fn make_collection(
    path: &Path,
    (mod_time, scm, cards): CollectionValues,
) -> TestResult {
    let connection = Connection::open(path)?;
    connection.execute_batch(
        "CREATE TABLE col (id INTEGER PRIMARY KEY, crt INTEGER, mod INTEGER, scm INTEGER, \
         ver INTEGER, dty INTEGER, usn INTEGER, ls INTEGER, conf TEXT, models TEXT, decks TEXT, \
         dconf TEXT, tags TEXT); \
         CREATE TABLE notes (id INTEGER PRIMARY KEY, guid TEXT, mid INTEGER NOT NULL DEFAULT 1, \
         mod INTEGER NOT NULL DEFAULT 0, usn INTEGER NOT NULL, tags TEXT NOT NULL DEFAULT '', \
         sfld TEXT NOT NULL DEFAULT '', csum INTEGER NOT NULL DEFAULT 0, \
         flags INTEGER NOT NULL DEFAULT 0, flds TEXT NOT NULL DEFAULT '', \
         data TEXT NOT NULL DEFAULT ''); \
         CREATE TABLE cards (id INTEGER PRIMARY KEY, nid INTEGER NOT NULL, \
         did INTEGER NOT NULL DEFAULT 1, ord INTEGER NOT NULL DEFAULT 0, \
         mod INTEGER NOT NULL DEFAULT 0, usn INTEGER NOT NULL, \
         type INTEGER NOT NULL DEFAULT 0, queue INTEGER NOT NULL DEFAULT 0, \
         due INTEGER NOT NULL DEFAULT 0, ivl INTEGER NOT NULL DEFAULT 0, \
         factor INTEGER NOT NULL DEFAULT 0, reps INTEGER NOT NULL DEFAULT 0, \
         lapses INTEGER NOT NULL DEFAULT 0, left INTEGER NOT NULL DEFAULT 0, \
         odue INTEGER NOT NULL DEFAULT 0, odid INTEGER NOT NULL DEFAULT 0, \
         flags INTEGER NOT NULL DEFAULT 0, data TEXT NOT NULL DEFAULT ''); \
         CREATE TABLE revlog (id INTEGER PRIMARY KEY, cid INTEGER NOT NULL DEFAULT 0, \
         usn INTEGER NOT NULL, ease INTEGER NOT NULL DEFAULT 0, \
         ivl INTEGER NOT NULL DEFAULT 0, lastIvl INTEGER NOT NULL DEFAULT 0, \
         factor INTEGER NOT NULL DEFAULT 0, time INTEGER NOT NULL DEFAULT 0, \
         type INTEGER NOT NULL DEFAULT 0); \
         CREATE TABLE graves (usn INTEGER NOT NULL, oid INTEGER NOT NULL, \
         type INTEGER NOT NULL);",
    )?;
    connection.execute(
        "INSERT INTO col (id, crt, mod, scm, ver, dty, usn, ls, conf, models, decks, dconf, tags) \
         VALUES (1, 0, ?1, ?2, 11, 0, 0, 0, '{}', '{}', '{}', '{}', '{}')",
        params![mod_time, scm],
    )?;
    for id in 0..i64::from(cards) {
        connection.execute(
            "INSERT INTO notes (id, guid, usn) VALUES (?1, ?2, -1)",
            params![id, format!("guid-{id}")],
        )?;
        connection.execute(
            "INSERT INTO cards (id, nid, usn) VALUES (?1, ?2, -1)",
            params![id, id],
        )?;
    }
    Ok(())
}

/// Marks every row as something the last sync already covered.
fn mark_synced(path: &Path) -> TestResult {
    let connection = Connection::open(path)?;
    connection.execute("UPDATE notes SET usn = 1 WHERE usn = -1", [])?;
    connection.execute("UPDATE cards SET usn = 1 WHERE usn = -1", [])?;
    connection.execute("UPDATE revlog SET usn = 1 WHERE usn = -1", [])?;
    connection.execute("UPDATE graves SET usn = 1", [])?;
    Ok(())
}

/// Writes one note as the local change a merge has to carry over.
fn write_note(
    path: &Path,
    (id, modified, usn): (i64, i64, i64),
    fields: &str,
) -> TestResult {
    let connection = Connection::open(path)?;
    let updated = connection.execute(
        "UPDATE notes SET mod = ?2, usn = ?3, flds = ?4 WHERE id = ?1",
        params![id, modified, usn, fields],
    )?;
    if updated == 0 {
        connection.execute(
            "INSERT INTO notes (id, guid, mid, mod, usn, flds) \
             VALUES (?1, ?2, 1, ?3, ?4, ?5)",
            params![id, format!("guid-{id}"), modified, usn, fields],
        )?;
    }
    Ok(())
}

fn write_card(
    path: &Path,
    (id, note, modified, usn): (i64, i64, i64, i64),
) -> TestResult {
    let connection = Connection::open(path)?;
    let updated = connection.execute(
        "UPDATE cards SET nid = ?2, mod = ?3, usn = ?4 WHERE id = ?1",
        params![id, note, modified, usn],
    )?;
    if updated == 0 {
        connection.execute(
            "INSERT INTO cards (id, nid, mod, usn) VALUES (?1, ?2, ?3, ?4)",
            params![id, note, modified, usn],
        )?;
    }
    Ok(())
}

fn write_grave(path: &Path, (id, kind, usn): (i64, i64, i64)) -> TestResult {
    let connection = Connection::open(path)?;
    connection.execute(
        "INSERT INTO graves (oid, type, usn) VALUES (?1, ?2, ?3)",
        params![id, kind, usn],
    )?;
    Ok(())
}

fn note_fields(path: &Path, id: i64) -> TestResult<Option<String>> {
    let connection = Connection::open(path)?;
    Ok(connection
        .query_row("SELECT flds FROM notes WHERE id = ?1", params![id], |row| {
            row.get(0)
        })
        .optional()?)
}

fn note_usn(path: &Path, id: i64) -> TestResult<Option<i64>> {
    let connection = Connection::open(path)?;
    Ok(connection
        .query_row("SELECT usn FROM notes WHERE id = ?1", params![id], |row| {
            row.get(0)
        })
        .optional()?)
}

fn column_i64(path: &Path, sql: &str) -> TestResult<i64> {
    let connection = Connection::open(path)?;
    Ok(connection.query_row(sql, [], |row| row.get(0))?)
}

fn add_unicase_index(path: &Path) -> TestResult {
    let connection = Connection::open(path)?;
    connection.create_collation("unicase", |left, right| {
        left.to_lowercase().cmp(&right.to_lowercase())
    })?;
    connection.execute_batch(
        "CREATE TABLE decks (name TEXT COLLATE unicase); \
         CREATE INDEX ix_decks_name ON decks (name);",
    )?;
    connection.close().map_err(|(_, error)| error)?;
    Ok(())
}

fn write_state(path: &Path, state: &SyncState) -> TestResult {
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_vec(state)?)?;
    Ok(())
}

fn seeded_state(host_key: &str) -> SyncState {
    SyncState {
        host_key: host_key.to_owned(),
        ..SyncState::default()
    }
}

fn meta_response(values: MetaValues) -> crate::Result<MockResponse> {
    meta_stamps(values, 0, 7)
}

fn meta_response_with_media(
    values: MetaValues,
    media_usn: i32,
) -> crate::Result<MockResponse> {
    meta_stamps(values, media_usn, 7)
}

/// Metadata the server reports after an upload stamped with USN 8.
fn meta_upload(values: MetaValues) -> crate::Result<MockResponse> {
    meta_stamps(values, 0, 8)
}

fn meta_stamps(
    (mod_time, scm, empty, ts): MetaValues,
    media_usn: i32,
    usn: i32,
) -> crate::Result<MockResponse> {
    MockResponse::ok_json(&json!({
        "mod": mod_time,
        "scm": scm,
        "usn": usn,
        "ts": ts,
        "empty": empty,
        "cont": true,
        "media_usn": media_usn,
    }))
}

fn media_begin(usn: i32) -> TestResult<MockResponse> {
    MockResponse::ok_json(&json!({
        "data": { "usn": usn, "sk": "host-key" },
        "err": ""
    }))
}

fn media_zip(name: &str, bytes: &[u8]) -> TestResult<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options: FileOptions<'_, '_, ()> = FileOptions::default()
        .compression_method(zip::CompressionMethod::Stored);
    let mut map = HashMap::new();
    map.insert("0".to_owned(), name.to_owned());
    zip.start_file("0", options).expect("start file");
    zip.write_all(bytes)?;
    let meta = serde_json::to_vec(&map)?;
    zip.start_file("_meta", options).expect("start meta");
    zip.write_all(&meta)?;
    Ok(zip.finish().expect("finish zip").into_inner())
}

fn host_key_response(key: &str) -> TestResult<MockResponse> {
    MockResponse::ok_json(&json!({ "key": key }))
}

fn upload_ok() -> TestResult<MockResponse> {
    MockResponse::ok_bytes(b"OK".to_vec())
}

fn download_ok(bytes: Vec<u8>) -> TestResult<MockResponse> {
    MockResponse::ok_bytes(bytes)
}

/// Waits out the folder stamp's one-millisecond resolution.
///
/// A scan skips a folder whose modification time did not move, so a test that
/// changes the folder right after tracking it must let the clock move first.
fn settle() {
    thread::sleep(Duration::from_millis(5));
}

/// Records the media folder's files as already on `AnkiWeb`.
fn mark_media_synced(media: &Path) {
    let db = MediaDb::open(&media_db_path(media)).expect("open media database");
    db.scan(media).expect("scan media");
    let names: Vec<String> = db
        .pending(1 << 20)
        .expect("pending media")
        .into_iter()
        .map(|file| file.name)
        .collect();
    db.mark_clean(&names).expect("mark clean");
}

fn media_changes_response(
    entries: &[(&str, i32, &str)],
) -> TestResult<MockResponse> {
    let data = entries
        .iter()
        .map(|(name, usn, sha)| json!([name, usn, sha]))
        .collect::<Vec<_>>();
    MockResponse::ok_json(&json!({ "data": data, "err": "" }))
}

fn media_download_response(
    name: &str,
    bytes: &[u8],
) -> TestResult<MockResponse> {
    MockResponse::ok_bytes(media_zip(name, bytes)?)
}

/// The entries an upload ZIP carries, as name and bytes.
fn uploaded_entries(request: &RecordedRequest) -> TestResult<UploadedEntries> {
    let zip = decode_request(request)?;
    let mut archive = zip::ZipArchive::new(Cursor::new(zip))
        .map_err(|error| SyncError::Decode(error.to_string()))?;
    let mut meta = Vec::new();
    archive
        .by_name("_meta")
        .map_err(|error| SyncError::Decode(error.to_string()))?
        .read_to_end(&mut meta)?;
    let listed: Vec<(String, Option<String>)> = serde_json::from_slice(&meta)?;
    let mut entries = Vec::new();
    for (name, stored_in_zip) in listed {
        let data = match stored_in_zip {
            Some(stored) => {
                let mut bytes = Vec::new();
                archive
                    .by_name(&stored)
                    .map_err(|error| SyncError::Decode(error.to_string()))?
                    .read_to_end(&mut bytes)?;
                Some(bytes)
            }
            None => None,
        };
        entries.push((name, data));
    }
    Ok(entries)
}

/// The reply `msync/uploadChanges` gives after `processed` entries.
fn upload_reply(
    processed: usize,
    current_usn: i32,
) -> TestResult<MockResponse> {
    MockResponse::ok_json(&json!({
        "data": [processed, current_usn],
        "err": ""
    }))
}

fn decode_request(request: &crate::RecordedRequest) -> TestResult<Vec<u8>> {
    let response = SyncResponse {
        body: request.body.clone(),
        ..SyncResponse::default()
    };
    wire::decode(&response)
}

fn changes_last_usn(request: &crate::RecordedRequest) -> TestResult<i32> {
    body_last_usn(&decode_request(request)?)
}

fn body_last_usn(body: &[u8]) -> TestResult<i32> {
    let value: serde_json::Value = serde_json::from_slice(body)?;
    Ok(value
        .get("lastUsn")
        .and_then(serde_json::Value::as_i64)
        .and_then(|usn| i32::try_from(usn).ok())
        .unwrap_or(-1))
}

fn download_files(body: &[u8]) -> TestResult<Vec<String>> {
    let response = SyncResponse {
        body: body.to_vec(),
        ..SyncResponse::default()
    };
    let request: DownloadFiles =
        serde_json::from_slice(&wire::decode(&response)?)?;
    Ok(request.files)
}

fn assert_status(
    client: &mut SyncClient<MockTransport>,
) -> TestResult<RemoteStatus> {
    client.status()
}

#[test]
fn login_success_stores_only_host_key() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    let key = fixture.key();
    let transport = MockTransport::new()
        .with_response(SyncMethod::HostKey, host_key_response(&key)?);
    let mut client = fixture.client(transport)?;

    let login = fixture.login();
    client.login(&Credentials::new(&login, &login))?;

    assert_eq!(client.state().host_key, key);
    let text = fs::read_to_string(&fixture.state_path)?;
    assert!(text.contains(&key));
    assert!(!text.contains(&login));
    assert_eq!(client.transport().request_count(), 1);
    Ok(())
}

#[test]
fn login_failure_leaves_no_state() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    let transport = MockTransport::new().with_response(
        SyncMethod::HostKey,
        MockResponse::error(403, "bad login"),
    );
    let mut client = fixture.client(transport)?;

    assert_eq!(
        client.login(&Credentials::new(fixture.login(), fixture.login())),
        Err(SyncError::Auth)
    );
    assert!(!fixture.state_path.exists());
    assert_eq!(client.state().host_key, "");
    Ok(())
}

#[test]
fn status_rejects_clock_skew() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fixture.seed_default()?;
    let skewed = now_secs()?.saturating_add(10_000);
    let transport = MockTransport::new().with_response(
        SyncMethod::Meta,
        meta_response((100, 100, false, skewed))?,
    );
    let mut client = fixture.client(transport)?;

    assert!(matches!(client.status(), Err(SyncError::ClockSkew)));
    Ok(())
}

#[test]
fn full_upload_sends_checkpointed_collection() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 2))?;
    let seeded_key = fixture.key();
    write_state(&fixture.state_path, &seeded_state(&seeded_key))?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((100, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((400, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    client.full_upload()?;

    let requests = client.transport().requests();
    assert_eq!(requests.len(), 3);
    let request = requests
        .get(1)
        .ok_or_else(|| SyncError::State("missing upload request".to_owned()))?;
    assert_eq!(request.method, SyncMethod::Upload);
    assert_eq!(request.host_key, seeded_key);
    let sent = decode_request(request)?;
    assert_eq!(sent, fs::read(&fixture.collection)?);
    let connection = Connection::open(&fixture.collection)?;
    let usn: i32 = connection.query_row(
        "SELECT usn FROM col WHERE id = 1",
        [],
        |row| row.get(0),
    )?;
    let pending: i64 = connection.query_row(
        "SELECT count(*) FROM cards WHERE usn = -1",
        [],
        |row| row.get(0),
    )?;
    // One past the server USN, so a client that only pulls changes sees the
    // rows this upload carried.
    assert_eq!(usn, 8);
    assert_eq!(pending, 0);
    assert_eq!(client.state().last_mod, Some(400));
    assert_eq!(client.state().last_local_mod, Some(100));
    Ok(())
}

#[test]
fn full_download_replaces_collection_and_keeps_media() -> TestResult {
    let fixture = Fixture::new()?;
    let source = fixture.directory.path().join("source.anki2");
    make_collection(&source, (900, 200, 1))?;
    fixture.make_collection((100, 100, 0))?;
    fs::create_dir_all(&fixture.media)?;
    fs::write(fixture.media.join("image.png"), b"image")?;
    fixture.seed_default()?;
    let transport = MockTransport::new()
        .with_response(SyncMethod::Download, download_ok(fs::read(&source)?)?)
        .with_response(
            SyncMethod::Meta,
            meta_response((900, 200, false, now_secs()?))?,
        )
        .with_response(
            SyncMethod::Meta,
            meta_response((900, 200, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    client.full_download()?;

    let connection = Connection::open(&fixture.collection)?;
    let (mod_time, scm, last_sync): (i64, i64, i64) = connection.query_row(
        "SELECT mod, scm, ls FROM col WHERE id = 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let cards: i64 =
        connection
            .query_row("SELECT count(*) FROM cards", [], |row| row.get(0))?;
    drop(connection);
    assert_eq!(mod_time, 900);
    assert_eq!(scm, 200);
    assert_eq!(last_sync, mod_time);
    assert_eq!(cards, 1);
    assert_eq!(fs::read(fixture.media.join("image.png"))?, b"image");
    assert!(fixture.collection.with_extension("ranki-sync.bak").exists());
    assert_eq!(client.transport().request_count(), 1);
    assert_eq!(
        client.transport().requests()[0].method,
        SyncMethod::Download
    );
    assert_eq!(client.state().last_mod, Some(900));
    assert_eq!(client.state().last_local_mod, Some(900));

    assert_eq!(client.sync(None)?, SyncOutcome::NoChanges);
    Ok(())
}

#[test]
fn sync_refuses_conflict_without_writing() -> TestResult {
    let fixture = Fixture::new()?;
    // The deck or note type structure changed on both sides, so no row-level
    // merge can reconcile them and the caller has to choose.
    fixture.make_collection((200, 300, 1))?;
    let before = fs::read(&fixture.collection)?;
    let state = SyncState {
        host_key: fixture.key(),
        last_mod: Some(100),
        ..SyncState::default()
    };
    write_state(&fixture.state_path, &state)?;
    let transport = MockTransport::new().with_response(
        SyncMethod::Meta,
        meta_response((300, 100, false, now_secs()?))?,
    );
    let mut client = fixture.client(transport)?;

    let outcome = client.sync(None)?;

    assert!(matches!(outcome, SyncOutcome::Conflict { .. }));
    let requests = client.transport().requests();
    assert_eq!(requests.len(), 1);
    let request = requests
        .first()
        .ok_or_else(|| SyncError::State("missing meta request".to_owned()))?;
    assert_eq!(request.method, SyncMethod::Meta);
    assert_eq!(fs::read(&fixture.collection)?, before);
    Ok(())
}

#[test]
fn invalidated_restore_state_blocks_a_transfer_without_stamps() -> TestResult {
    let fixture = Fixture::new()?;
    // A restored collection can be empty, which is the case an unstamped
    // state turns into a full download.
    fixture.make_collection((200, 100, 0))?;
    let before = fs::read(&fixture.collection)?;
    // What `ranki import backup.colpkg --yes` writes after a restore. The
    // collection was never synced, so the state carries no remote stamp.
    let state = SyncState {
        host_key: fixture.key(),
        last_mod: Some(0),
        last_local_mod: Some(0),
        ..SyncState::default()
    };
    write_state(&fixture.state_path, &state)?;
    let transport = MockTransport::new().with_response(
        SyncMethod::Meta,
        meta_response((300, 100, false, now_secs()?))?,
    );
    let mut client = fixture.client(transport)?;

    let outcome = client.sync(None)?;

    assert!(
        matches!(outcome, SyncOutcome::Conflict { .. }),
        "{outcome:?}"
    );
    assert_eq!(client.transport().requests().len(), 1);
    assert_eq!(fs::read(&fixture.collection)?, before);
    Ok(())
}

/// A restore performed by an older build left a zero local stamp beside the
/// remote stamp it kept, and that state file also carries a schema stamp the
/// sync no longer reads. The restored copy still needs the manual choice.
#[test]
fn a_restore_marked_by_an_older_build_still_asks() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 1))?;
    let before = fs::read(&fixture.collection)?;
    let mut state = json!({
        "version": 1,
        "endpoint": SyncState::default().endpoint,
        "host_key": fixture.key(),
        "last_mod": 900,
        "last_local_mod": 0,
        "last_usn": 0,
        "last_media_usn": 0,
        "last_success": null,
        "failures": 0,
    });
    // What the older build also wrote; the decision no longer reads it.
    state["last_scm"] = json!(0);
    fs::write(&fixture.state_path, state.to_string())?;
    let transport = MockTransport::new().with_response(
        SyncMethod::Meta,
        meta_response((900, 100, false, now_secs()?))?,
    );
    let mut client = fixture.client(transport)?;

    let outcome = client.sync(None)?;

    assert!(
        matches!(outcome, SyncOutcome::Conflict { .. }),
        "{outcome:?}"
    );
    assert_eq!(client.transport().requests().len(), 1);
    assert_eq!(fs::read(&fixture.collection)?, before);
    Ok(())
}

#[test]
fn meta_request_uses_an_supported_client_version() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fixture.seed_default()?;
    let transport = MockTransport::new().with_response(
        SyncMethod::Meta,
        meta_response((100, 100, false, now_secs()?))?,
    );
    let mut client = fixture.client(transport)?;

    client.status()?;

    let requests = client.transport().requests();
    let request = requests
        .first()
        .ok_or_else(|| SyncError::State("missing meta request".to_owned()))?;
    let body = decode_request(request)?;
    let meta: serde_json::Value = serde_json::from_slice(&body)?;
    assert_eq!(meta["v"], wire::SYNC_VERSION);
    assert_eq!(meta["cv"], meta_client_version());
    let version = meta["cv"]
        .as_str()
        .ok_or_else(|| SyncError::State("missing client version".to_owned()))?;
    assert!(version.starts_with("anki,"));
    assert_eq!(version.split(',').count(), 3);
    assert_eq!(version, format!("anki,ranki-0.1.0,{SYNC_PLATFORM}"));
    Ok(())
}

#[test]
fn client_identifiers_report_the_current_platform() {
    assert_eq!(client_version(), format!("ranki,0.1.0,1,{SYNC_PLATFORM}"));
    assert_eq!(
        meta_client_version(),
        format!("anki,ranki-0.1.0,{SYNC_PLATFORM}")
    );
}

#[test]
fn local_cards_with_an_empty_remote_need_a_choice() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 2))?;
    let before = fs::read(&fixture.collection)?;
    fixture.seed_default()?;
    let transport = MockTransport::new().with_response(
        SyncMethod::Meta,
        meta_response((100, 100, true, now_secs()?))?,
    );
    let mut client = fixture.client(transport)?;

    let outcome = client.sync(None)?;

    assert!(matches!(outcome, SyncOutcome::Conflict { .. }));
    assert_eq!(client.transport().requests().len(), 1);
    assert_eq!(fs::read(&fixture.collection)?, before);
    assert_eq!(client.state().last_mod, None);
    Ok(())
}

#[test]
fn local_changes_upload_when_remote_is_unchanged() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 1))?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((100, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((250, 500, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    let outcome = client.sync(None)?;

    assert_eq!(outcome, SyncOutcome::Uploaded);
    let requests = client.transport().requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0].method, SyncMethod::Meta);
    assert_eq!(requests[1].method, SyncMethod::Upload);
    assert_eq!(requests[2].method, SyncMethod::Meta);
    assert_eq!(client.state().last_mod, Some(250));
    assert_eq!(client.state().last_local_mod, Some(200));
    Ok(())
}

/// Both copies changed, so the rows this copy changed are replayed onto the
/// download and uploaded, and what only the other side changed is kept.
#[test]
fn both_changed_merges_the_local_change_into_the_download() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 1))?;
    mark_synced(&fixture.collection)?;
    write_note(&fixture.collection, (0, 300, -1), "local")?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_usn: 4,
            ..SyncState::default()
        },
    )?;
    let remote = fixture.directory.path().join("remote.anki2");
    make_collection(&remote, (500, 100, 1))?;
    mark_synced(&remote)?;
    write_note(&remote, (0, 100, 1), "base")?;
    write_note(&remote, (7, 450, 5), "phone")?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((600, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    let outcome = client.sync(None)?;

    assert_eq!(outcome, SyncOutcome::Merged);
    assert_eq!(
        note_fields(&fixture.collection, 0)?.as_deref(),
        Some("local")
    );
    assert_eq!(
        note_fields(&fixture.collection, 7)?.as_deref(),
        Some("phone")
    );
    // The replayed row is labelled one past the server's USN, so a client that
    // only pulls changes sees it. The row the other side wrote keeps its own.
    assert_eq!(note_usn(&fixture.collection, 0)?, Some(8));
    assert_eq!(note_usn(&fixture.collection, 7)?, Some(5));
    assert_eq!(client.state().last_mod, Some(600));
    let requests = client.transport().requests();
    let methods = requests
        .iter()
        .map(|request| request.method)
        .collect::<Vec<_>>();
    assert_eq!(
        methods,
        [
            SyncMethod::Meta,
            SyncMethod::Download,
            SyncMethod::Upload,
            SyncMethod::Meta
        ]
    );
    let sent = requests
        .get(2)
        .ok_or_else(|| SyncError::State("missing upload".to_owned()))?;
    assert_eq!(decode_request(sent)?, fs::read(&fixture.collection)?);
    Ok(())
}

/// A row both copies changed keeps the later modification time.
#[test]
fn merge_keeps_the_later_row() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 0))?;
    write_note(&fixture.collection, (1, 300, -1), "local older")?;
    write_note(&fixture.collection, (2, 500, -1), "local newer")?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_usn: 4,
            ..SyncState::default()
        },
    )?;
    let remote = fixture.directory.path().join("remote.anki2");
    make_collection(&remote, (500, 100, 0))?;
    write_note(&remote, (1, 400, 6), "remote newer")?;
    write_note(&remote, (2, 450, 6), "remote older")?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((600, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Merged);

    assert_eq!(
        note_fields(&fixture.collection, 1)?.as_deref(),
        Some("remote newer")
    );
    assert_eq!(
        note_fields(&fixture.collection, 2)?.as_deref(),
        Some("local newer")
    );
    Ok(())
}

/// A deletion made through the store keeps the structure stamp, so the merge
/// runs and the deletion beats the other copy's copy of the note.
#[test]
fn merge_applies_a_local_deletion() -> TestResult {
    let fixture = Fixture::new()?;
    {
        let mut collection =
            AnkiCollection::create(&fixture.collection).expect("create");
        collection
            .add_note(&ranki_model::NewNote {
                model_id: 1,
                deck_id: 1,
                fields: vec![String::from("front"), String::from("back")],
                tags: Vec::new(),
            })
            .expect("add note");
        collection.checkpoint().expect("checkpoint");
        collection.close().expect("close");
    }
    let note_id: i64 = Connection::open(&fixture.collection)?.query_row(
        "SELECT id FROM notes",
        [],
        |row| row.get(0),
    )?;
    let (mod_time, scm): (i64, i64) = Connection::open(&fixture.collection)?
        .query_row("SELECT mod, scm FROM col WHERE id = 1", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    mark_synced(&fixture.collection)?;
    // What the other device still holds: the collection before the deletion.
    let remote = fixture.directory.path().join("remote.anki2");
    fs::copy(&fixture.collection, &remote)?;
    {
        let connection = Connection::open(&remote)?;
        connection.execute(
            "UPDATE col SET mod = ?1 WHERE id = 1",
            params![mod_time + 400],
        )?;
    }
    {
        let mut collection =
            AnkiCollection::open(&fixture.collection).expect("open");
        collection.remove_note(note_id).expect("remove note");
        collection.close().expect("close");
    }
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(mod_time),
            last_local_mod: Some(mod_time),
            last_usn: 4,
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((mod_time + 400, scm, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((mod_time + 500, scm, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Merged);

    assert_eq!(note_fields(&fixture.collection, note_id)?, None);
    assert_eq!(
        column_i64(&fixture.collection, "SELECT count(*) FROM cards")?,
        0
    );
    assert_eq!(
        column_i64(&fixture.collection, "SELECT count(*) FROM graves")?,
        2
    );
    assert_eq!(
        column_i64(&fixture.collection, "SELECT usn FROM graves")?,
        8
    );
    Ok(())
}

/// A merge on a collection Ranki itself created, so the row copy runs against
/// the real schema rather than the smaller fixture.
#[test]
fn merge_runs_on_a_collection_ranki_created() -> TestResult {
    let fixture = Fixture::new()?;
    {
        let mut collection =
            AnkiCollection::create(&fixture.collection).expect("create");
        collection
            .add_note(&ranki_model::NewNote {
                model_id: 1,
                deck_id: 1,
                fields: vec![String::from("front"), String::from("back")],
                tags: Vec::new(),
            })
            .expect("add note");
        collection.checkpoint().expect("checkpoint");
        collection.close().expect("close");
    }
    let (mod_time, scm, note_id, note_mod): (i64, i64, i64, i64) =
        Connection::open(&fixture.collection)?.query_row(
            "SELECT col.mod, col.scm, notes.id, notes.mod FROM col, notes \
             WHERE col.id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
    mark_synced(&fixture.collection)?;
    // The desktop edits the note, then something else advances the collection.
    write_note(&fixture.collection, (note_id, note_mod + 200, -1), "local")?;
    {
        let connection = Connection::open(&fixture.collection)?;
        connection.execute(
            "UPDATE col SET mod = ?1 WHERE id = 1",
            params![mod_time + 1],
        )?;
    }
    let remote = fixture.directory.path().join("remote.anki2");
    fs::copy(&fixture.collection, &remote)?;
    // The phone edited the same note earlier, and its own upload moved the
    // collection forward.
    write_note(&remote, (note_id, note_mod + 100, 6), "phone")?;
    {
        let connection = Connection::open(&remote)?;
        connection.execute(
            "UPDATE col SET mod = ?1 WHERE id = 1",
            params![mod_time + 2],
        )?;
    }
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(mod_time),
            last_local_mod: Some(mod_time),
            last_usn: 4,
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((mod_time + 2, scm, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((mod_time + 3, scm, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Merged);

    assert_eq!(
        note_fields(&fixture.collection, note_id)?.as_deref(),
        Some("local")
    );
    // The merged file still opens as a Ranki collection.
    AnkiCollection::open(&fixture.collection).expect("merged collection");
    assert_eq!(
        column_i64(&fixture.collection, "SELECT count(*) FROM notes")?,
        1
    );
    Ok(())
}

/// A previous upload whose stamp was never recorded leaves its rows past the
/// saved USN, and a merge carries them over as well.
#[test]
fn merge_replays_rows_an_unrecorded_upload_labelled() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 0))?;
    write_note(&fixture.collection, (5, 300, 9), "imported")?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_usn: 4,
            ..SyncState::default()
        },
    )?;
    let remote = fixture.directory.path().join("remote.anki2");
    make_collection(&remote, (500, 100, 0))?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((600, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Merged);

    assert_eq!(
        note_fields(&fixture.collection, 5)?.as_deref(),
        Some("imported")
    );
    // Labelled with this upload's USN, so a client that pulls only changes
    // sees it.
    assert_eq!(note_usn(&fixture.collection, 5)?, Some(8));
    Ok(())
}

/// A row only this copy changed keeps the local value even when its clock runs
/// behind the copy it replaces.
#[test]
fn a_slow_local_clock_keeps_the_only_edit() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 0))?;
    write_note(&fixture.collection, (0, 390, -1), "local")?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_usn: 4,
            ..SyncState::default()
        },
    )?;
    let remote = fixture.directory.path().join("remote.anki2");
    make_collection(&remote, (500, 100, 0))?;
    // The other copy still has the row it synced long ago.
    write_note(&remote, (0, 400, 1), "base")?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((600, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Merged);

    assert_eq!(
        note_fields(&fixture.collection, 0)?.as_deref(),
        Some("local")
    );
    Ok(())
}

/// A row both copies changed to the same modification time keeps the local one.
#[test]
fn a_tie_keeps_the_local_row() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 0))?;
    write_note(&fixture.collection, (0, 400, -1), "local")?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_usn: 4,
            ..SyncState::default()
        },
    )?;
    let remote = fixture.directory.path().join("remote.anki2");
    make_collection(&remote, (500, 100, 0))?;
    write_note(&remote, (0, 400, 6), "remote")?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((600, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Merged);

    assert_eq!(
        note_fields(&fixture.collection, 0)?.as_deref(),
        Some("local")
    );
    Ok(())
}

/// A deck deletion already published before the last sync is history, not a
/// structure change, so it must not block the next merge.
#[test]
fn a_deck_deletion_before_the_last_sync_does_not_block_a_merge() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 1))?;
    mark_synced(&fixture.collection)?;
    write_note(&fixture.collection, (0, 300, -1), "local")?;
    write_grave(&fixture.collection, (42, 2, 4))?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_usn: 4,
            ..SyncState::default()
        },
    )?;
    let remote = fixture.directory.path().join("remote.anki2");
    make_collection(&remote, (500, 100, 1))?;
    write_grave(&remote, (42, 2, 4))?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((600, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Merged);

    assert_eq!(
        note_fields(&fixture.collection, 0)?.as_deref(),
        Some("local")
    );
    Ok(())
}

/// A write that lands while the merged collection is being uploaded keeps the
/// live collection, and the next sync merges it in.
#[test]
fn a_merge_keeps_a_collection_edited_while_it_uploads() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 1))?;
    write_note(&fixture.collection, (0, 300, -1), "local")?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_usn: 4,
            ..SyncState::default()
        },
    )?;
    let remote = fixture.directory.path().join("remote.anki2");
    make_collection(&remote, (500, 100, 1))?;
    mark_synced(&remote)?;
    write_note(&remote, (7, 450, 6), "phone")?;
    let before = fs::read(&fixture.collection)?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((600, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(EditOnUpload {
        inner: transport,
        collection: fixture.collection.clone(),
    })?;

    let error = client.sync(None);

    assert!(
        matches!(
            error,
            Err(SyncError::Conflict(ref reason))
                if reason == "local collection changed during sync"
        ),
        "{error:?}"
    );
    // The write kept the live collection, so it holds the row the other side
    // wrote, and a retry merges it.
    assert_eq!(
        note_fields(&fixture.collection, 0)?.as_deref(),
        Some("local")
    );
    assert_eq!(note_fields(&fixture.collection, 7)?, None);
    assert!(
        column_i64(&fixture.collection, "SELECT mod FROM col WHERE id = 1")?
            > 200
    );
    assert_ne!(fs::read(&fixture.collection)?, before);
    Ok(())
}

/// Writes the collection the way a store write does, so its stamp moves.
fn touch_stamp(path: &Path, delta: i64) -> TestResult {
    let connection = Connection::open(path)?;
    connection.execute(
        "UPDATE col SET mod = mod + ?1 WHERE id = 1",
        params![delta],
    )?;
    Ok(())
}

/// A window writes the collection on its own thread, so it installs a
/// replacement there. A write that lands before the install keeps the live
/// collection, and the merge that would have replaced it is refused.
#[test]
fn a_staged_merge_keeps_a_collection_edited_before_it_installs() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 1))?;
    write_note(&fixture.collection, (0, 300, -1), "local")?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_usn: 4,
            ..SyncState::default()
        },
    )?;
    let remote = fixture.directory.path().join("remote.anki2");
    make_collection(&remote, (500, 100, 1))?;
    mark_synced(&remote)?;
    write_note(&remote, (7, 450, 6), "phone")?;
    let before = fs::read(&fixture.collection)?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((600, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;
    client.stage_install();

    let synced = client.sync_with_media_usn(None)?;

    assert_eq!(synced.outcome, SyncOutcome::Merged);
    let staged = synced.staged.expect("the merge is staged");
    assert_eq!(fs::read(&fixture.collection)?, before);

    // The frame's own write, after the merge read the collection.
    write_note(&fixture.collection, (1, 350, -1), "typed")?;
    touch_stamp(&fixture.collection, 1)?;

    let refused = staged.install();

    assert!(
        matches!(
            refused,
            Err(SyncError::Conflict(ref reason))
                if reason == "local collection changed during sync"
        ),
        "{refused:?}"
    );
    // The write kept the live collection.
    assert_eq!(
        note_fields(&fixture.collection, 0)?.as_deref(),
        Some("local")
    );
    assert_eq!(
        note_fields(&fixture.collection, 1)?.as_deref(),
        Some("typed")
    );
    assert_eq!(note_fields(&fixture.collection, 7)?, None);
    // The stamps did not move with it, so the next sync reads the replacement
    // and merges the other side's row in instead of uploading over it.
    let saved: SyncState =
        serde_json::from_str(&fs::read_to_string(&fixture.state_path)?)?;
    assert_eq!(saved.last_mod, Some(100));
    assert_eq!(saved.last_usn, 4);
    Ok(())
}

/// A staged download replaces the collection when the caller installs it.
#[test]
fn a_staged_download_installs_when_the_caller_asks() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            ..SyncState::default()
        },
    )?;
    let remote = fixture.directory.path().join("remote.anki2");
    make_collection(&remote, (500, 100, 2))?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?);
    let mut client = fixture.client(transport)?;
    client.stage_install();

    let synced = client.sync_with_media_usn(None)?;

    assert_eq!(synced.outcome, SyncOutcome::Downloaded);
    let staged = synced.staged.expect("the download is staged");
    assert_eq!(
        column_i64(&fixture.collection, "SELECT mod FROM col WHERE id = 1")?,
        100
    );
    // The stamps wait for the replacement, so a refusal would leave them.
    let saved: SyncState =
        serde_json::from_str(&fs::read_to_string(&fixture.state_path)?)?;
    assert_eq!(saved.last_mod, Some(100));

    staged.install()?;

    assert_eq!(
        column_i64(&fixture.collection, "SELECT mod FROM col WHERE id = 1")?,
        500
    );
    let saved: SyncState =
        serde_json::from_str(&fs::read_to_string(&fixture.state_path)?)?;
    assert_eq!(saved.last_mod, Some(500));
    assert_eq!(
        column_i64(&fixture.collection, "SELECT count(*) FROM notes")?,
        2
    );
    Ok(())
}

/// A checkpoint that cannot be written after the replacement must not hide the
/// replacement from the caller.
#[cfg(unix)]
#[test]
fn a_merge_reports_the_replacement_when_the_checkpoint_cannot_be_saved()
-> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 1))?;
    write_note(&fixture.collection, (0, 300, -1), "local")?;
    let state_dir = fixture.directory.path().join("state");
    fs::create_dir_all(&state_dir)?;
    let state_path = state_dir.join("sync.json");
    write_state(
        &state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_usn: 4,
            ..SyncState::default()
        },
    )?;
    let remote = fixture.directory.path().join("remote.anki2");
    make_collection(&remote, (500, 100, 1))?;
    mark_synced(&remote)?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((600, 100, false, now_secs()?))?,
        );
    let mut client = SyncClient::new(
        transport,
        &fixture.collection,
        &fixture.media,
        &state_path,
    )?;
    // What a full disk or a permissions change looks like: the state file
    // cannot take a new entry.
    fs::set_permissions(&state_dir, Permissions::from_mode(0o500))?;

    let outcome = client.sync(None);

    fs::set_permissions(&state_dir, Permissions::from_mode(0o700))?;
    // The checkpoint did not land, which is the failure this covers.
    let saved: SyncState =
        serde_json::from_str(&fs::read_to_string(&state_path)?)?;
    assert_eq!(saved.last_mod, Some(100));
    assert_eq!(outcome?, SyncOutcome::Merged);
    assert_eq!(
        note_fields(&fixture.collection, 0)?.as_deref(),
        Some("local")
    );
    Ok(())
}

/// Edits the live collection while an upload is in flight, the way another
/// writer in the window does.
struct EditOnUpload {
    inner: MockTransport,
    collection: PathBuf,
}

impl SyncTransport for EditOnUpload {
    fn host_key(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        self.inner.host_key(body)
    }

    fn meta(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        self.inner.meta(body)
    }

    fn upload(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        {
            let connection = Connection::open(&self.collection)?;
            connection
                .execute("UPDATE col SET mod = mod + 1 WHERE id = 1", [])?;
        }
        self.inner.upload(body)
    }

    fn download(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        self.inner.download(body)
    }

    fn media_begin(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        self.inner.media_begin(body)
    }

    fn media_changes(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        self.inner.media_changes(body)
    }

    fn media_upload(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        self.inner.media_upload(body)
    }

    fn media_download(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        self.inner.media_download(body)
    }

    fn set_endpoint(&mut self, endpoint: &str) -> TestResult<()> {
        self.inner.set_endpoint(endpoint)
    }

    fn set_host_key(&mut self, key: &str) {
        self.inner.set_host_key(key);
    }

    fn retry_policy(&self) -> RetryPolicy {
        self.inner.retry_policy()
    }
}

/// A stamp that is not the one this upload wrote belongs to another device, so
/// the next sync still fetches its write.
#[test]
fn a_stamp_from_another_device_is_not_recorded_as_synced() -> TestResult {
    let fixture = Fixture::new()?;
    // Later than the merge's own stamp, the way a write that landed afterwards
    // would be.
    let later = now_secs()?.saturating_mul(1000).saturating_add(60_000);
    fixture.make_collection((200, 100, 1))?;
    write_note(&fixture.collection, (0, 300, -1), "local")?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_usn: 4,
            ..SyncState::default()
        },
    )?;
    let remote = fixture.directory.path().join("remote.anki2");
    make_collection(&remote, (500, 100, 1))?;
    mark_synced(&remote)?;
    let other = fixture.directory.path().join("other.anki2");
    make_collection(&other, (later, 100, 1))?;
    mark_synced(&other)?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        // Another device stored a collection between our upload and this read.
        .with_response(
            SyncMethod::Meta,
            meta_response((later, 100, false, now_secs()?))?,
        )
        .with_response(
            SyncMethod::Meta,
            meta_response((later, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&other)?)?)
        .with_response(
            SyncMethod::Meta,
            meta_response((later, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Merged);
    assert_eq!(client.state().last_mod, Some(100));

    assert_eq!(client.sync(None)?, SyncOutcome::Downloaded);
    assert_eq!(client.state().last_mod, Some(later));
    Ok(())
}

/// Two devices that read the same server USN both upload as the next one, so
/// the later upload replaces the earlier one and neither notices. The copy that
/// was replaced has to merge what it changed instead of downloading over it.
#[test]
fn a_replaced_upload_merges_instead_of_downloading() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((600, 100, 3))?;
    mark_synced(&fixture.collection)?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(500),
            last_local_mod: Some(500),
            last_usn: 7,
            ..SyncState::default()
        },
    )?;
    // This copy edits notes 0 and 2 and uploads them as USN 8.
    write_note(&fixture.collection, (0, 620, -1), "here")?;
    write_note(&fixture.collection, (2, 620, -1), "gone here")?;
    // The other copy read the same base, edited note 1, deleted note 2, and
    // uploaded its collection as the same USN 8.
    let remote = fixture.directory.path().join("remote.anki2");
    make_collection(&remote, (700, 100, 2))?;
    mark_synced(&remote)?;
    write_note(&remote, (1, 550, 8), "phone")?;
    write_grave(&remote, (2, 1, 8))?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((650, 100, false, now_secs()?))?,
        )
        // The same USN with a stamp this copy's upload did not write.
        .with_response(
            SyncMethod::Meta,
            meta_stamps((700, 100, false, now_secs()?), 0, 8)?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_stamps((800, 100, false, now_secs()?), 0, 9)?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Uploaded);
    assert_eq!(client.state().last_usn, 8);
    assert_eq!(client.state().last_mod, Some(650));

    assert_eq!(client.sync(None)?, SyncOutcome::Merged);

    assert_eq!(
        note_fields(&fixture.collection, 0)?.as_deref(),
        Some("here")
    );
    assert_eq!(
        note_fields(&fixture.collection, 1)?.as_deref(),
        Some("phone")
    );
    // The deletion the other copy made at the same USN stays deleted.
    assert_eq!(note_fields(&fixture.collection, 2)?, None);
    Ok(())
}

/// An explicit full upload is a replacement, so it moves the structure stamp and
/// the other side replaces its copy instead of pulling changes.
#[test]
fn full_upload_renews_the_structure_stamp() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 1))?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((100, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((250, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    client.full_upload()?;

    assert!(
        column_i64(&fixture.collection, "SELECT scm FROM col WHERE id = 1")?
            > 100
    );
    assert_eq!(client.state().last_mod, Some(250));
    Ok(())
}

/// A merge whose upload fails leaves the local collection alone, so the next
/// attempt still finds the rows this copy changed.
#[test]
fn a_failed_merge_upload_keeps_the_local_change() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 1))?;
    mark_synced(&fixture.collection)?;
    write_note(&fixture.collection, (0, 300, -1), "local")?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_usn: 4,
            ..SyncState::default()
        },
    )?;
    let remote = fixture.directory.path().join("remote.anki2");
    make_collection(&remote, (500, 100, 1))?;
    mark_synced(&remote)?;
    write_note(&remote, (7, 450, 6), "phone")?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, MockResponse::error(500, "boom"));
    let mut client = fixture.client(transport)?;

    assert!(matches!(client.sync(None)?, SyncOutcome::RetryLater { .. }));
    assert_eq!(
        note_fields(&fixture.collection, 0)?.as_deref(),
        Some("local")
    );
    assert_eq!(note_usn(&fixture.collection, 0)?, Some(-1));

    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((600, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Merged);
    assert_eq!(
        note_fields(&fixture.collection, 0)?.as_deref(),
        Some("local")
    );
    assert_eq!(
        note_fields(&fixture.collection, 7)?.as_deref(),
        Some("phone")
    );
    Ok(())
}

/// The other side deleted a note this copy changed, and the deletion wins so
/// the merged collection carries no orphaned cards.
#[test]
fn merge_drops_a_change_to_a_remotely_deleted_note() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 1))?;
    mark_synced(&fixture.collection)?;
    write_note(&fixture.collection, (0, 300, -1), "local")?;
    write_card(&fixture.collection, (0, 0, 300, -1))?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_usn: 4,
            ..SyncState::default()
        },
    )?;
    let remote = fixture.directory.path().join("remote.anki2");
    make_collection(&remote, (500, 100, 0))?;
    write_grave(&remote, (0, 1, 6))?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((600, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Merged);

    assert_eq!(note_fields(&fixture.collection, 0)?, None);
    assert_eq!(
        column_i64(&fixture.collection, "SELECT count(*) FROM cards")?,
        0
    );
    Ok(())
}

/// An upload keeps the structure stamp both copies share, so the other side can
/// still take the next change as a merge rather than a replacement.
#[test]
fn upload_keeps_the_shared_structure_stamp() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 1))?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((100, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((250, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Uploaded);

    assert_eq!(
        column_i64(&fixture.collection, "SELECT scm FROM col WHERE id = 1")?,
        100
    );
    assert_eq!(
        column_i64(&fixture.collection, "SELECT usn FROM col WHERE id = 1")?,
        8
    );
    assert_eq!(note_usn(&fixture.collection, 0)?, Some(8));
    Ok(())
}

/// An upload of a collection whose structure changed is stamped with the
/// current time, which makes the other side replace its copy.
#[test]
fn upload_stamps_a_structure_change() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 400, 1))?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((100, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((250, 400, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Uploaded);

    assert!(
        column_i64(&fixture.collection, "SELECT scm FROM col WHERE id = 1")?
            > 400
    );
    Ok(())
}

/// A full upload marks the server copy with the uploader's fresh schema time.
/// The device that did not change must take that copy without a manual choice.
#[test]
fn another_device_upload_downloads_instead_of_asking() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            ..SyncState::default()
        },
    )?;
    let source = fixture.directory.path().join("source.anki2");
    make_collection(&source, (900, 500, 2))?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((900, 500, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&source)?)?);
    let mut client = fixture.client(transport)?;

    let outcome = client.sync(None)?;

    assert_eq!(outcome, SyncOutcome::Downloaded);
    assert_eq!(client.state().last_mod, Some(900));
    assert_eq!(client.state().last_local_mod, Some(900));
    Ok(())
}

/// `AnkiWeb` re-stamps `col.mod` when it stores a collection. That new stamp
/// must be read as the last sync, not as a second, remote change.
#[test]
fn server_restamp_after_upload_is_not_a_remote_change() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((200, 100, 1))?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((100, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((900, 100, false, now_secs()?))?,
        )
        .with_response(
            SyncMethod::Meta,
            meta_response((900, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Uploaded);
    assert_eq!(client.state().last_mod, Some(900));

    assert_eq!(client.sync(None)?, SyncOutcome::NoChanges);
    Ok(())
}

#[test]
fn two_empty_collections_need_no_choice() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 0))?;
    fixture.seed_default()?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((200, 200, true, now_secs()?))?,
        )
        .with_response(
            SyncMethod::Meta,
            meta_response((200, 200, true, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::NoChanges);
    assert_eq!(client.sync(None)?, SyncOutcome::NoChanges);
    assert_eq!(client.transport().requests().len(), 2);
    assert_eq!(client.state().last_mod, None);
    Ok(())
}

#[test]
fn local_info_reads_schema18_collations() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    add_unicase_index(&fixture.collection)?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new().with_response(
        SyncMethod::Meta,
        meta_response((100, 100, false, now_secs()?))?,
    );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::NoChanges);
    Ok(())
}

#[test]
fn empty_local_collection_downloads_a_populated_remote() -> TestResult {
    let fixture = Fixture::new()?;
    let source = fixture.directory.path().join("source.anki2");
    make_collection(&source, (900, 500, 1))?;
    fixture.make_collection((100, 100, 0))?;
    fixture.seed_default()?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((900, 500, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&source)?)?)
        .with_response(
            SyncMethod::Meta,
            meta_response((900, 500, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    let outcome = client.sync(None)?;

    assert_eq!(outcome, SyncOutcome::Downloaded);
    let connection = Connection::open(&fixture.collection)?;
    let cards: i64 =
        connection
            .query_row("SELECT count(*) FROM cards", [], |row| row.get(0))?;
    assert_eq!(cards, 1);
    Ok(())
}

#[test]
fn synced_collection_keeps_deck_steps_from_ankiweb() -> TestResult {
    let fixture = Fixture::new()?;
    let source = fixture.directory.path().join("source.anki2");
    make_collection(&source, (900, 500, 1))?;
    {
        let connection = Connection::open(&source)?;
        let decks = json!({"1": {"id": 1, "conf": 1}}).to_string();
        let dconf = json!({
            "1": {
                "id": 1,
                "new": {"delays": [5.0, 20.0]},
                "lapse": {"delays": [3.0]},
            }
        })
        .to_string();
        connection.execute(
            "UPDATE col SET decks = ?1, dconf = ?2 WHERE id = 1",
            params![decks, dconf],
        )?;
    }
    fixture.make_collection((100, 100, 0))?;
    fixture.seed_default()?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((900, 500, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&source)?)?)
        .with_response(
            SyncMethod::Meta,
            meta_response((900, 500, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Downloaded);

    let store = AnkiCollection::open(&fixture.collection)
        .expect("open synced collection");
    assert_eq!(
        store.deck_steps(1).expect("steps"),
        DeckSteps {
            learning: vec![300, 1_200],
            relearning: vec![180],
        }
    );
    Ok(())
}

#[test]
fn full_download_restores_remote_media() -> TestResult {
    let fixture = Fixture::new()?;
    let source = fixture.directory.path().join("source.anki2");
    make_collection(&source, (900, 200, 1))?;
    fixture.make_collection((100, 100, 0))?;
    fixture.seed_default()?;
    let transport = MockTransport::new()
        .with_response(SyncMethod::Download, download_ok(fs::read(&source)?)?)
        .with_response(SyncMethod::MediaBegin, media_begin(1)?)
        .with_response(
            SyncMethod::MediaChanges,
            media_changes_response(&[(
                "flag.png",
                1,
                "b297e6188e634a5e3ec2d366d8ec7cf3564af58a",
            )])?,
        )
        .with_response(
            SyncMethod::MediaDownload,
            media_download_response("flag.png", b"flag bytes")?,
        )
        .with_response(
            SyncMethod::Meta,
            meta_response((900, 200, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    client.full_download()?;
    client.sync_media()?;

    assert_eq!(fs::read(fixture.media.join("flag.png"))?, b"flag bytes");
    let methods: Vec<SyncMethod> = client
        .transport()
        .requests()
        .iter()
        .map(|request| request.method)
        .collect();
    assert_eq!(
        methods,
        [
            SyncMethod::Download,
            SyncMethod::MediaBegin,
            SyncMethod::MediaChanges,
            SyncMethod::MediaDownload,
        ]
    );
    let begin = client
        .transport()
        .requests()
        .iter()
        .find(|request| request.method == SyncMethod::MediaBegin)
        .expect("begin request");
    let begin_body = decode_request(begin)?;
    let begin_json: serde_json::Value = serde_json::from_slice(&begin_body)?;
    assert_eq!(begin_json.get("v"), Some(&json!(meta_client_version())));
    Ok(())
}

#[test]
fn unchanged_collection_still_syncs_new_media() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response_with_media((100, 100, false, now_secs()?), 1)?,
        )
        .with_response(
            SyncMethod::MediaChanges,
            media_changes_response(&[(
                "Afghanistan.png",
                1,
                "b297e6188e634a5e3ec2d366d8ec7cf3564af58a",
            )])?,
        )
        .with_response(
            SyncMethod::MediaDownload,
            media_download_response("Afghanistan.png", b"flag bytes")?,
        )
        .with_response(
            SyncMethod::Meta,
            meta_response_with_media((100, 100, false, now_secs()?), 1)?,
        );
    let mut client = fixture.client(transport)?;

    let first = client.sync_with_media_usn(None)?;
    assert_eq!(first.outcome, SyncOutcome::NoChanges);
    assert_eq!(first.media_usn, 1);
    client.sync_media_with_usn(first.media_usn)?;
    assert_eq!(
        fs::read(fixture.media.join("Afghanistan.png"))?,
        b"flag bytes"
    );
    assert_eq!(client.state().last_media_usn, 1);

    let second = client.sync_with_media_usn(None)?;
    assert_eq!(second.outcome, SyncOutcome::NoChanges);
    client.sync_media_with_usn(second.media_usn)?;
    let methods: Vec<SyncMethod> = client
        .transport()
        .requests()
        .iter()
        .map(|request| request.method)
        .collect();
    assert_eq!(
        methods,
        [
            SyncMethod::Meta,
            SyncMethod::MediaChanges,
            SyncMethod::MediaDownload,
            SyncMethod::Meta,
        ]
    );
    Ok(())
}

#[test]
fn unchanged_media_usn_skips_media_requests() -> TestResult {
    let directory = TempDir::new()?;
    let collection = directory.path().join("collection.anki2");
    let media = directory.path().join("media");
    let state_path = directory.path().join("sync.json");
    make_collection(&collection, (100, 100, 1))?;
    fs::create_dir_all(&media)?;
    fs::write(media.join("keep.png"), b"keep")?;
    mark_media_synced(&media);
    write_state(
        &state_path,
        &SyncState {
            host_key: fixture_key(&directory),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_media_usn: 1,
            media_scan_usn: 1,
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new().with_response(
        SyncMethod::Meta,
        meta_response_with_media((100, 100, false, now_secs()?), 1)?,
    );
    let mut client =
        SyncClient::new(transport, &collection, &media, &state_path)?;

    let synced = client.sync_with_media_usn(None)?;
    assert_eq!(synced.outcome, SyncOutcome::NoChanges);
    assert_eq!(synced.media_usn, 1);
    client.sync_media_with_usn(synced.media_usn)?;
    let methods: Vec<SyncMethod> = client
        .transport()
        .requests()
        .iter()
        .map(|request| request.method)
        .collect();
    assert_eq!(methods, [SyncMethod::Meta]);
    Ok(())
}

#[test]
fn carried_media_usn_downloads_new_media() -> TestResult {
    let directory = TempDir::new()?;
    let collection = directory.path().join("collection.anki2");
    let media = directory.path().join("media");
    let state_path = directory.path().join("sync.json");
    make_collection(&collection, (100, 100, 1))?;
    fs::create_dir_all(&media)?;
    fs::write(media.join("keep.png"), b"keep")?;
    mark_media_synced(&media);
    write_state(
        &state_path,
        &SyncState {
            host_key: fixture_key(&directory),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_media_usn: 1,
            media_scan_usn: 1,
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response_with_media((100, 100, false, now_secs()?), 2)?,
        )
        .with_response(
            SyncMethod::MediaChanges,
            MockResponse::ok_json(&json!({
                "data": [["new.png", 2, "b297e6188e634a5e3ec2d366d8ec7cf3564af58a"]],
                "err": ""
            }))?,
        )
        .with_response(
            SyncMethod::MediaDownload,
            MockResponse::ok_bytes(media_zip("new.png", b"new bytes")?)?,
        );
    let mut client =
        SyncClient::new(transport, &collection, &media, &state_path)?;

    let synced = client.sync_with_media_usn(None)?;
    assert_eq!(synced.outcome, SyncOutcome::NoChanges);
    assert_eq!(synced.media_usn, 2);
    client.sync_media_with_usn(synced.media_usn)?;
    assert_eq!(fs::read(media.join("new.png"))?, b"new bytes");
    assert_eq!(client.state().last_media_usn, 2);
    let requests = client.transport().requests();
    let changes = requests
        .iter()
        .find(|request| request.method == SyncMethod::MediaChanges)
        .expect("changes request");
    assert_eq!(changes_last_usn(changes)?, 1);
    let methods: Vec<SyncMethod> =
        requests.iter().map(|request| request.method).collect();
    assert_eq!(
        methods,
        [
            SyncMethod::Meta,
            SyncMethod::MediaChanges,
            SyncMethod::MediaDownload
        ]
    );
    Ok(())
}

#[test]
fn a_new_local_file_is_uploaded_once() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fs::create_dir_all(&fixture.media)?;
    fs::write(fixture.media.join(".keep"), b"keep")?;
    mark_media_synced(&fixture.media);
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_media_usn: 1,
            media_scan_usn: 1,
            ..SyncState::default()
        },
    )?;
    settle();
    fs::write(fixture.media.join("local.png"), b"local bytes")?;
    let transport = MockTransport::new()
        .with_response(SyncMethod::MediaUpload, upload_reply(1, 2)?);
    let mut client = fixture.client(transport)?;

    client.sync_media_with_usn(1)?;

    let requests = client.transport().requests();
    assert_eq!(
        requests
            .iter()
            .map(|request| request.method)
            .collect::<Vec<_>>(),
        [SyncMethod::MediaUpload]
    );
    assert_eq!(
        uploaded_entries(&requests[0])?,
        [("local.png".to_owned(), Some(b"local bytes".to_vec()))]
    );
    assert_eq!(client.state().last_media_usn, 2);

    client.sync_media_with_usn(2)?;
    assert_eq!(client.transport().requests().len(), 1);
    Ok(())
}

/// A change another program makes to a media file mid-sync.
type Hook = Box<dyn FnMut() + Send>;

/// Runs a hook on a media request, the way another program changing a file
/// mid-sync would.
struct Hooked {
    inner: MockTransport,
    on_begin: Option<Hook>,
    on_changes: Option<Hook>,
}

impl Hooked {
    const fn new(inner: MockTransport) -> Self {
        Self {
            inner,
            on_begin: None,
            on_changes: None,
        }
    }

    fn at_begin(mut self, hook: impl FnMut() + Send + 'static) -> Self {
        self.on_begin = Some(Box::new(hook));
        self
    }

    fn at_changes(mut self, hook: impl FnMut() + Send + 'static) -> Self {
        self.on_changes = Some(Box::new(hook));
        self
    }

    fn run(hook: &mut Option<Hook>) {
        if let Some(callback) = hook {
            callback();
        }
    }
}

impl SyncTransport for Hooked {
    fn host_key(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        self.inner.host_key(body)
    }

    fn meta(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        self.inner.meta(body)
    }

    fn upload(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        self.inner.upload(body)
    }

    fn download(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        self.inner.download(body)
    }

    fn media_begin(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        Self::run(&mut self.on_begin);
        self.inner.media_begin(body)
    }

    fn media_changes(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        Self::run(&mut self.on_changes);
        self.inner.media_changes(body)
    }

    fn media_upload(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        self.inner.media_upload(body)
    }

    fn media_download(&mut self, body: &[u8]) -> TestResult<SyncResponse> {
        self.inner.media_download(body)
    }

    fn set_endpoint(&mut self, endpoint: &str) -> TestResult<()> {
        self.inner.set_endpoint(endpoint)
    }

    fn set_host_key(&mut self, key: &str) {
        self.inner.set_host_key(key);
    }

    fn retry_policy(&self) -> RetryPolicy {
        self.inner.retry_policy()
    }
}

#[test]
fn a_file_emptied_before_its_batch_leaves_no_row_behind() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fs::create_dir_all(&fixture.media)?;
    fs::write(fixture.media.join("keep.png"), b"keep")?;
    mark_media_synced(&fixture.media);
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_media_usn: 1,
            media_scan_usn: 1,
            ..SyncState::default()
        },
    )?;
    settle();
    fs::write(fixture.media.join("good.png"), b"good bytes")?;
    fs::write(fixture.media.join("short.png"), b"full bytes")?;
    let short = fixture.media.join("short.png");
    let transport = Hooked::new(
        MockTransport::new()
            .with_response(SyncMethod::MediaBegin, media_begin(1)?)
            .with_response(SyncMethod::MediaUpload, upload_reply(1, 2)?),
    )
    .at_begin(move || fs::write(&short, b"").expect("empty the file"));
    let mut client = fixture.client(transport)?;

    client.sync_media()?;

    let requests = client.transport().inner.requests();
    let upload = requests
        .iter()
        .find(|request| request.method == SyncMethod::MediaUpload)
        .expect("upload request");
    assert_eq!(
        uploaded_entries(upload)?,
        [("good.png".to_owned(), Some(b"good bytes".to_vec()))],
        "the emptied file does not hold up the batch"
    );
    let database = MediaDb::open(&media_db_path(&fixture.media))?;
    assert!(
        database.entry("short.png")?.is_none(),
        "a file the server would refuse leaves no row behind"
    );
    Ok(())
}

#[test]
fn a_file_the_server_will_not_take_is_dropped_instead_of_failing() -> TestResult
{
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fs::create_dir_all(&fixture.media)?;
    fs::write(fixture.media.join("keep.png"), b"keep")?;
    mark_media_synced(&fixture.media);
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_media_usn: 1,
            media_scan_usn: 1,
            ..SyncState::default()
        },
    )?;
    // A row an older Anki wrote on macOS, before names were composed.
    let database = MediaDb::open(&media_db_path(&fixture.media))?;
    database.record_row(&MediaFile {
        name: String::from("e\u{301}.png"),
        sha1: Some(media::sha1_hex(b"pixels")),
        mtime: 1,
        pending: true,
    })?;
    drop(database);
    let mut client = fixture.client(MockTransport::new())?;

    client.sync_media_with_usn(1)?;

    assert_eq!(
        client.transport().request_count(),
        0,
        "the refused row never reaches the wire"
    );
    let database = MediaDb::open(&media_db_path(&fixture.media))?;
    assert!(database.entry("e\u{301}.png")?.is_none());
    Ok(())
}

#[cfg(unix)]
#[test]
fn an_unreadable_file_is_dropped_and_the_sync_continues() -> TestResult {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fs::create_dir_all(&fixture.media)?;
    mark_media_synced(&fixture.media);
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_media_usn: 1,
            media_scan_usn: 1,
            ..SyncState::default()
        },
    )?;
    settle();
    fs::write(fixture.media.join("good.png"), b"good bytes")?;
    fs::write(fixture.media.join("locked.png"), b"pixels")?;
    let locked = fixture.media.join("locked.png");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000))?;
    let readable = fs::read(&locked).is_ok();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o644))?;
    if readable {
        // The test user reads anything, so there is nothing to prove.
        return Ok(());
    }
    let transport = Hooked::new(
        MockTransport::new()
            .with_response(
                SyncMethod::MediaChanges,
                media_changes_response(&[])?,
            )
            .with_response(SyncMethod::MediaUpload, upload_reply(1, 3)?),
    )
    .at_changes(move || {
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000))
            .expect("lock the file");
    });
    let mut client = fixture.client(transport)?;

    client.sync_media_with_usn(2)?;

    let requests = client.transport().inner.requests();
    let upload = requests
        .iter()
        .find(|request| request.method == SyncMethod::MediaUpload)
        .expect("upload request");
    assert_eq!(
        uploaded_entries(upload)?,
        [("good.png".to_owned(), Some(b"good bytes".to_vec()))],
        "one unreadable file does not fail the batch"
    );
    let database = MediaDb::open(&media_db_path(&fixture.media))?;
    assert!(database.entry("locked.png")?.is_none());
    Ok(())
}

#[test]
fn a_large_media_batch_stops_at_the_size_budget() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fs::create_dir_all(&fixture.media)?;
    let bytes: usize = 900_000;
    // One file past the budget's worth of files per batch.
    #[expect(
        clippy::integer_division,
        reason = "the batch holds that many whole files"
    )]
    let per_batch = media::UPLOAD_TARGET_BYTES / bytes + 1;
    let count = per_batch.saturating_mul(2).saturating_add(1);
    mark_media_synced(&fixture.media);
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_media_usn: 1,
            media_scan_usn: 1,
            ..SyncState::default()
        },
    )?;
    settle();
    let name = |index: usize| format!("big-{index}.png");
    for index in 0..count {
        fs::write(fixture.media.join(name(index)), vec![b'b'; bytes])?;
    }
    let mut transport = MockTransport::new();
    let mut sent: usize = 0;
    while sent < count {
        let batch = count.saturating_sub(sent).min(per_batch);
        sent = sent.saturating_add(batch);
        let usn = i32::try_from(sent.saturating_add(1)).unwrap_or(i32::MAX);
        transport = transport
            .with_response(SyncMethod::MediaUpload, upload_reply(batch, usn)?);
    }
    let mut client = fixture.client(transport)?;

    client.sync_media_with_usn(1)?;

    let uploads = client
        .transport()
        .requests()
        .iter()
        .filter(|request| request.method == SyncMethod::MediaUpload)
        .count();
    assert_eq!(uploads, 3, "the size budget splits the batch");
    // One server media USN table entry per file, counted from the one the
    // folder started at.
    assert_eq!(
        client.state().last_media_usn,
        i32::try_from(count.saturating_add(1)).unwrap_or(i32::MAX)
    );
    Ok(())
}

#[test]
fn a_file_removed_locally_uploads_its_deletion() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fs::create_dir_all(&fixture.media)?;
    fs::write(fixture.media.join("keep.png"), b"keep")?;
    fs::write(fixture.media.join("gone.png"), b"pixels")?;
    mark_media_synced(&fixture.media);
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_media_usn: 1,
            media_scan_usn: 1,
            ..SyncState::default()
        },
    )?;
    settle();
    fs::remove_file(fixture.media.join("gone.png"))?;
    let transport = MockTransport::new()
        .with_response(SyncMethod::MediaUpload, upload_reply(1, 2)?);
    let mut client = fixture.client(transport)?;

    client.sync_media_with_usn(1)?;

    let requests = client.transport().requests();
    assert_eq!(
        requests
            .iter()
            .map(|request| request.method)
            .collect::<Vec<_>>(),
        [SyncMethod::MediaUpload]
    );
    assert_eq!(
        uploaded_entries(&requests[0])?,
        [("gone.png".to_owned(), None)]
    );
    assert_eq!(client.state().last_media_usn, 2);
    Ok(())
}

#[test]
fn a_folder_with_only_junk_files_refills_instead_of_deleting() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fs::create_dir_all(&fixture.media)?;
    fs::write(fixture.media.join("pic.png"), b"pixels")?;
    mark_media_synced(&fixture.media);
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_media_usn: 1,
            media_scan_usn: 1,
            ..SyncState::default()
        },
    )?;
    // What a wiped media folder looks like on a desktop: one file AnkiWeb
    // never carries, and none that it does.
    settle();
    fs::remove_file(fixture.media.join("pic.png"))?;
    fs::write(fixture.media.join(".DS_Store"), b"junk")?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::MediaChanges,
            media_changes_response(&[(
                "pic.png",
                1,
                "09bc7b2dcc9a510f4ab3a40c47f7a4cb77954356",
            )])?,
        )
        .with_response(
            SyncMethod::MediaDownload,
            media_download_response("pic.png", b"pixels")?,
        );
    let mut client = fixture.client(transport)?;

    client.sync_media_with_usn(1)?;

    assert_eq!(fs::read(fixture.media.join("pic.png"))?, b"pixels");
    let methods: Vec<SyncMethod> = client
        .transport()
        .requests()
        .iter()
        .map(|request| request.method)
        .collect();
    assert_eq!(
        methods,
        [SyncMethod::MediaChanges, SyncMethod::MediaDownload],
        "a wiped folder refills, it never uploads deletions"
    );

    // The refill recorded where the folder stands, so the next batch of server
    // changes resumes from the checkpoint instead of walking everything again.
    let transport = MockTransport::new()
        .with_response(SyncMethod::MediaChanges, media_changes_response(&[])?);
    let mut client = fixture.client(transport)?;
    client.sync_media_with_usn(2)?;
    let changes = client
        .transport()
        .requests()
        .iter()
        .find(|request| request.method == SyncMethod::MediaChanges)
        .expect("changes request");
    assert_eq!(changes_last_usn(changes)?, 1);
    Ok(())
}

#[test]
fn a_file_removed_on_the_server_waits_in_the_trash() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fs::create_dir_all(&fixture.media)?;
    fs::write(fixture.media.join(".keep"), b"keep")?;
    fs::write(fixture.media.join("gone.png"), b"pixels")?;
    mark_media_synced(&fixture.media);
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_media_usn: 1,
            media_scan_usn: 1,
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new().with_response(
        SyncMethod::MediaChanges,
        media_changes_response(&[("gone.png", 2, "")])?,
    );
    let mut client = fixture.client(transport)?;

    client.sync_media_with_usn(2)?;

    assert!(!fixture.media.join("gone.png").exists());
    assert!(
        fixture
            .media
            .with_file_name("media.trash")
            .join("gone.png")
            .exists(),
        "a remote deletion stays recoverable"
    );
    assert_eq!(client.state().last_media_usn, 2);
    Ok(())
}

#[test]
fn media_the_server_already_has_is_not_uploaded_again() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fs::create_dir_all(&fixture.media)?;
    fs::write(fixture.media.join("flag.png"), b"flag bytes")?;
    fs::write(fixture.media.join("only-here.png"), b"local only")?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_media_usn: 1,
            media_scan_usn: 1,
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::MediaChanges,
            media_changes_response(&[(
                "flag.png",
                1,
                "b297e6188e634a5e3ec2d366d8ec7cf3564af58a",
            )])?,
        )
        .with_response(SyncMethod::MediaUpload, upload_reply(1, 2)?);
    let mut client = fixture.client(transport)?;

    client.sync_media_with_usn(1)?;

    let requests = client.transport().requests();
    assert_eq!(
        requests
            .iter()
            .map(|request| request.method)
            .collect::<Vec<_>>(),
        [SyncMethod::MediaChanges, SyncMethod::MediaUpload]
    );
    let changes = changes_last_usn(&requests[0])?;
    assert_eq!(changes, 0, "a folder with no history walks the manifest");
    assert_eq!(
        uploaded_entries(&requests[1])?,
        [("only-here.png".to_owned(), Some(b"local only".to_vec()))]
    );
    Ok(())
}

#[test]
fn downloaded_media_is_not_uploaded_back() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fixture.seed_default()?;
    let transport = MockTransport::new()
        .with_response(SyncMethod::MediaBegin, media_begin(1)?)
        .with_response(
            SyncMethod::MediaChanges,
            media_changes_response(&[(
                "flag.png",
                1,
                "b297e6188e634a5e3ec2d366d8ec7cf3564af58a",
            )])?,
        )
        .with_response(
            SyncMethod::MediaDownload,
            media_download_response("flag.png", b"flag bytes")?,
        );
    let mut client = fixture.client(transport)?;

    client.sync_media()?;
    assert_eq!(fs::read(fixture.media.join("flag.png"))?, b"flag bytes");
    let downloaded = client.transport().request_count();

    client.sync_media_with_usn(1)?;
    assert_eq!(client.transport().request_count(), downloaded);
    Ok(())
}

/// Breaks only the card count, leaving collection metadata readable.
fn poison_card_count(path: &Path) -> TestResult {
    let connection = Connection::open(path)?;
    connection.execute(
        "CREATE INDEX ix_cards_nid ON cards(nid COLLATE nocase)",
        [],
    )?;
    connection.execute("PRAGMA writable_schema = ON", [])?;
    connection.execute(
        "UPDATE sqlite_master SET sql = ?1 \
         WHERE type = 'index' AND name = 'ix_cards_nid'",
        params![
            "CREATE INDEX ix_cards_nid ON cards(nid COLLATE no_such_collation)"
        ],
    )?;
    connection.execute("PRAGMA writable_schema = OFF", [])?;
    Ok(())
}

#[test]
fn known_media_usn_skips_media_begin() -> TestResult {
    let directory = TempDir::new()?;
    let collection = directory.path().join("collection.anki2");
    let media = directory.path().join("media");
    let state_path = directory.path().join("sync.json");
    make_collection(&collection, (100, 100, 1))?;
    write_state(
        &state_path,
        &SyncState {
            host_key: fixture_key(&directory),
            last_mod: Some(100),
            last_local_mod: Some(100),
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response_with_media((100, 100, false, now_secs()?), 1)?,
        )
        .with_response(SyncMethod::MediaBegin, media_begin(9)?)
        .with_response(
            SyncMethod::MediaChanges,
            MockResponse::ok_json(&json!({
                "data": [["known.png", 1, "b297e6188e634a5e3ec2d366d8ec7cf3564af58a"]],
                "err": ""
            }))?,
        )
        .with_response(
            SyncMethod::MediaDownload,
            MockResponse::ok_bytes(media_zip("known.png", b"flag bytes")?)?,
        );
    let mut client =
        SyncClient::new(transport, &collection, &media, &state_path)?;

    let status = client.status()?;
    assert_eq!(status.media_usn, 1);
    client.sync_media_with_usn(status.media_usn)?;

    assert_eq!(fs::read(media.join("known.png"))?, b"flag bytes");
    let methods: Vec<SyncMethod> = client
        .transport()
        .requests()
        .iter()
        .map(|request| request.method)
        .collect();
    assert_eq!(
        methods,
        [
            SyncMethod::Meta,
            SyncMethod::MediaChanges,
            SyncMethod::MediaDownload
        ]
    );
    assert_eq!(client.state().last_media_usn, 1);
    Ok(())
}

#[test]
fn synced_collection_skips_the_card_count() -> TestResult {
    let directory = TempDir::new()?;
    let collection = directory.path().join("collection.anki2");
    let media = directory.path().join("media");
    let state_path = directory.path().join("sync.json");
    make_collection(&collection, (100, 100, 1))?;
    poison_card_count(&collection)?;
    write_state(
        &state_path,
        &SyncState {
            host_key: fixture_key(&directory),
            last_mod: Some(100),
            last_local_mod: Some(100),
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new().with_response(
        SyncMethod::Meta,
        meta_response((100, 100, false, now_secs()?))?,
    );
    let mut client =
        SyncClient::new(transport, &collection, &media, &state_path)?;

    assert_eq!(client.sync(None)?, SyncOutcome::NoChanges);
    assert_eq!(client.transport().request_count(), 1);
    Ok(())
}

#[test]
fn first_sync_still_counts_cards() -> TestResult {
    let directory = TempDir::new()?;
    let collection = directory.path().join("collection.anki2");
    let media = directory.path().join("media");
    let state_path = directory.path().join("sync.json");
    make_collection(&collection, (100, 100, 1))?;
    poison_card_count(&collection)?;
    write_state(&state_path, &seeded_state(&fixture_key(&directory)))?;
    let transport = MockTransport::new().with_response(
        SyncMethod::Meta,
        meta_response((100, 100, false, now_secs()?))?,
    );
    let mut client =
        SyncClient::new(transport, &collection, &media, &state_path)?;

    assert!(matches!(client.sync(None), Err(SyncError::Database(_))));
    Ok(())
}

#[test]
fn set_host_key_does_not_rewrite_an_unchanged_key() -> TestResult {
    let directory = TempDir::new()?;
    let state_path = directory.path().join("sync.json");
    let state = SyncState {
        host_key: "same-key".to_owned(),
        last_mod: Some(42),
        ..SyncState::default()
    };
    let mut text = serde_json::to_string(&state)?;
    text.push('\n');
    fs::write(&state_path, &text)?;

    set_host_key(&state_path, "same-key")?;
    assert_eq!(fs::read_to_string(&state_path)?, text);

    set_host_key(&state_path, "new-key")?;
    let updated = SyncState::load(&state_path)?;
    assert_eq!(updated.host_key, "new-key");
    assert_eq!(updated.last_mod, Some(42));
    Ok(())
}

#[test]
fn matching_media_usn_refills_an_empty_media_folder() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fs::create_dir_all(&fixture.media)?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_media_usn: 1,
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response_with_media((100, 100, false, now_secs()?), 1)?,
        )
        .with_response(SyncMethod::MediaBegin, media_begin(1)?)
        .with_response(
            SyncMethod::MediaChanges,
            media_changes_response(&[(
                "Afghanistan.png",
                1,
                "b297e6188e634a5e3ec2d366d8ec7cf3564af58a",
            )])?,
        )
        .with_response(
            SyncMethod::MediaDownload,
            media_download_response("Afghanistan.png", b"flag bytes")?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::NoChanges);
    client.sync_media()?;
    assert_eq!(
        fs::read(fixture.media.join("Afghanistan.png"))?,
        b"flag bytes"
    );
    let methods: Vec<SyncMethod> = client
        .transport()
        .requests()
        .iter()
        .map(|request| request.method)
        .collect();
    assert_eq!(
        methods,
        [
            SyncMethod::Meta,
            SyncMethod::MediaBegin,
            SyncMethod::MediaChanges,
            SyncMethod::MediaDownload,
        ]
    );
    Ok(())
}

#[test]
fn failed_media_refill_keeps_retrying() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_media_usn: 1,
            ..SyncState::default()
        },
    )?;
    let changes = || {
        media_changes_response(&[(
            "Afghanistan.png",
            1,
            "b297e6188e634a5e3ec2d366d8ec7cf3564af58a",
        )])
    };
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response_with_media((100, 100, false, now_secs()?), 1)?,
        )
        .with_response(SyncMethod::MediaBegin, media_begin(1)?)
        .with_response(SyncMethod::MediaChanges, changes()?)
        .with_failure(SyncMethod::MediaDownload, SyncError::Timeout)
        .with_response(
            SyncMethod::Meta,
            meta_response_with_media((100, 100, false, now_secs()?), 1)?,
        )
        .with_response(SyncMethod::MediaBegin, media_begin(1)?)
        .with_response(SyncMethod::MediaChanges, changes()?)
        .with_response(
            SyncMethod::MediaDownload,
            media_download_response("Afghanistan.png", b"flag bytes")?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::NoChanges);
    assert!(matches!(client.sync_media(), Err(SyncError::Timeout)));
    assert!(client.state().media_refill_needed);
    assert!(
        fs::read_to_string(&fixture.state_path)?
            .contains("\"media_refill_needed\":true")
    );

    fs::create_dir_all(&fixture.media)?;
    fs::write(fixture.media.join(".partial"), b"partial")?;

    assert_eq!(client.sync(None)?, SyncOutcome::NoChanges);
    client.sync_media()?;
    assert_eq!(
        fs::read(fixture.media.join("Afghanistan.png"))?,
        b"flag bytes"
    );
    assert!(!client.state().media_refill_needed);
    Ok(())
}

#[test]
fn a_media_refill_resumes_from_its_checkpoint() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fs::create_dir_all(&fixture.media)?;
    fs::write(fixture.media.join("old.png"), b"old bytes")?;
    mark_media_synced(&fixture.media);
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_media_usn: 2,
            media_scan_usn: 2,
            media_refill_needed: true,
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new()
        .with_response(SyncMethod::MediaBegin, media_begin(3)?)
        .with_response(
            SyncMethod::MediaChanges,
            media_changes_response(&[(
                "late.png",
                3,
                "8ca7fb2f88e412618b0dc9caa9cabac52d27b0bf",
            )])?,
        )
        .with_response(
            SyncMethod::MediaDownload,
            media_download_response("late.png", b"late bytes")?,
        );
    let mut client = fixture.client(transport)?;

    client.sync_media()?;

    assert_eq!(fs::read(fixture.media.join("late.png"))?, b"late bytes");
    assert_eq!(client.state().media_scan_usn, 3);
    assert!(!client.state().media_refill_needed);
    let cursors = client
        .transport()
        .requests()
        .iter()
        .filter(|request| request.method == SyncMethod::MediaChanges)
        .map(changes_last_usn)
        .collect::<TestResult<Vec<_>>>()?;
    assert_eq!(cursors, [2]);
    Ok(())
}

#[test]
fn incremental_media_sync_starts_at_the_checkpoint() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fs::create_dir_all(&fixture.media)?;
    fs::write(fixture.media.join("old.png"), b"old bytes")?;
    mark_media_synced(&fixture.media);
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_media_usn: 1,
            media_scan_usn: 1,
            ..SyncState::default()
        },
    )?;
    let transport = MockTransport::new()
        .with_response(SyncMethod::MediaBegin, media_begin(2)?)
        .with_response(
            SyncMethod::MediaChanges,
            media_changes_response(&[(
                "new.png",
                2,
                "8ca7fb2f88e412618b0dc9caa9cabac52d27b0bf",
            )])?,
        )
        .with_response(
            SyncMethod::MediaDownload,
            media_download_response("new.png", b"late bytes")?,
        );
    let mut client = fixture.client(transport)?;

    client.sync_media()?;

    assert_eq!(fs::read(fixture.media.join("new.png"))?, b"late bytes");
    assert_eq!(client.state().media_scan_usn, 2);
    assert_eq!(client.state().last_media_usn, 2);
    let cursors = client
        .transport()
        .requests()
        .iter()
        .filter(|request| request.method == SyncMethod::MediaChanges)
        .map(changes_last_usn)
        .collect::<TestResult<Vec<_>>>()?;
    assert_eq!(cursors, [1]);
    Ok(())
}

#[test]
fn interrupted_media_sync_resumes_from_the_saved_checkpoint() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fs::create_dir_all(&fixture.media)?;
    fs::write(fixture.media.join("flag.png"), b"flag bytes")?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_media_usn: 1,
            media_scan_usn: 1,
            ..SyncState::default()
        },
    )?;
    let first = MockTransport::new()
        .with_response(SyncMethod::MediaBegin, media_begin(3)?)
        .with_response(
            SyncMethod::MediaChanges,
            media_changes_response(&[(
                "flag.png",
                2,
                "b297e6188e634a5e3ec2d366d8ec7cf3564af58a",
            )])?,
        )
        .with_response(
            SyncMethod::MediaChanges,
            media_changes_response(&[(
                "late.png",
                3,
                "8ca7fb2f88e412618b0dc9caa9cabac52d27b0bf",
            )])?,
        )
        .with_failure(SyncMethod::MediaDownload, SyncError::Timeout);
    let mut client = fixture.client(first)?;

    assert_eq!(client.sync_media(), Err(SyncError::Timeout));
    assert_eq!(SyncState::load(&fixture.state_path)?.media_scan_usn, 2);
    assert_eq!(SyncState::load(&fixture.state_path)?.last_media_usn, 1);

    let second = MockTransport::new()
        .with_response(SyncMethod::MediaBegin, media_begin(3)?)
        .with_response(
            SyncMethod::MediaChanges,
            media_changes_response(&[(
                "late.png",
                3,
                "8ca7fb2f88e412618b0dc9caa9cabac52d27b0bf",
            )])?,
        )
        .with_response(
            SyncMethod::MediaDownload,
            media_download_response("late.png", b"late bytes")?,
        );
    let mut client = fixture.client(second)?;

    client.sync_media()?;

    assert_eq!(fs::read(fixture.media.join("late.png"))?, b"late bytes");
    assert_eq!(client.state().media_scan_usn, 3);
    assert_eq!(client.state().last_media_usn, 3);
    let cursors = client
        .transport()
        .requests()
        .iter()
        .filter(|request| request.method == SyncMethod::MediaChanges)
        .map(changes_last_usn)
        .collect::<TestResult<Vec<_>>>()?;
    assert_eq!(cursors, [2]);
    Ok(())
}

#[test]
fn timed_out_meta_failure_is_retried() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fixture.seed_default()?;
    let transport = MockTransport::new()
        .with_failure(SyncMethod::Meta, SyncError::Timeout)
        .with_response(
            SyncMethod::Meta,
            meta_response((100, 100, false, now_secs()?))?,
        )
        .with_retry_policy(RetryPolicy {
            retries: 2,
            backoff: Duration::ZERO,
        });
    let mut client = fixture.client(transport)?;

    let status = assert_status(&mut client)?;

    assert_eq!(status.mod_time, 100);
    assert_eq!(client.transport().request_count(), 2);
    Ok(())
}

#[test]
fn no_credentials_disables_sync_without_requests() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    let mut client = fixture.client(MockTransport::new())?;

    assert_eq!(client.sync(None)?, SyncOutcome::Disabled);
    assert_eq!(client.transport().request_count(), 0);
    Ok(())
}

#[test]
fn login_writes_state_with_mode_0600() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    let key = fixture.key();
    let transport = MockTransport::new()
        .with_response(SyncMethod::HostKey, host_key_response(&key)?);
    let mut client = fixture.client(transport)?;

    client.login(&Credentials::new(fixture.login(), fixture.login()))?;

    #[cfg(unix)]
    {
        let metadata = fs::metadata(&fixture.state_path)?;
        assert_eq!(metadata.mode() & 0o777, 0o600);
    }
    Ok(())
}

#[test]
fn zstd_frame_roundtrips_with_size_header() -> TestResult {
    let payload = b"zstd payload".to_vec();
    let response = SyncResponse {
        status: 200,
        headers: headers(&[(
            ORIGINAL_SIZE_HEADER,
            &payload.len().to_string(),
        )])?,
        body: wire::frame(&payload)?,
    };

    assert_eq!(wire::decode(&response)?, payload);
    Ok(())
}

#[test]
fn transport_failure_is_propagated() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fixture.seed_default()?;
    let transport = MockTransport::new().with_failure(
        SyncMethod::Meta,
        SyncError::Network("offline".to_owned()),
    );
    let mut client = fixture.client(transport)?;

    assert!(matches!(client.status(), Err(SyncError::Network(_))));
    assert_eq!(client.transport().request_count(), 1);
    Ok(())
}

#[test]
fn corrupt_download_keeps_old_collection() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    let before = fs::read(&fixture.collection)?;
    fixture.seed_default()?;
    let transport = MockTransport::new().with_response(
        SyncMethod::Download,
        MockResponse::raw(
            200,
            b"nope".to_vec(),
            headers(&[(ORIGINAL_SIZE_HEADER, "4")])?,
        ),
    );
    let mut client = fixture.client(transport)?;

    assert!(matches!(client.full_download(), Err(SyncError::Decode(_))));
    assert_eq!(fs::read(&fixture.collection)?, before);
    Ok(())
}

#[test]
fn retryable_sync_failure_returns_retry_later() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fixture.seed_default()?;
    let transport = MockTransport::new()
        .with_failure(SyncMethod::Meta, SyncError::Timeout)
        .with_retry_policy(RetryPolicy {
            retries: 0,
            backoff: Duration::ZERO,
        });
    let mut client = fixture.client(transport)?;

    assert!(matches!(client.sync(None)?, SyncOutcome::RetryLater { .. }));
    assert_eq!(client.state().failures, 1);
    Ok(())
}

#[test]
fn offline_sync_reports_no_network_without_retrying() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fixture.seed_default()?;
    let transport = MockTransport::new()
        .with_failure(SyncMethod::Meta, SyncError::Offline)
        .with_retry_policy(RetryPolicy {
            retries: 2,
            backoff: Duration::ZERO,
        });
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Offline);
    assert_eq!(client.transport().request_count(), 1);
    assert_eq!(client.state().failures, 0);
    Ok(())
}

#[test]
fn redirect_updates_endpoint() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fixture.seed_default()?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            MockResponse::raw(
                308,
                Vec::new(),
                headers(&[("location", "https://sync.ankiweb.net/")])?,
            ),
        )
        .with_response(
            SyncMethod::Meta,
            meta_response((100, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    client.status()?;

    assert_eq!(client.state().endpoint, "https://sync.ankiweb.net/");
    let requests = client.transport().requests();
    assert_eq!(requests.len(), 2);
    let second = requests.get(1).ok_or_else(|| {
        SyncError::State("missing redirected request".to_owned())
    })?;
    assert_eq!(second.endpoint, "https://sync.ankiweb.net/");
    Ok(())
}

/// Transport that answers media downloads from a shared queue of batches.
#[derive(Clone, Default)]
struct ParallelMedia {
    state: Arc<Mutex<ParallelState>>,
}

#[derive(Default)]
struct ParallelState {
    downloaded: Vec<String>,
    active: usize,
    peak: usize,
}

#[derive(serde::Deserialize)]
struct DownloadFiles {
    files: Vec<String>,
}

impl ParallelMedia {
    fn lock(&self) -> TestResult<MutexGuard<'_, ParallelState>> {
        self.state.lock().map_err(|error| {
            SyncError::State(format!("media state poisoned: {error}"))
        })
    }

    fn enter(&self) -> TestResult<()> {
        let mut state = self.lock()?;
        state.active = state.active.saturating_add(1);
        state.peak = state.peak.max(state.active);
        Ok(())
    }

    fn leave(&self, files: &[String]) -> TestResult<()> {
        let mut state = self.lock()?;
        state.active = state.active.saturating_sub(1);
        state.downloaded.extend(files.iter().cloned());
        Ok(())
    }
}

fn media_zip_many(entries: &[(String, Vec<u8>)]) -> TestResult<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options: FileOptions<'_, '_, ()> = FileOptions::default()
        .compression_method(zip::CompressionMethod::Stored);
    let mut map = HashMap::new();
    for (index, (name, bytes)) in entries.iter().enumerate() {
        let stored = index.to_string();
        map.insert(stored.clone(), name.clone());
        zip.start_file(stored, options)
            .map_err(|error| SyncError::Decode(error.to_string()))?;
        zip.write_all(bytes)?;
    }
    let meta = serde_json::to_vec(&map)?;
    zip.start_file("_meta", options)
        .map_err(|error| SyncError::Decode(error.to_string()))?;
    zip.write_all(&meta)?;
    let cursor = zip
        .finish()
        .map_err(|error| SyncError::Decode(error.to_string()))?;
    Ok(cursor.into_inner())
}

impl SyncTransport for ParallelMedia {
    fn host_key(&mut self, _body: &[u8]) -> crate::Result<SyncResponse> {
        Err(SyncError::Network("unexpected login".to_owned()))
    }

    fn meta(&mut self, _body: &[u8]) -> crate::Result<SyncResponse> {
        Err(SyncError::Network("unexpected meta".to_owned()))
    }

    fn upload(&mut self, _body: &[u8]) -> crate::Result<SyncResponse> {
        Err(SyncError::Network("unexpected upload".to_owned()))
    }

    fn download(&mut self, _body: &[u8]) -> crate::Result<SyncResponse> {
        Err(SyncError::Network("unexpected download".to_owned()))
    }

    fn media_begin(&mut self, _body: &[u8]) -> crate::Result<SyncResponse> {
        media_begin(MEDIA_FILES).map(SyncResponse::from)
    }

    fn media_changes(&mut self, _body: &[u8]) -> crate::Result<SyncResponse> {
        let data = (1..=MEDIA_FILES)
            .map(|index| {
                json!([
                    format!("file-{index}.png"),
                    index,
                    format!("sha-{index}")
                ])
            })
            .collect::<Vec<_>>();
        MockResponse::ok_json(&json!({ "data": data, "err": "" }))
            .map(SyncResponse::from)
    }

    fn media_download(&mut self, body: &[u8]) -> crate::Result<SyncResponse> {
        let response = SyncResponse {
            body: body.to_vec(),
            ..SyncResponse::default()
        };
        let request: DownloadFiles =
            serde_json::from_slice(&wire::decode(&response)?)?;
        self.enter()?;
        thread::sleep(Duration::from_millis(20));
        let entries = request
            .files
            .iter()
            .map(|name| (name.clone(), name.as_bytes().to_vec()))
            .collect::<Vec<_>>();
        self.leave(&request.files)?;
        MockResponse::ok_bytes(media_zip_many(&entries)?)
            .map(SyncResponse::from)
    }

    fn media_upload(&mut self, _body: &[u8]) -> crate::Result<SyncResponse> {
        Err(SyncError::Decode("unexpected media upload".to_owned()))
    }

    fn media_download_worker(&self) -> Option<Box<dyn SyncTransport>> {
        Some(Box::new(self.clone()))
    }

    fn set_endpoint(&mut self, _endpoint: &str) -> crate::Result<()> {
        Ok(())
    }

    fn set_host_key(&mut self, _key: &str) {}
}

#[test]
fn media_downloads_run_in_parallel_batches() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fixture.seed_default()?;
    let transport = ParallelMedia::default();
    let mut client = fixture.client(transport.clone())?;

    client.sync_media()?;

    let expected = usize::try_from(MEDIA_FILES)
        .map_err(|error| SyncError::State(error.to_string()))?;
    assert_eq!(fs::read_dir(&fixture.media)?.count(), expected);
    assert_eq!(fs::read(fixture.media.join("file-30.png"))?, b"file-30.png");
    let state = transport.lock()?;
    assert_eq!(state.downloaded.len(), expected);
    assert!(state.peak > 1, "peak concurrency was {}", state.peak);
    Ok(())
}

/// Media transport that records what it served, can fail one batch, and can
/// hold every batch until the batches after it have finished.
#[derive(Clone)]
struct ScriptedMedia {
    groups: Vec<Vec<String>>,
    batches: Vec<Vec<String>>,
    reverse: bool,
    failure: Option<usize>,
    state: Arc<Mutex<ScriptedState>>,
    finished: Arc<Condvar>,
}

#[derive(Default)]
struct ScriptedState {
    requested: Vec<usize>,
    completed: Vec<usize>,
}

fn poisoned(error: &PoisonError<MutexGuard<'_, ScriptedState>>) -> SyncError {
    SyncError::State(format!("scripted media poisoned: {error}"))
}

impl ScriptedMedia {
    fn new(groups: &[&[&str]], reverse: bool, failure: Option<usize>) -> Self {
        let manifest = groups
            .iter()
            .map(|names| names.iter().map(|name| (*name).to_owned()).collect())
            .collect::<Vec<Vec<String>>>();
        let batches = manifest
            .iter()
            .flat_map(|group| {
                group.chunks(media::DOWNLOAD_BATCH).map(<[String]>::to_vec)
            })
            .collect::<Vec<Vec<String>>>();
        Self {
            groups: manifest,
            batches,
            reverse,
            failure,
            state: Arc::new(Mutex::new(ScriptedState::default())),
            finished: Arc::new(Condvar::new()),
        }
    }

    fn lock(&self) -> TestResult<MutexGuard<'_, ScriptedState>> {
        self.state.lock().map_err(|error| poisoned(&error))
    }

    fn batch_of(&self, files: &[String]) -> Option<usize> {
        let first = files.first()?;
        self.batches
            .iter()
            .position(|batch| batch.first() == Some(first))
    }

    fn request(&self, index: usize) -> TestResult<()> {
        self.lock()?.requested.push(index);
        Ok(())
    }

    /// Holds a batch until every batch after it is done, so the last batch
    /// finishes first without sleeping.
    fn wait_for_later(&self, index: usize) -> TestResult<()> {
        let mut state = self.lock()?;
        while self.pending(&state, index) {
            state = self.wait_for_more(state)?;
        }
        Ok(())
    }

    fn wait_for_more<'a>(
        &'a self,
        state: MutexGuard<'a, ScriptedState>,
    ) -> TestResult<MutexGuard<'a, ScriptedState>> {
        let guard = self
            .finished
            .wait(state)
            .map_err(|error| poisoned(&error))?;
        Ok(guard)
    }

    fn pending(&self, state: &ScriptedState, index: usize) -> bool {
        self.batches.iter().enumerate().any(|(other, _)| {
            other > index && !state.completed.contains(&other)
        })
    }

    fn complete(&self, index: usize) -> TestResult<()> {
        let mut state = self.lock()?;
        state.completed.push(index);
        self.finished.notify_all();
        Ok(())
    }

    fn completed(&self) -> TestResult<Vec<usize>> {
        Ok(self.lock()?.completed.clone())
    }

    fn requested(&self) -> TestResult<Vec<usize>> {
        Ok(self.lock()?.requested.clone())
    }
}

impl SyncTransport for ScriptedMedia {
    fn host_key(&mut self, _body: &[u8]) -> crate::Result<SyncResponse> {
        Err(SyncError::Network("unexpected login".to_owned()))
    }

    fn meta(&mut self, _body: &[u8]) -> crate::Result<SyncResponse> {
        Err(SyncError::Network("unexpected meta".to_owned()))
    }

    fn upload(&mut self, _body: &[u8]) -> crate::Result<SyncResponse> {
        Err(SyncError::Network("unexpected upload".to_owned()))
    }

    fn download(&mut self, _body: &[u8]) -> crate::Result<SyncResponse> {
        Err(SyncError::Network("unexpected download".to_owned()))
    }

    fn media_begin(&mut self, _body: &[u8]) -> crate::Result<SyncResponse> {
        let usn = i32::try_from(self.groups.len())
            .map_err(|error| SyncError::State(error.to_string()))?;
        media_begin(usn).map(SyncResponse::from)
    }

    fn media_changes(&mut self, body: &[u8]) -> crate::Result<SyncResponse> {
        let last_usn = body_last_usn(&wire::decode(&SyncResponse {
            body: body.to_vec(),
            ..SyncResponse::default()
        })?)?;
        let index = usize::try_from(last_usn)
            .map_err(|error| SyncError::State(error.to_string()))?;
        let names = self.groups.get(index).ok_or_else(|| {
            SyncError::Decode("no media changes group".to_owned())
        })?;
        let usn = last_usn.saturating_add(1);
        let data = names
            .iter()
            .map(|name| json!([name, usn, format!("sha-{name}")]))
            .collect::<Vec<_>>();
        MockResponse::ok_json(&json!({ "data": data, "err": "" }))
            .map(SyncResponse::from)
    }

    fn media_download(&mut self, body: &[u8]) -> crate::Result<SyncResponse> {
        let files = download_files(body)?;
        let index = self.batch_of(&files).ok_or_else(|| {
            SyncError::Decode("unknown media batch".to_owned())
        })?;
        self.request(index)?;
        if self.reverse {
            self.wait_for_later(index)?;
        }
        if self.failure == Some(index) {
            return Err(SyncError::Timeout);
        }
        self.complete(index)?;
        let entries = files
            .iter()
            .map(|name| (name.clone(), name.as_bytes().to_vec()))
            .collect::<Vec<_>>();
        MockResponse::ok_bytes(media_zip_many(&entries)?)
            .map(SyncResponse::from)
    }

    fn media_upload(&mut self, _body: &[u8]) -> crate::Result<SyncResponse> {
        Err(SyncError::Decode("unexpected media upload".to_owned()))
    }

    fn media_download_worker(&self) -> Option<Box<dyn SyncTransport>> {
        Some(Box::new(self.clone()))
    }

    fn set_endpoint(&mut self, _endpoint: &str) -> crate::Result<()> {
        Ok(())
    }

    fn set_host_key(&mut self, _key: &str) {}

    fn retry_policy(&self) -> RetryPolicy {
        RetryPolicy {
            retries: 0,
            backoff: Duration::ZERO,
        }
    }
}

#[test]
fn media_results_land_by_batch_index_when_downloads_finish_in_reverse()
-> TestResult {
    let files = (1..=60)
        .map(|index| format!("file-{index}.png"))
        .collect::<Vec<_>>();
    let names = files.iter().map(String::as_str).collect::<Vec<_>>();
    let transport = ScriptedMedia::new(&[&names], true, None);
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fixture.seed_default()?;
    let mut client = fixture.client(transport.clone())?;
    let reported = Arc::new(Mutex::new(Vec::<usize>::new()));
    let sink = Arc::clone(&reported);
    client.set_media_progress(Arc::new(move |progress| {
        if let Ok(mut done) = sink.lock() {
            done.push(progress.done);
        }
    }));

    client.sync_media()?;

    assert_eq!(fs::read_dir(&fixture.media)?.count(), 60);
    assert_eq!(fs::read(fixture.media.join("file-51.png"))?, b"file-51.png");
    assert_eq!(
        transport.completed()?,
        [2, 1, 0],
        "the batches must finish in reverse"
    );
    let done = reported
        .lock()
        .map_err(|error| SyncError::State(error.to_string()))?
        .clone();
    assert_eq!(done, [0, 25, 50, 60], "results must be applied by index");
    Ok(())
}

#[test]
fn media_failure_surfaces_after_the_other_batches_land() -> TestResult {
    let transport =
        ScriptedMedia::new(&[&["first.png"], &["second.png"]], false, Some(1));
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fs::create_dir_all(&fixture.media)?;
    fs::write(fixture.media.join("keep.png"), b"keep bytes")?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_media_usn: 0,
            media_scan_usn: 0,
            ..SyncState::default()
        },
    )?;
    let mut client = fixture.client(transport.clone())?;

    assert_eq!(client.sync_media(), Err(SyncError::Timeout));

    assert_eq!(fs::read(fixture.media.join("first.png"))?, b"first.png");
    assert!(!fixture.media.join("second.png").exists());
    assert_eq!(transport.completed()?, [0]);
    let state = SyncState::load(&fixture.state_path)?;
    assert_eq!(state.media_scan_usn, 1);
    assert_eq!(state.last_media_usn, 0);
    Ok(())
}

#[test]
fn media_failure_stops_the_batches_that_follow() -> TestResult {
    let names = (0..10)
        .map(|index| format!("file-{index}.png"))
        .collect::<Vec<_>>();
    let singles = names
        .iter()
        .map(|name| [name.as_str()])
        .collect::<Vec<[&str; 1]>>();
    let groups = singles
        .iter()
        .map(<[&str; 1]>::as_slice)
        .collect::<Vec<&[&str]>>();
    let transport = ScriptedMedia::new(&groups, false, Some(1));
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 1))?;
    fs::create_dir_all(&fixture.media)?;
    fs::write(fixture.media.join("keep.png"), b"keep bytes")?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_media_usn: 0,
            media_scan_usn: 0,
            ..SyncState::default()
        },
    )?;
    let mut client = fixture.client(transport.clone())?;

    assert_eq!(client.sync_media(), Err(SyncError::Timeout));

    let requested = transport.requested()?;
    assert!(
        requested.iter().all(|index| *index < 8),
        "the batches after the failure must not be requested: {requested:?}"
    );
    assert!(requested.contains(&1), "{requested:?}");
    assert_eq!(fs::read_dir(&fixture.media)?.count(), 8);
    assert!(!fixture.media.join("file-1.png").exists());
    assert!(!fixture.media.join("file-8.png").exists());
    assert!(!fixture.media.join("file-9.png").exists());
    assert_eq!(SyncState::load(&fixture.state_path)?.media_scan_usn, 1);
    Ok(())
}

struct EditingDownload {
    inner: MockTransport,
    collection: PathBuf,
}

impl SyncTransport for EditingDownload {
    fn host_key(&mut self, body: &[u8]) -> crate::Result<SyncResponse> {
        self.inner.host_key(body)
    }

    fn meta(&mut self, body: &[u8]) -> crate::Result<SyncResponse> {
        self.inner.meta(body)
    }

    fn upload(&mut self, body: &[u8]) -> crate::Result<SyncResponse> {
        self.inner.upload(body)
    }

    fn download(&mut self, body: &[u8]) -> crate::Result<SyncResponse> {
        let response = self.inner.download(body)?;
        let connection = Connection::open(&self.collection)?;
        connection
            .execute("UPDATE col SET mod = ?1 WHERE id = 1", params![777])?;
        Ok(response)
    }

    fn media_begin(&mut self, body: &[u8]) -> crate::Result<SyncResponse> {
        self.inner.media_begin(body)
    }

    fn media_changes(&mut self, body: &[u8]) -> crate::Result<SyncResponse> {
        self.inner.media_changes(body)
    }

    fn media_upload(&mut self, body: &[u8]) -> crate::Result<SyncResponse> {
        self.inner.media_upload(body)
    }

    fn media_download(&mut self, body: &[u8]) -> crate::Result<SyncResponse> {
        self.inner.media_download(body)
    }

    fn set_endpoint(&mut self, endpoint: &str) -> crate::Result<()> {
        self.inner.set_endpoint(endpoint)
    }

    fn set_host_key(&mut self, key: &str) {
        self.inner.set_host_key(key);
    }

    fn retry_policy(&self) -> RetryPolicy {
        self.inner.retry_policy()
    }
}

#[test]
fn download_does_not_replace_a_collection_edited_while_it_runs() -> TestResult {
    let fixture = Fixture::new()?;
    let source = fixture.directory.path().join("source.anki2");
    make_collection(&source, (900, 100, 1))?;
    fixture.make_collection((100, 100, 1))?;
    let state = SyncState {
        host_key: fixture.key(),
        last_mod: Some(100),
        last_local_mod: Some(100),
        ..SyncState::default()
    };
    write_state(&fixture.state_path, &state)?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((900, 100, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&source)?)?);
    let mut client = fixture.client(EditingDownload {
        inner: transport,
        collection: fixture.collection.clone(),
    })?;

    let result = client.sync(None);
    assert!(
        matches!(result, Err(SyncError::Conflict(_))),
        "unexpected result: {result:?}"
    );
    let connection = Connection::open(&fixture.collection)?;
    let mod_time: i64 = connection.query_row(
        "SELECT mod FROM col WHERE id = 1",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(mod_time, 777, "the local edit must survive the download");
    Ok(())
}
