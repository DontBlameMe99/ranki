use crate::media_db::MediaDb;
use crate::media_db::db_path as media_db_path;
use crate::{
    Credentials, MockResponse, MockTransport, ORIGINAL_SIZE_HEADER,
    RecordedRequest, RetryPolicy, SyncClient, SyncError, SyncMethod,
    SyncOutcome, SyncResponse, SyncState, SyncTransport, wire,
};
use http::HeaderMap;
use http::HeaderName;
use http::HeaderValue;
use ranki_model::Store;
use ranki_storage::Collection as AnkiCollection;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tempfile::TempDir;
use zip::write::FileOptions;

type TestResult<T = ()> = crate::Result<T>;

/// One upload ZIP's entries: a name and the bytes sent for it, or `None` for a
/// deletion.
type UploadedEntries = Vec<(String, Option<Vec<u8>>)>;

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
        )
        .with_response(
            SyncMethod::Meta,
            meta_upload((400, 100, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    client.full_upload()?;

    let requests = client.transport().requests();
    assert_eq!(requests.len(), 4);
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
        )
        .with_response(
            SyncMethod::Meta,
            meta_upload((250, 500, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;

    let outcome = client.sync(None)?;

    assert_eq!(outcome, SyncOutcome::Uploaded);
    let requests = client.transport().requests();
    assert_eq!(requests.len(), 4);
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
        )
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
            SyncMethod::Meta,
            SyncMethod::Meta
        ]
    );
    let sent = requests
        .get(2)
        .ok_or_else(|| SyncError::State("missing upload".to_owned()))?;
    assert_eq!(decode_request(sent)?, fs::read(&fixture.collection)?);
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

/// Two devices that read the same server USN both upload as the next one, so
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

#[cfg(unix)]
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

#[test]
fn media_rows_record_mtime_in_seconds() -> TestResult<()> {
    let directory = TempDir::new()?;
    let media = directory.path().join("collection.media");
    fs::create_dir_all(&media)?;
    fs::write(media.join("pic.png"), b"image")?;
    let db = MediaDb::open(&media_db_path(&media))?;
    db.scan(&media)?;
    let entry = db.entry("pic.png")?.expect("recorded");
    assert!(
        (1_600_000_000..2_000_000_000).contains(&entry.mtime),
        "mtime {} must be seconds since the epoch, as Anki records it",
        entry.mtime
    );
    Ok(())
}
