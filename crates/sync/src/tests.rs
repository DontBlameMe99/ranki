use crate::media::sha1_hex;
use crate::transport::ORIGINAL_SIZE_HEADER;
use crate::{
    Credentials, MockResponse, MockTransport, RetryPolicy, SyncClient,
    SyncError, SyncMethod, SyncOutcome, SyncPaths, SyncResponse, SyncState,
    SyncTransport, wire,
};
use http::HeaderMap;
use http::HeaderName;
use http::HeaderValue;
use ranki_model::Store;
use ranki_storage::Collection as AnkiCollection;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tempfile::TempDir;
use zip::result::ZipError;
use zip::write::FileOptions;

type TestResult<T = ()> = crate::Result<T>;

type CollectionValues = (i64, i64, u32);
type MetaValues = (i64, i64, bool, i64);

fn fixture_login(directory: &TempDir) -> String {
    directory
        .path()
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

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
            SyncPaths::new(&self.collection, &self.media, &self.state_path),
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

fn mark_synced(path: &Path) -> TestResult {
    let connection = Connection::open(path)?;
    connection.execute("UPDATE notes SET usn = 1 WHERE usn = -1", [])?;
    connection.execute("UPDATE cards SET usn = 1 WHERE usn = -1", [])?;
    connection.execute("UPDATE revlog SET usn = 1 WHERE usn = -1", [])?;
    connection.execute("UPDATE graves SET usn = 1", [])?;
    Ok(())
}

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

#[derive(Default)]
struct FakeMediaServer {
    files: BTreeMap<String, Vec<u8>>,
    changes: Vec<(String, i32, String)>,
    usn: i32,
}

type SharedMediaServer = Arc<Mutex<FakeMediaServer>>;

#[derive(Clone, Default)]
struct FakeMediaTransport {
    server: SharedMediaServer,
}

fn media_zip_multi(files: &[(String, Vec<u8>)]) -> TestResult<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options: FileOptions<'_, '_, ()> = FileOptions::default()
        .compression_method(zip::CompressionMethod::Stored);
    let mut map = HashMap::new();
    for (index, (name, bytes)) in files.iter().enumerate() {
        let stored = index.to_string();
        map.insert(stored.clone(), name.clone());
        zip.start_file(stored, options).expect("start file");
        zip.write_all(bytes)?;
    }
    let meta = serde_json::to_vec(&map)?;
    zip.start_file("_meta", options).expect("start meta");
    zip.write_all(&meta)?;
    Ok(zip.finish().expect("finish zip").into_inner())
}

fn zip_decode_error(error: &ZipError) -> SyncError {
    SyncError::Decode(error.to_string())
}

fn download_names(decoded: &[u8]) -> TestResult<Vec<String>> {
    let request: serde_json::Value = serde_json::from_slice(decoded)?;
    Ok(request
        .get("files")
        .and_then(serde_json::Value::as_array)
        .map_or_else(Vec::new, |files| {
            files
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect()
        }))
}

impl FakeMediaTransport {
    fn begin(&self) -> crate::Result<SyncResponse> {
        let server = self.server.lock().expect("server lock");
        MockResponse::ok_json(&json!({
            "data": { "usn": server.usn, "sk": "host-key" },
            "err": ""
        }))
    }

    fn changes(&self, decoded: &[u8]) -> TestResult<SyncResponse> {
        let last_usn = body_last_usn(decoded)?;
        let server = self.server.lock().expect("server lock");
        let data: Vec<_> = server
            .changes
            .iter()
            .filter(|(_, usn, _)| *usn > last_usn)
            .map(|(name, usn, sha1)| json!([name, usn, sha1]))
            .collect();
        MockResponse::ok_json(&json!({ "data": data, "err": "" }))
    }

    #[expect(
        clippy::excessive_nesting,
        reason = "the fake server gathers a truncated batch in one loop"
    )]
    fn download(&self, decoded: &[u8]) -> TestResult<SyncResponse> {
        let names = download_names(decoded)?;
        let server = self.server.lock().expect("server lock");
        let mut chosen = Vec::new();
        let mut total = 0_usize;
        for name in &names {
            let data = server
                .files
                .get(name)
                .expect("requested file exists on the server")
                .clone();
            total = total.saturating_add(data.len());
            chosen.push((name.clone(), data));
            if total > 2_621_440 {
                break;
            }
        }
        MockResponse::ok_bytes(media_zip_multi(&chosen)?)
    }

    #[expect(
        clippy::excessive_nesting,
        reason = "the fake server applies each uploaded entry in one loop"
    )]
    fn upload(&self, decoded: &[u8]) -> TestResult<SyncResponse> {
        let mut archive = zip::ZipArchive::new(Cursor::new(decoded))
            .map_err(|error| SyncError::Decode(error.to_string()))?;
        let mut meta_bytes = Vec::new();
        archive
            .by_name("_meta")
            .map_err(|error| SyncError::Decode(error.to_string()))?
            .read_to_end(&mut meta_bytes)?;
        let listed: Vec<(String, Option<String>)> =
            serde_json::from_slice(&meta_bytes)?;
        let count = listed.len();
        let mut server = self.server.lock().expect("server lock");
        for (name, zip_name) in listed {
            server.usn = server.usn.saturating_add(1);
            let usn = server.usn;
            let Some(stored_name) = zip_name else {
                server.files.remove(&name);
                server.changes.push((name, usn, String::new()));
                continue;
            };
            let mut data = Vec::new();
            archive
                .by_name(&stored_name)
                .map_err(|error| zip_decode_error(&error))?
                .read_to_end(&mut data)?;
            let sha1 = sha1_hex(&data);
            server.files.insert(name.clone(), data);
            server.changes.push((name, usn, sha1));
        }
        let current_usn = server.usn;
        MockResponse::ok_json(&json!({
            "data": [count, current_usn],
            "err": ""
        }))
    }
}

impl SyncTransport for FakeMediaTransport {
    fn call(
        &mut self,
        method: SyncMethod,
        body: &[u8],
    ) -> crate::Result<SyncResponse> {
        let framed = SyncResponse {
            body: body.to_vec(),
            ..SyncResponse::default()
        };
        let decoded = wire::decode(&framed)?;
        match method {
            SyncMethod::MediaBegin => self.begin(),
            SyncMethod::MediaChanges => self.changes(&decoded),
            SyncMethod::MediaDownload => self.download(&decoded),
            SyncMethod::MediaUpload => self.upload(&decoded),
            SyncMethod::HostKey
            | SyncMethod::Meta
            | SyncMethod::Upload
            | SyncMethod::Download => {
                Err(SyncError::Network("unexpected method".to_owned()))
            }
        }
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
fn a_failed_confirm_read_does_not_adopt_the_server_stamp() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.make_collection((100, 100, 2))?;
    let seeded_key = fixture.key();
    write_state(&fixture.state_path, &seeded_state(&seeded_key))?;
    // No fourth response is queued, so the confirm read in
    // `adopt_server_stamps` fails. Adoption must be refused: the stamp
    // could belong to a competing upload at the same USN.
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

    assert_eq!(client.state().last_mod, None);
    assert_eq!(client.state().last_usn, 8);
    Ok(())
}

#[test]
fn an_unconfirmed_first_upload_reconciles_on_the_next_sync() -> TestResult {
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
    assert_eq!(client.state().last_mod, None);
    drop(client);

    // The next healthy sync finds the local copy unmoved since that
    // upload and both sides at the uploaded USN, so it merges instead
    // of asking for a manual choice, and adopts the confirmed stamp.
    let connection = Connection::open(&fixture.collection)?;
    let scm: i64 = connection.query_row(
        "SELECT scm FROM col WHERE id = 1",
        [],
        |row| row.get(0),
    )?;
    drop(connection);
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_upload((400, scm, false, now_secs()?))?,
        )
        .with_response(
            SyncMethod::Download,
            download_ok(fs::read(&fixture.collection)?)?,
        )
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_stamps((500, scm, false, now_secs()?), 0, 9)?,
        )
        .with_response(
            SyncMethod::Meta,
            meta_stamps((500, scm, false, now_secs()?), 0, 9)?,
        );
    let mut client = fixture.client(transport)?;

    assert_eq!(client.sync(None)?, SyncOutcome::Merged);
    assert_eq!(client.state().last_mod, Some(500));
    Ok(())
}

#[test]

fn sync_refuses_conflict_without_writing() -> TestResult {
    let fixture = Fixture::new()?;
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
    {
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
        make_collection(&remote, (500, 999, 1))?;
        let transport = MockTransport::new()
            .with_response(
                SyncMethod::Meta,
                meta_response((500, 100, false, now_secs()?))?,
            )
            .with_response(
                SyncMethod::Download,
                download_ok(fs::read(&remote)?)?,
            );
        let mut client = fixture.client(transport)?;
        assert!(matches!(client.sync(None)?, SyncOutcome::RetryLater { .. }));
        assert_eq!(
            note_fields(&fixture.collection, 0)?.as_deref(),
            Some("local")
        );
        assert_eq!(client.transport().request_count(), 2);
    }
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
    {
        let fixture = Fixture::new()?;
        fixture.make_collection((200, 100, 1))?;
        fixture.seed(&seeded_state(&fixture.key()))?;
        let transport = MockTransport::new()
            .with_response(
                SyncMethod::Meta,
                meta_response((0, 50, true, now_secs()?))?,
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
        assert_eq!(client.sync(None)?, SyncOutcome::Uploaded);
    }
    {
        let fixture = Fixture::new()?;
        fixture.make_collection((200, 100, 1))?;
        fixture.seed(&seeded_state(&fixture.key()))?;
        let transport = MockTransport::new().with_response(
            SyncMethod::Meta,
            meta_stamps((200, 100, false, now_secs()? + 100_000), 0, 0)?,
        );
        let mut client = fixture.client(transport)?;
        assert_eq!(client.sync(None)?, SyncOutcome::NoChanges);
        assert_eq!(client.state().last_mod, Some(200));
        assert_eq!(client.state().last_scm, Some(100));
    }
    Ok(())
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "both-changed merge plus the local-structure base scenario"
)]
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
    {
        let fixture = Fixture::new()?;
        fixture.make_collection((200, 300, 1))?;
        mark_synced(&fixture.collection)?;
        write_note(&fixture.collection, (0, 300, -1), "local")?;
        write_state(
            &fixture.state_path,
            &SyncState {
                host_key: fixture.key(),
                last_mod: Some(100),
                last_local_mod: Some(100),
                last_usn: 4,
                last_scm: Some(100),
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
            .with_response(
                SyncMethod::Download,
                download_ok(fs::read(&remote)?)?,
            )
            .with_response(SyncMethod::Upload, upload_ok()?)
            .with_response(
                SyncMethod::Meta,
                meta_upload((600, 300, false, now_secs()?))?,
            )
            .with_response(
                SyncMethod::Meta,
                meta_upload((600, 300, false, now_secs()?))?,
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
        assert_eq!(
            column_i64(
                &fixture.collection,
                "SELECT scm FROM col WHERE id = 1"
            )?,
            300
        );
        assert_eq!(client.state().last_scm, Some(300));
    }
    Ok(())
}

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

#[test]
fn replayed_note_text_maps_onto_the_base_field_layout() -> TestResult {
    let fixture = Fixture::new()?;
    let set_models =
        |path: &Path, models: serde_json::Value| -> TestResult<()> {
            let connection = Connection::open(path)?;
            connection.execute(
                "UPDATE col SET models = ?1 WHERE id = 1",
                params![models.to_string()],
            )?;
            Ok(())
        };
    fixture.make_collection((200, 100, 1))?;
    set_models(
        &fixture.collection,
        json!({"1": {"flds": [{"name": "Front"}, {"name": "Back"}]}}),
    )?;
    mark_synced(&fixture.collection)?;
    write_note(&fixture.collection, (0, 300, -1), "F\u{1f}B")?;
    write_state(
        &fixture.state_path,
        &SyncState {
            host_key: fixture.key(),
            last_mod: Some(100),
            last_local_mod: Some(100),
            last_usn: 4,
            last_scm: Some(100),
            ..SyncState::default()
        },
    )?;
    let remote = fixture.directory.path().join("remote.anki2");
    make_collection(&remote, (500, 300, 1))?;
    set_models(
        &remote,
        json!({"1": {"flds": [{"name": "Back"}, {"name": "Example"}]}}),
    )?;
    mark_synced(&remote)?;
    write_note(&remote, (0, 100, 1), "base")?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((500, 300, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&remote)?)?)
        .with_response(SyncMethod::Upload, upload_ok()?)
        .with_response(
            SyncMethod::Meta,
            meta_upload((600, 300, false, now_secs()?))?,
        )
        .with_response(
            SyncMethod::Meta,
            meta_upload((600, 300, false, now_secs()?))?,
        );
    let mut client = fixture.client(transport)?;
    assert_eq!(client.sync(None)?, SyncOutcome::Merged);
    assert_eq!(
        note_fields(&fixture.collection, 0)?.as_deref(),
        Some("B\u{1f}")
    );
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
    {
        let fixture = Fixture::new()?;
        let source = fixture.directory.path().join("source.anki2");
        make_collection(&source, (900, 200, 1))?;
        fixture.make_collection((100, 100, 0))?;
        fs::create_dir_all(&fixture.media)?;
        fs::write(fixture.media.join("image.png"), b"image")?;
        fixture.seed_default()?;
        let transport = MockTransport::new()
            .with_response(
                SyncMethod::Download,
                download_ok(fs::read(&source)?)?,
            )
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
        let (mod_time, scm, last_sync): (i64, i64, i64) = connection
            .query_row(
                "SELECT mod, scm, ls FROM col WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
        let cards: i64 =
            connection.query_row("SELECT count(*) FROM cards", [], |row| {
                row.get(0)
            })?;
        drop(connection);
        assert_eq!(mod_time, 900);
        assert_eq!(scm, 200);
        assert_eq!(last_sync, mod_time);
        assert_eq!(cards, 1);
        assert_eq!(fs::read(fixture.media.join("image.png"))?, b"image");
        assert!(fixture.collection.with_extension("ranki-sync.bak").exists());
        assert_eq!(client.transport().request_count(), 2);
        let requests = client.transport().requests();
        assert_eq!(requests[0].method, SyncMethod::Meta);
        assert_eq!(requests[1].method, SyncMethod::Download);
        assert_eq!(client.state().last_mod, Some(900));
        assert_eq!(client.state().last_local_mod, Some(900));
        assert_eq!(client.sync(None)?, SyncOutcome::NoChanges);
    }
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
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            meta_response((100, 100, false, now_secs()?))?,
        )
        .with_response(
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
fn full_download_follows_the_meta_redirect_before_downloading() -> TestResult {
    let fixture = Fixture::new()?;
    let source = fixture.directory.path().join("source.anki2");
    make_collection(&source, (900, 200, 1))?;
    fixture.make_collection((100, 100, 0))?;
    fixture.seed_default()?;
    let transport = MockTransport::new()
        .with_response(
            SyncMethod::Meta,
            MockResponse::raw(
                308,
                Vec::new(),
                headers(&[("location", "https://sync7.ankiweb.net/")])?,
            ),
        )
        .with_response(
            SyncMethod::Meta,
            meta_response((900, 200, false, now_secs()?))?,
        )
        .with_response(SyncMethod::Download, download_ok(fs::read(&source)?)?);
    let mut client = fixture.client(transport)?;

    client.full_download()?;

    let requests = client.transport().requests();
    assert_eq!(requests[0].method, SyncMethod::Meta);
    assert_eq!(requests[0].endpoint, "https://sync.ankiweb.net/");
    assert_eq!(requests[1].endpoint, "https://sync7.ankiweb.net/");
    assert_eq!(requests[2].method, SyncMethod::Download);
    assert_eq!(requests[2].endpoint, "https://sync7.ankiweb.net/");
    assert_eq!(client.state().endpoint, "https://sync7.ankiweb.net/");
    Ok(())
}

struct EditingDownload {
    inner: MockTransport,
    collection: PathBuf,
}

impl SyncTransport for EditingDownload {
    fn call(
        &mut self,
        method: SyncMethod,
        body: &[u8],
    ) -> crate::Result<SyncResponse> {
        let response = self.inner.call(method, body)?;
        if method == SyncMethod::Download {
            let connection = Connection::open(&self.collection)?;
            connection.execute(
                "UPDATE col SET mod = ?1 WHERE id = 1",
                params![777],
            )?;
        }
        Ok(response)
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
fn media_sync_between_two_devices_with_large_files() -> TestResult {
    let server: SharedMediaServer =
        Arc::new(Mutex::new(FakeMediaServer::default()));

    let first = Fixture::new()?;
    first.make_collection((100, 100, 1))?;
    fs::create_dir_all(&first.media)?;
    let mut expected = BTreeMap::new();
    for index in 0..30_u8 {
        let name = format!("img{index:02}.png");
        let bytes = vec![index.wrapping_add(1); 400_000];
        fs::write(first.media.join(&name), &bytes)?;
        expected.insert(name, bytes);
    }
    first.seed_default()?;
    let mut first_client = first.client(FakeMediaTransport {
        server: Arc::clone(&server),
    })?;
    first_client.sync_media()?;

    let second = Fixture::new()?;
    second.make_collection((100, 100, 1))?;
    second.seed_default()?;
    let mut second_client = second.client(FakeMediaTransport {
        server: Arc::clone(&server),
    })?;
    second_client.sync_media()?;
    for (name, bytes) in &expected {
        assert_eq!(&fs::read(second.media.join(name))?, bytes, "{name}");
    }

    fs::write(second.media.join("new.png"), b"from the second device")?;
    second_client.sync_media()?;
    first_client.sync_media()?;
    assert_eq!(
        fs::read(first.media.join("new.png"))?,
        b"from the second device"
    );
    Ok(())
}
