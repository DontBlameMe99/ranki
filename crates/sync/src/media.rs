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

/// Files one download batch asked for, as a name and its expected hash.
pub type ExpectedFiles = Vec<(String, String)>;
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
#[must_use]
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
/// The server stops adding files once a download ZIP passes about 2.5 MiB,
/// so the ZIP often holds only the first part of `expected`. The files it
/// did carry are written and the rest is returned for the caller to ask
/// for again. Every file in the ZIP must still match a requested name
/// and hash, and a ZIP with none of the requested files is an error.
///
/// # Errors
///
/// Returns an error when the ZIP cannot be read, names a file outside the
/// directory, carries a file that was not requested or has the wrong
/// bytes, or the write fails.
pub fn extract_files(
    media_dir: &Path,
    zip: &[u8],
    expected: &[(String, String)],
) -> Result<(Vec<ExtractedFile>, ExpectedFiles)> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip))
        .map_err(|error| SyncError::Decode(error.to_string()))?;
    let map = meta_map(&mut archive)?;
    if map.len() > DOWNLOAD_BATCH {
        return Err(SyncError::Decode(
            "media ZIP has too many files".to_owned(),
        ));
    }
    fs::create_dir_all(media_dir)?;

    // Files stage in tempfiles and persist only once the ZIP is checked
    // against the requested names and hashes. A wrong ZIP must leave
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
    let remaining = remaining_after_staged(&staged, expected)?;
    let mut written = Vec::new();
    for (file, extracted) in staged {
        file.persist(media_dir.join(&extracted.name))
            .map_err(|error| SyncError::Io(error.to_string()))?;
        written.push(extracted);
    }
    Ok((written, remaining))
}

/// The requested files a validated ZIP did not carry, in request order.
fn remaining_after_staged(
    staged: &[(NamedTempFile, ExtractedFile)],
    expected: &[(String, String)],
) -> Result<ExpectedFiles> {
    let expected_map: HashMap<&str, &str> = expected
        .iter()
        .map(|(name, sha1)| (name.as_str(), sha1.as_str()))
        .collect();
    let names: HashSet<&str> =
        staged.iter().map(|(_, file)| file.name.as_str()).collect();
    let matches = names.len() == staged.len()
        && !staged.is_empty()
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
    Ok(expected
        .iter()
        .filter(|(name, _)| !names.contains(name.as_str()))
        .cloned()
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_media_paths_outside_the_directory() {
        assert_eq!(safe_media_name("flag.png"), Some("flag.png"));
        assert_eq!(safe_media_name("../flag.png"), None);
        assert_eq!(safe_media_name("flags/flag.png"), None);
        assert_eq!(safe_media_name("_meta"), None);
    }

    // 90d33f38: the server names every media file, so the guard must hold
    // for any string it sends, not only the shapes in the test above.
}
