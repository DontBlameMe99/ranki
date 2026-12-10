//! The `AnkiWeb` media protocol: manifest changes, downloads, and uploads.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::collections::HashSet;
use std::fs;
use std::io::Result as IoResult;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path};
use tempfile::Builder;
use tempfile::NamedTempFile;
use zip::result::ZipError;
use zip::write::FileOptions;

use crate::error::{Result, SyncError};

/// `AnkiWeb` sends at most 25 files in one media ZIP.
pub const DOWNLOAD_BATCH: usize = 25;

/// `AnkiWeb` accepts at most 25 files or deletions in one upload ZIP.
pub const UPLOAD_BATCH: usize = 25;

/// `AnkiWeb` refuses a media file at or above 100 MiB.
pub const MAX_UPLOAD_FILE_BYTES: u64 = 100 * 1024 * 1024;

/// One upload stops looking for more files past this many bytes.
pub const UPLOAD_TARGET_BYTES: usize = 2_621_440;

#[derive(Serialize)]
pub struct BeginRequest {
    pub v: String,
}

#[derive(Deserialize)]
pub struct BeginReply {
    pub usn: i32,
}

#[derive(Serialize)]
pub struct ChangesRequest {
    #[serde(rename = "lastUsn")]
    pub last_usn: i32,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(from = "MediaChangeWire")]
pub struct MediaChange {
    pub fname: String,
    pub usn: i32,
    pub sha1: String,
}

#[derive(Deserialize)]
struct MediaChangeWire(String, i32, String);

impl From<MediaChangeWire> for MediaChange {
    fn from(value: MediaChangeWire) -> Self {
        let MediaChangeWire(fname, usn, sha1) = value;
        Self { fname, usn, sha1 }
    }
}

#[derive(Serialize)]
pub struct DownloadRequest {
    pub files: Vec<String>,
}

#[derive(Deserialize)]
struct JsonReply<T> {
    data: Option<T>,
    #[serde(default)]
    err: String,
}

impl<T: DeserializeOwned> JsonReply<T> {
    fn into_data(self) -> Result<T> {
        if !self.err.is_empty() {
            return Err(SyncError::ServerMessage(self.err));
        }
        self.data.ok_or_else(|| {
            SyncError::Decode("media response has no data".to_owned())
        })
    }
}

pub fn parse_begin(bytes: &[u8]) -> Result<i32> {
    let reply: JsonReply<BeginReply> = serde_json::from_slice(bytes)?;
    Ok(reply.into_data()?.usn)
}

pub fn parse_changes(bytes: &[u8]) -> Result<Vec<MediaChange>> {
    let reply: JsonReply<Vec<MediaChange>> = serde_json::from_slice(bytes)?;
    reply.into_data()
}

#[derive(Deserialize)]
struct UploadReplyWire(usize, i32);

/// What the server took from an upload ZIP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadReply {
    /// Entries the server stored, counted from the start of the ZIP.
    pub processed: usize,
    /// Server media USN after the upload.
    pub current_usn: i32,
}

pub fn parse_upload(bytes: &[u8]) -> Result<UploadReply> {
    let reply: JsonReply<UploadReplyWire> = serde_json::from_slice(bytes)?;
    let UploadReplyWire(processed, current_usn) = reply.into_data()?;
    Ok(UploadReply {
        processed,
        current_usn,
    })
}

/// One entry of an upload ZIP: file bytes, or `None` to delete the name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadEntry {
    pub name: String,
    pub data: Option<Vec<u8>>,
}

/// Builds the ZIP that `msync/uploadChanges` takes.
///
/// `_meta` lists every entry as `[filename, stored name or null]`, where a
/// null stored name means the entry is a deletion.
///
/// # Errors
///
/// Returns an error when the ZIP cannot be built.
pub fn zip_upload(entries: &[UploadEntry]) -> Result<Vec<u8>> {
    let options: FileOptions<'_, '_, ()> = FileOptions::default()
        .compression_method(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut meta = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let stored = match &entry.data {
            Some(data) => {
                let stored = index.to_string();
                zip.start_file(stored.as_str(), options)
                    .map_err(|error| zip_error(&error))?;
                zip.write_all(data)?;
                Some(stored)
            }
            None => None,
        };
        meta.push((entry.name.as_str(), stored));
    }
    let encoded = serde_json::to_vec(&meta)?;
    zip.start_file("_meta", options)
        .map_err(|error| zip_error(&error))?;
    zip.write_all(&encoded)?;
    Ok(zip
        .finish()
        .map_err(|error| zip_error(&error))?
        .into_inner())
}

fn zip_error(error: &ZipError) -> SyncError {
    SyncError::Decode(error.to_string())
}

/// Accepts a single plain filename, never a path or the media ZIP metadata.
pub fn safe_media_name(name: &str) -> Option<&str> {
    if name == "_meta" || name.is_empty() {
        return None;
    }
    let path = Path::new(name);
    let mut components = path.components();
    let single = matches!(components.next(), Some(Component::Normal(_)))
        && components.next().is_none();
    single.then_some(name)
}

pub fn sha1_hex(bytes: &[u8]) -> String {
    hex::encode(Sha1::digest(bytes))
}

/// SHA1 of a file's bytes, as `AnkiWeb` reports it.
pub fn sha1_file(path: &Path) -> IoResult<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(buffer.get(..read).unwrap_or_default());
    }
    Ok(hex::encode(hasher.finalize()))
}

/// A media file written from a download ZIP.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtractedFile {
    pub name: String,
    pub sha1: String,
}

fn meta_map(
    archive: &mut zip::ZipArchive<Cursor<&[u8]>>,
) -> Result<HashMap<String, String>> {
    let meta = archive
        .by_name("_meta")
        .map_err(|error| SyncError::Decode(error.to_string()))?;
    let mut bytes = Vec::new();
    meta.take(4 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err(SyncError::Decode(
            "media ZIP meta is too large".to_owned(),
        ));
    }
    Ok(serde_json::from_slice(&bytes)?)
}
/// Writes the files from an `AnkiWeb` media ZIP into the media directory.
///
/// # Errors
///
/// Returns an error when the ZIP cannot be read, names a file outside the
/// directory, or the write fails.
pub fn extract_files(
    media_dir: &Path,
    zip: &[u8],
    expected: &[(String, String)],
) -> Result<Vec<ExtractedFile>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip))
        .map_err(|error| SyncError::Decode(error.to_string()))?;
    let map = meta_map(&mut archive)?;
    if map.len() > DOWNLOAD_BATCH {
        return Err(SyncError::Decode(
            "media ZIP has too many files".to_owned(),
        ));
    }
    fs::create_dir_all(media_dir)?;

    // Files stage in tempfiles and persist only once the whole ZIP matches
    // the requested names and hashes. A short or wrong ZIP must leave
    // nothing behind for the next scan to adopt.
    let mut staged: Vec<(NamedTempFile, ExtractedFile)> = Vec::new();
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|error| SyncError::Decode(error.to_string()))?;
        let stored_name = entry
            .name()
            .map_err(|error| SyncError::Decode(error.to_string()))?
            .into_owned();
        if stored_name == "_meta" {
            continue;
        }
        let Some(real_name) = map.get(&stored_name) else {
            return Err(SyncError::Decode(
                "media ZIP has an unmapped file".to_owned(),
            ));
        };
        let Some(name) = safe_media_name(real_name) else {
            return Err(SyncError::Decode(
                "media ZIP has an unsafe filename".to_owned(),
            ));
        };
        if entry.size() > MAX_UPLOAD_FILE_BYTES {
            return Err(SyncError::Decode(
                "media ZIP file is too large".to_owned(),
            ));
        }
        let mut bytes = Vec::new();
        entry
            .take(MAX_UPLOAD_FILE_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.is_empty()
            || u64::try_from(bytes.len()).unwrap_or(u64::MAX)
                > MAX_UPLOAD_FILE_BYTES
        {
            return Err(SyncError::Decode(
                "media ZIP has an empty or oversized file".to_owned(),
            ));
        }
        let sha1 = sha1_hex(&bytes);
        let mut file = Builder::new()
            .prefix(".ranki-media-")
            .tempfile_in(media_dir)?;
        file.as_file_mut().write_all(&bytes)?;
        file.as_file().sync_all()?;
        staged.push((
            file,
            ExtractedFile {
                name: name.to_owned(),
                sha1,
            },
        ));
    }
    verify_staged(&staged, expected)?;
    let mut written = Vec::new();
    for (file, extracted) in staged {
        file.persist(media_dir.join(&extracted.name))
            .map_err(|error| SyncError::Io(error.to_string()))?;
        written.push(extracted);
    }
    Ok(written)
}

fn verify_staged(
    staged: &[(NamedTempFile, ExtractedFile)],
    expected: &[(String, String)],
) -> Result<()> {
    let expected_map: HashMap<&str, &str> = expected
        .iter()
        .map(|(name, sha1)| (name.as_str(), sha1.as_str()))
        .collect();
    let names: HashSet<&str> =
        staged.iter().map(|(_, file)| file.name.as_str()).collect();
    let matches = staged.len() == expected.len()
        && names.len() == staged.len()
        && staged.iter().all(|(_, file)| {
            expected_map
                .get(file.name.as_str())
                .is_some_and(|want| want.eq_ignore_ascii_case(&file.sha1))
        });
    if !matches {
        return Err(SyncError::Decode(
            "media ZIP does not match the requested files".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MockResponse, SyncResponse, wire};
    use proptest::prelude::*;
    use proptest::string::string_regex;
    use tempfile::TempDir;
    use zip::write::FileOptions;

    fn framed(value: &serde_json::Value) -> Vec<u8> {
        let response = MockResponse::ok_json(value).expect("frame response");
        wire::decode(&SyncResponse::from(response)).expect("decode response")
    }

    fn media_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::<u8>::new()));
        let options: FileOptions<'_, '_, ()> = FileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let mut map = HashMap::new();
        for (index, (name, bytes)) in entries.iter().enumerate() {
            let stored = index.to_string();
            map.insert(stored.clone(), (*name).to_owned());
            zip.start_file(stored, options).expect("start file");
            zip.write_all(bytes).expect("write file");
        }
        let meta = serde_json::to_vec(&map).expect("encode map");
        zip.start_file("_meta", options).expect("start meta");
        zip.write_all(&meta).expect("write meta");
        zip.finish().expect("finish zip").into_inner()
    }

    #[test]
    fn parses_media_json_wrappers() {
        let begin = framed(&serde_json::json!({
            "data": { "usn": 4, "sk": "host-key" }, "err": ""
        }));
        assert_eq!(parse_begin(&begin).expect("begin"), 4);

        let changes = framed(&serde_json::json!({
            "data": [["flag.png", 4, "abc"]],
            "err": ""
        }));
        assert_eq!(
            parse_changes(&changes).expect("changes"),
            [MediaChange {
                fname: "flag.png".to_owned(),
                usn: 4,
                sha1: "abc".to_owned(),
            }]
        );

        let error = framed(&serde_json::json!({ "err": "server said no" }));
        assert_eq!(
            parse_begin(&error).unwrap_err(),
            SyncError::ServerMessage("server said no".to_owned())
        );
    }

    #[test]
    fn rejects_media_paths_outside_the_directory() {
        assert_eq!(safe_media_name("flag.png"), Some("flag.png"));
        assert_eq!(safe_media_name("../flag.png"), None);
        assert_eq!(safe_media_name("flags/flag.png"), None);
        assert_eq!(safe_media_name("_meta"), None);
    }

    // 90d33f38: the server names every media file, so the guard must hold
    // for any string it sends, not only the shapes in the test above.
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn accepted_names_are_always_one_plain_filename(
            name in string_regex("[A-Za-z0-9._/\\\\ \\-]{0,24}").unwrap()
        ) {
            if let Some(accepted) = safe_media_name(&name) {
                prop_assert_eq!(accepted, name.as_str());
                prop_assert!(!name.is_empty());
                prop_assert_ne!(name.as_str(), "_meta");
                let mut components = Path::new(&name).components();
                prop_assert!(matches!(components.next(), Some(Component::Normal(_))));
                prop_assert!(components.next().is_none());
            }
        }

        #[test]
        fn plain_filenames_and_dotfiles_are_accepted(
            token in string_regex("[A-Za-z0-9][A-Za-z0-9._-]{0,15}").unwrap(),
            tail in string_regex("[A-Za-z0-9]{1,8}").unwrap(),
        ) {
            prop_assume!(token != "_meta");
            prop_assert_eq!(safe_media_name(&token), Some(token.as_str()));
            let dotfile = format!(".{tail}");
            prop_assert_eq!(safe_media_name(&dotfile), Some(dotfile.as_str()));
        }

        #[test]
        fn path_shaped_names_are_refused(
            token in string_regex("[A-Za-z0-9][A-Za-z0-9._-]{0,15}").unwrap(),
            shape in 0u32..8,
        ) {
            let name = match shape {
                0 => format!("../{token}"),
                1 => format!("/{token}"),
                2 => format!("{token}/{token}"),
                3 => format!("./{token}"),
                4 => String::new(),
                5 => String::from("."),
                6 => String::from(".."),
                _ => String::from("_meta"),
            };
            prop_assert_eq!(safe_media_name(&name), None, "{}", name);
        }
    }

    #[test]
    fn extracts_named_files_from_a_media_zip() {
        let dir = TempDir::new().expect("tempdir");
        let zip = media_zip(&[("flag.png", b"image bytes")]);
        assert_eq!(
            extract_files(
                dir.path(),
                &zip,
                &[("flag.png".to_owned(), sha1_hex(b"image bytes"),)],
            )
            .expect("extract"),
            [ExtractedFile {
                name: "flag.png".to_owned(),
                sha1: sha1_hex(b"image bytes"),
            }]
        );
        assert_eq!(
            fs::read(dir.path().join("flag.png")).expect("read file"),
            b"image bytes"
        );
    }

    #[test]
    fn upload_zip_lists_files_and_deletions() {
        let entries = [
            UploadEntry {
                name: "added.png".to_owned(),
                data: Some(b"pixels".to_vec()),
            },
            UploadEntry {
                name: "gone.png".to_owned(),
                data: None,
            },
        ];
        let zip = zip_upload(&entries).expect("zip");
        let mut archive = zip::ZipArchive::new(Cursor::new(zip)).expect("open");
        let mut meta = Vec::new();
        archive
            .by_name("_meta")
            .expect("meta")
            .read_to_end(&mut meta)
            .expect("read meta");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&meta).expect("json"),
            serde_json::json!([["added.png", "0"], ["gone.png", null]])
        );
        let mut stored = Vec::new();
        archive
            .by_name("0")
            .expect("stored file")
            .read_to_end(&mut stored)
            .expect("read stored");
        assert_eq!(stored, b"pixels");
        assert_eq!(archive.len(), 2);
    }

    #[test]
    fn rejects_unsafe_names_inside_a_media_zip() {
        let dir = TempDir::new().expect("tempdir");
        let zip = media_zip(&[("../flag.png", b"image bytes")]);
        assert!(extract_files(dir.path(), &zip, &[]).is_err());
        assert!(!dir.path().join("flag.png").exists());
    }
}
