//! The local record of what `AnkiWeb` has.
//!
//! The rows live beside the media folder in Anki's `collection.media.db2`
//! format: one row per file with the checksum it had when it last matched the
//! server, its modification time, and whether it is still waiting to be
//! uploaded. Keeping the file in Anki's format means a collection moved
//! between Anki and Ranki keeps its history, and that a package import, which
//! already records the media it wrote, marks those files for upload.
//!
//! A row whose checksum is `NULL` is a file `AnkiWeb` still has and this copy
//! no longer does, so the deletion is uploaded with the next batch.
//!
//! `mtime` is recorded in milliseconds, while the rows Anki's change tracker
//! writes are in seconds, so a folder that moves between the two clients is
//! hashed once more than it has to be. The checksums and the pending marks
//! survive, so nothing is uploaded again.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{Error, ErrorKind, Result as IoResult};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rusqlite::{Connection, OptionalExtension, params};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::is_nfc;

use crate::error::Result;
use crate::media;

/// One media file as the database has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaFile {
    /// Name inside the media folder.
    pub name: String,
    /// Checksum of the bytes `AnkiWeb` has, or `None` for a pending deletion.
    pub sha1: Option<String>,
    /// Modification time in milliseconds since the epoch, zero when deleted.
    pub mtime: i64,
    /// Whether the row still has to reach `AnkiWeb`.
    pub pending: bool,
}

/// Anki's media database, kept beside the media folder.
///
/// The file is `collection.media.db2`, so a copy that moves between Anki and
/// Ranki shares one history instead of uploading everything again.
pub struct MediaDb {
    connection: Connection,
}

/// Path of the database Anki keeps for a media folder.
pub fn db_path(media_dir: &Path) -> PathBuf {
    let name = media_dir.file_name().map_or_else(
        || OsString::from("collection.media"),
        OsStr::to_os_string,
    );
    let mut db_name = name;
    db_name.push(".db2");
    match media_dir.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(db_name),
        _ => PathBuf::from(db_name),
    }
}

impl MediaDb {
    /// Opens the database, creating it when it is missing.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be opened or the schema cannot be
    /// created.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            fs::create_dir_all(parent)?;
        }
        let connection = Connection::open(path)?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS media (
                fname TEXT NOT NULL PRIMARY KEY,
                csum TEXT,
                mtime INTEGER NOT NULL,
                dirty INTEGER NOT NULL
            ) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS idx_media_dirty ON media (dirty) WHERE dirty = 1;
            CREATE TABLE IF NOT EXISTS meta (dirMod INTEGER, lastUsn INTEGER);
            INSERT INTO meta SELECT 0, 0 WHERE NOT EXISTS (SELECT 1 FROM meta);",
        )?;
        Ok(Self { connection })
    }

    /// Whether the folder has never been compared with its files.
    ///
    /// `Anki` records the folder's modification time after a scan, so a zero
    /// means this copy has no history to compare against and every file has to
    /// be matched against `AnkiWeb`'s manifest once.
    ///
    /// # Errors
    ///
    /// Returns an error when the metadata row cannot be read.
    pub fn untracked(&self) -> Result<bool> {
        let dirmod: Option<i64> = self
            .connection
            .query_row("SELECT dirMod FROM meta LIMIT 1", [], |row| row.get(0))
            .optional()?;
        Ok(dirmod.unwrap_or_default() == 0)
    }

    /// Records files added, changed, and removed since the last scan.
    ///
    /// Files whose modification time did not move are skipped, so a folder of
    /// unchanged files costs one `stat` each. A file whose time moved is hashed
    /// and only marked for upload when the bytes really differ.
    ///
    /// # Errors
    ///
    /// Returns an error when the folder or the database cannot be read.
    #[expect(
        clippy::excessive_nesting,
        reason = "each entry settles its own change before it is recorded"
    )]
    pub fn scan(&self, media_dir: &Path) -> Result<()> {
        let Ok(dirmod) = folder_mtime(media_dir) else {
            return Ok(());
        };
        // An unchanged folder costs one `stat` for the folder rather than one
        // per file. Anki skips the same way, so a file overwritten in place,
        // which leaves the folder's time alone, waits for the next change that
        // does move it.
        if self.folder_stamp()? == dirmod {
            return Ok(());
        }
        let mut known = self.all_files()?;
        let mut changed = Vec::new();
        for dir_entry in fs::read_dir(media_dir)? {
            let entry = dir_entry?;
            let Some(raw) = entry.file_name().to_str().map(str::to_owned)
            else {
                continue;
            };
            if !syncable_name(&raw) {
                continue;
            }
            let Some(name) = media_key(&raw) else {
                // A name the server cannot carry keeps its row as it is. A row
                // left behind would read as a file gone from disk, and that
                // deletion would go to AnkiWeb.
                known.remove(&raw.nfc().collect::<String>());
                continue;
            };
            let Some(file) = describe(&entry, name) else {
                continue;
            };
            let stored = known.remove(&file.name);
            let unchanged =
                stored.as_ref().is_some_and(|old| old.mtime == file.mtime);
            if unchanged {
                continue;
            }
            let Ok(sha1) = media::sha1_file(&entry.path()) else {
                continue;
            };
            let pending = stored.as_ref().is_none_or(|old| {
                old.sha1.as_deref() != Some(sha1.as_str()) || old.pending
            });
            changed.push(MediaFile {
                name: file.name,
                sha1: Some(sha1),
                mtime: file.mtime,
                pending,
            });
        }
        for (name, stored) in known {
            if stored.sha1.is_none() {
                continue;
            }
            changed.push(MediaFile {
                name,
                sha1: None,
                mtime: 0,
                pending: true,
            });
        }
        self.write(&changed, dirmod)
    }

    /// One row, if the database has it.
    ///
    /// # Errors
    ///
    /// Returns an error when the row cannot be read.
    pub fn entry(&self, name: &str) -> Result<Option<MediaFile>> {
        Ok(self
            .connection
            .query_row(
                "SELECT fname, csum, mtime, dirty FROM media WHERE fname = ?1",
                params![name],
                |row| {
                    Ok(MediaFile {
                        name: row.get(0)?,
                        sha1: row.get(1)?,
                        mtime: row.get(2)?,
                        pending: row.get::<_, i64>(3)? != 0,
                    })
                },
            )
            .optional()?)
    }

    /// The rows waiting to reach `AnkiWeb`, oldest first.
    ///
    /// # Errors
    ///
    /// Returns an error when the rows cannot be read.
    pub fn pending(&self, limit: usize) -> Result<Vec<MediaFile>> {
        let max_rows = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut statement = self.connection.prepare(
            "SELECT fname, csum, mtime, dirty FROM media WHERE dirty = 1 \
             ORDER BY fname LIMIT ?1",
        )?;
        let rows = statement.query_map(params![max_rows], |row| {
            Ok(MediaFile {
                name: row.get(0)?,
                sha1: row.get(1)?,
                mtime: row.get(2)?,
                pending: row.get::<_, i64>(3)? != 0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Whether any row still waits for `AnkiWeb`.
    ///
    /// # Errors
    ///
    /// Returns an error when the rows cannot be read.
    pub fn has_pending(&self) -> Result<bool> {
        let pending: Option<i64> = self
            .connection
            .query_row(
                "SELECT 1 FROM media WHERE dirty = 1 LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(pending.is_some())
    }

    /// Marks rows the server now has.
    ///
    /// # Errors
    ///
    /// Returns an error when the rows cannot be written.
    pub fn mark_clean(&self, names: &[String]) -> Result<()> {
        self.transaction(|connection| mark_clean_rows(connection, names))
    }

    /// Records files taken from a download ZIP as the server's copies.
    ///
    /// # Errors
    ///
    /// Returns an error when a file cannot be inspected or the rows cannot be
    /// written.
    pub fn record_downloaded(
        &self,
        media_dir: &Path,
        files: &[media::ExtractedFile],
    ) -> Result<()> {
        let mut rows = Vec::with_capacity(files.len());
        for file in files {
            let mtime = file_mtime(&media_dir.join(&file.name));
            rows.push(MediaFile {
                name: file.name.clone(),
                sha1: Some(file.sha1.clone()),
                mtime,
                pending: false,
            });
        }
        self.insert(&rows)
    }

    /// Drops rows, for names that no longer exist on either side.
    ///
    /// # Errors
    ///
    /// Returns an error when the rows cannot be written.
    pub fn forget(&self, names: &[String]) -> Result<()> {
        self.transaction(|connection| forget_rows(connection, names))
    }

    /// Drops every row, so the next sync refetches the whole manifest.
    ///
    /// # Errors
    ///
    /// Returns an error when the rows cannot be written.
    pub fn clear(&self) -> Result<()> {
        self.connection.execute_batch(
            "DELETE FROM media; UPDATE meta SET dirMod = 0, lastUsn = 0",
        )?;
        Ok(())
    }

    /// Writes one row as it stands, for tests that need a row a scan cannot
    /// produce.
    #[cfg(test)]
    pub fn record_row(&self, file: &MediaFile) -> Result<()> {
        use std::slice;
        self.insert(slice::from_ref(file))
    }

    /// Records the server media USN Anki keeps in this file.
    ///
    /// # Errors
    ///
    /// Returns an error when the row cannot be written.
    pub fn set_usn(&self, usn: i32) -> Result<()> {
        self.connection
            .execute("UPDATE meta SET lastUsn = ?1", params![usn])?;
        Ok(())
    }

    fn folder_stamp(&self) -> Result<i64> {
        let dirmod: Option<i64> = self
            .connection
            .query_row("SELECT dirMod FROM meta LIMIT 1", [], |row| row.get(0))
            .optional()?;
        Ok(dirmod.unwrap_or_default())
    }

    fn all_files(&self) -> Result<HashMap<String, MediaFile>> {
        let mut statement = self
            .connection
            .prepare("SELECT fname, csum, mtime, dirty FROM media")?;
        let rows = statement.query_map([], |row| {
            Ok(MediaFile {
                name: row.get(0)?,
                sha1: row.get(1)?,
                mtime: row.get(2)?,
                pending: row.get::<_, i64>(3)? != 0,
            })
        })?;
        let mut files = HashMap::new();
        for row in rows {
            let file = row?;
            files.insert(file.name.clone(), file);
        }
        Ok(files)
    }

    fn write(&self, files: &[MediaFile], dirmod: i64) -> Result<()> {
        self.transaction(|connection| {
            insert_rows(connection, files)?;
            connection
                .execute("UPDATE meta SET dirMod = ?1", params![dirmod])?;
            Ok(())
        })
    }

    fn insert(&self, files: &[MediaFile]) -> Result<()> {
        self.transaction(|connection| insert_rows(connection, files))
    }

    fn transaction<T>(
        &self,
        run: impl FnOnce(&Connection) -> Result<T>,
    ) -> Result<T> {
        self.connection.execute_batch("BEGIN IMMEDIATE")?;
        let result = run(&self.connection);
        if result.is_ok() {
            self.connection.execute_batch("COMMIT")?;
        } else {
            let _ = self.connection.execute_batch("ROLLBACK");
        }
        result
    }
}

/// The name and time of one file, when it is a file `AnkiWeb` carries.
/// The name this copy records for an on-disk file, or `None` when `AnkiWeb`
/// cannot carry that name.
///
/// macOS stores file names decomposed, and its file system resolves the
/// composed name to the same file, so the composed form is what goes in the
/// database. Elsewhere a decomposed name is a different file, and a name the
/// server would refuse stays local.
fn media_key(name: &str) -> Option<String> {
    if cfg!(target_vendor = "apple") {
        return Some(name.nfc().collect());
    }
    if is_nfc(name) {
        return Some(name.to_owned());
    }
    None
}

/// One file, when it is a size the server takes.
///
/// An emptied or oversized file reads as gone, which is what Anki does: its
/// change tracker skips those sizes before it counts the name as present.
fn describe(entry: &fs::DirEntry, name: String) -> Option<MediaFile> {
    let file_type = entry.file_type().ok()?;
    if !file_type.is_file() {
        return None;
    }
    let metadata = entry.metadata().ok()?;
    if metadata.len() == 0 || metadata.len() > media::MAX_UPLOAD_FILE_BYTES {
        return None;
    }
    let modified = metadata.modified().ok()?;
    let elapsed = modified.duration_since(UNIX_EPOCH).ok()?;
    Some(MediaFile {
        name,
        sha1: None,
        mtime: i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX),
        pending: true,
    })
}

fn mark_clean_rows(connection: &Connection, names: &[String]) -> Result<()> {
    let mut statement =
        connection.prepare("UPDATE media SET dirty = 0 WHERE fname = ?1")?;
    for name in names {
        statement.execute(params![name])?;
    }
    Ok(())
}

fn forget_rows(connection: &Connection, names: &[String]) -> Result<()> {
    let mut statement =
        connection.prepare("DELETE FROM media WHERE fname = ?1")?;
    for name in names {
        statement.execute(params![name])?;
    }
    Ok(())
}

fn insert_rows(connection: &Connection, files: &[MediaFile]) -> Result<()> {
    let mut statement = connection.prepare(
        "INSERT OR REPLACE INTO media (fname, csum, mtime, dirty) \
         VALUES (?1, ?2, ?3, ?4)",
    )?;
    for file in files {
        statement.execute(params![
            file.name,
            file.sha1,
            file.mtime,
            i64::from(file.pending)
        ])?;
    }
    Ok(())
}

/// Modification time in milliseconds, or zero when the file has none.
fn file_mtime(path: &Path) -> i64 {
    let Ok(metadata) = fs::metadata(path) else {
        return 0;
    };
    let Ok(modified) = metadata.modified() else {
        return 0;
    };
    let Ok(elapsed) = modified.duration_since(UNIX_EPOCH) else {
        return 0;
    };
    i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
}

/// True for names `AnkiWeb` carries.
///
/// The media folder also holds Ranki's own staging files and whatever the
/// desktop dropped in it, and `AnkiWeb` rejects a name that is not NFC or that
/// one of its clients reserved, so those stay local.
pub fn syncable_name(name: &str) -> bool {
    !name.starts_with('.')
        && name != "_meta"
        && !name.eq_ignore_ascii_case("thumbs.db")
}

fn folder_mtime(media_dir: &Path) -> IoResult<i64> {
    let modified = fs::metadata(media_dir)?.modified()?;
    let elapsed = modified
        .duration_since(UNIX_EPOCH)
        .map_err(|error| Error::new(ErrorKind::InvalidData, error))?;
    Ok(i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use super::{MediaDb, db_path};
    use crate::media::{ExtractedFile, sha1_hex};
    use std::fs;
    use std::path::Path;
    use std::thread::sleep;
    use std::time::Duration;
    use tempfile::TempDir;

    fn db(directory: &TempDir) -> MediaDb {
        MediaDb::open(&db_path(&directory.path().join("collection.media")))
            .expect("open")
    }

    /// Waits out the folder stamp's one-millisecond resolution.
    ///
    /// A scan skips a folder whose modification time did not move, and a test
    /// can mutate the folder in the same millisecond as the scan before it.
    /// Call this before the mutation, not after: it is the mutation's time
    /// that the next scan compares.
    fn settle() {
        sleep(Duration::from_millis(5));
    }

    fn rescan(db: &MediaDb, media: &Path) {
        db.scan(media).expect("scan");
    }

    #[test]
    fn a_new_folder_is_untracked() {
        let directory = TempDir::new().expect("tempdir");
        assert!(db(&directory).untracked().expect("untracked"));
    }

    #[test]
    fn scan_records_new_files_for_upload() {
        let directory = TempDir::new().expect("tempdir");
        let media = directory.path().join("collection.media");
        fs::create_dir_all(&media).expect("media dir");
        fs::write(media.join("pic.png"), b"pixels").expect("file");
        fs::write(media.join(".hidden"), b"skip").expect("hidden");
        fs::write(media.join("_meta"), b"skip").expect("meta");
        fs::write(media.join("thumbs.db"), b"skip").expect("thumbs");
        let db = db(&directory);

        db.scan(&media).expect("scan");

        let entry = db.entry("pic.png").expect("entry").expect("exists");
        assert_eq!(entry.sha1, Some(sha1_hex(b"pixels")));
        assert!(entry.pending, "{entry:?}");
        assert!(db.entry(".hidden").expect("entry").is_none());
        assert!(db.entry("_meta").expect("entry").is_none());
        assert!(db.entry("thumbs.db").expect("entry").is_none());
        assert!(!db.untracked().expect("untracked"));
        assert!(db.has_pending().expect("pending"));
    }

    #[test]
    fn a_file_removed_from_the_folder_becomes_a_pending_deletion() {
        let directory = TempDir::new().expect("tempdir");
        let media = directory.path().join("collection.media");
        fs::create_dir_all(&media).expect("media dir");
        fs::write(media.join("gone.png"), b"pixels").expect("file");
        let db = db(&directory);
        db.scan(&media).expect("scan");
        db.mark_clean(&[String::from("gone.png")]).expect("clean");

        settle();
        fs::remove_file(media.join("gone.png")).expect("remove");
        rescan(&db, &media);

        assert_eq!(
            db.entry("gone.png").expect("entry"),
            Some(super::MediaFile {
                name: String::from("gone.png"),
                sha1: None,
                mtime: 0,
                pending: true,
            })
        );
    }

    #[test]
    fn a_touched_file_with_the_same_bytes_keeps_its_state() {
        let directory = TempDir::new().expect("tempdir");
        let media = directory.path().join("collection.media");
        fs::create_dir_all(&media).expect("media dir");
        fs::write(media.join("same.png"), b"pixels").expect("file");
        let db = db(&directory);
        db.scan(&media).expect("scan");
        db.mark_clean(&[String::from("same.png")]).expect("clean");

        settle();
        fs::write(media.join("same.png"), b"pixels").expect("rewrite");
        // The rewrite alone leaves the folder's time alone, so move it the way
        // anything else landing in the folder would.
        fs::write(media.join(".bump"), b"bump").expect("bump");
        fs::remove_file(media.join(".bump")).expect("drop bump");
        rescan(&db, &media);

        let entry = db.entry("same.png").expect("entry").expect("exists");
        assert!(!entry.pending, "{entry:?}");
        assert!(!db.has_pending().expect("pending"));
    }

    #[test]
    fn a_name_the_server_cannot_carry_is_not_a_deletion() {
        let directory = TempDir::new().expect("tempdir");
        let media = directory.path().join("collection.media");
        fs::create_dir_all(&media).expect("media dir");
        fs::write(media.join("é.png"), b"pixels").expect("file");
        let db = db(&directory);
        db.scan(&media).expect("scan");
        db.mark_clean(&[String::from("é.png")]).expect("clean");

        // A decomposed name is a different file on this platform, and AnkiWeb
        // would refuse it. Renaming is not a removal of the file the server
        // has.
        settle();
        fs::rename(media.join("é.png"), media.join("e\u{301}.png"))
            .expect("rename");
        rescan(&db, &media);

        let entry = db.entry("é.png").expect("entry").expect("exists");
        assert_eq!(entry.sha1, Some(sha1_hex(b"pixels")));
        assert!(!entry.pending, "{entry:?}");
    }

    #[test]
    fn a_changed_file_waits_for_upload_again() {
        let directory = TempDir::new().expect("tempdir");
        let media = directory.path().join("collection.media");
        fs::create_dir_all(&media).expect("media dir");
        fs::write(media.join("pic.png"), b"pixels").expect("file");
        let db = db(&directory);
        db.scan(&media).expect("scan");
        db.mark_clean(&[String::from("pic.png")]).expect("clean");

        settle();
        fs::remove_file(media.join("pic.png")).expect("remove");
        fs::write(media.join("pic.png"), b"other bytes").expect("rewrite");
        rescan(&db, &media);

        let entry = db.entry("pic.png").expect("entry").expect("exists");
        assert_eq!(entry.sha1, Some(sha1_hex(b"other bytes")));
        assert!(entry.pending, "{entry:?}");
    }

    #[test]
    fn downloaded_files_are_recorded_as_clean() {
        let directory = TempDir::new().expect("tempdir");
        let media = directory.path().join("collection.media");
        fs::create_dir_all(&media).expect("media dir");
        fs::write(media.join("flag.png"), b"flag bytes").expect("file");
        let db = db(&directory);

        db.record_downloaded(
            &media,
            &[ExtractedFile {
                name: String::from("flag.png"),
                sha1: sha1_hex(b"flag bytes"),
            }],
        )
        .expect("record");

        let entry = db.entry("flag.png").expect("entry").expect("exists");
        assert_eq!(entry.sha1, Some(sha1_hex(b"flag bytes")));
        assert!(!entry.pending, "{entry:?}");
    }

    #[test]
    fn clearing_drops_every_row_and_the_folder_stamp() {
        let directory = TempDir::new().expect("tempdir");
        let media = directory.path().join("collection.media");
        fs::create_dir_all(&media).expect("media dir");
        fs::write(media.join("pic.png"), b"pixels").expect("file");
        let db = db(&directory);
        db.scan(&media).expect("scan");

        db.clear().expect("clear");

        assert!(db.entry("pic.png").expect("entry").is_none());
        assert!(db.untracked().expect("untracked"));
    }

    #[test]
    fn the_database_sits_beside_the_media_folder() {
        assert_eq!(
            db_path(Path::new("/data/collection.media")),
            Path::new("/data/collection.media.db2")
        );
        assert_eq!(
            db_path(Path::new("collection.media")),
            Path::new("collection.media.db2")
        );
    }
}
