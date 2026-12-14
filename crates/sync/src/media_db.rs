//! Rows live in Anki's collection.media.db2 beside the media folder, so a folder moved
//! between Anki and Ranki keeps its history. A NULL checksum is a file `AnkiWeb` still
//! has and this copy does not: upload the deletion with the next batch. mtime is in
//! seconds since the epoch, the unit Anki's change tracker writes.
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaFile {
    pub name: String,
    /// Checksum `AnkiWeb` has, or `None` for a pending deletion.
    pub sha1: Option<String>,
    /// Seconds since the epoch; zero when deleted.
    pub mtime: i64,
    pub pending: bool,
}

pub struct MediaDb {
    connection: Connection,
}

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

    pub fn untracked(&self) -> Result<bool> {
        let dirmod: Option<i64> = self
            .connection
            .query_row("SELECT dirMod FROM meta LIMIT 1", [], |row| row.get(0))
            .optional()?;
        Ok(dirmod.unwrap_or_default() == 0)
    }

    #[expect(
        clippy::excessive_nesting,
        reason = "each entry settles its own change before it is recorded"
    )]
    pub fn scan(&self, media_dir: &Path) -> Result<()> {
        let Ok(dirmod) = folder_mtime(media_dir) else {
            return Ok(());
        };
        // No folder shortcut: an in-place rewrite leaves the folder time alone, so an unchanged stamp would skip the edit forever.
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
                // A name the server cannot carry keeps its row: dropping it would read as a deletion and upload one.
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

    pub fn mark_clean(&self, names: &[String]) -> Result<()> {
        self.transaction(|connection| mark_clean_rows(connection, names))
    }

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

    pub fn forget(&self, names: &[String]) -> Result<()> {
        self.transaction(|connection| forget_rows(connection, names))
    }

    pub fn clear(&self) -> Result<()> {
        self.connection.execute_batch(
            "DELETE FROM media; UPDATE meta SET dirMod = 0, lastUsn = 0",
        )?;
        Ok(())
    }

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

fn media_key(name: &str) -> Option<String> {
    if cfg!(target_vendor = "apple") {
        return Some(name.nfc().collect());
    }
    if is_nfc(name) {
        return Some(name.to_owned());
    }
    None
}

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
        mtime: i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX),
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
    i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
}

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
    Ok(i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX))
}
