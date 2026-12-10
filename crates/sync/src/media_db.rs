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
        // No folder shortcut: rewriting a file in place leaves the folder
        // time alone, so an unchanged stamp would skip the edit forever.
        // Each entry is statted below and only a moved mtime is rehashed.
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
            // A name the server cannot carry never becomes a deletion:
            // the upload path refuses and forgets such a row instead.
            if stored.sha1.is_none() || !is_nfc(&name) {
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
