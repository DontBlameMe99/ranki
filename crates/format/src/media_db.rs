use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::Path;
use std::path::PathBuf;

use ranki_model::encode_hex;
use rusqlite::Connection;
use rusqlite::OptionalExtension;

use crate::FormatError;
use crate::error::db_error;
use crate::schema::ensure_parent;

/// Anki's media database lives beside the media folder.
pub fn media_db_path(media_dir: &Path) -> PathBuf {
    let name = media_dir
        .file_name()
        .map_or_else(|| "collection.media".into(), OsStr::to_os_string);
    let mut db_name = name;
    db_name.push(".db2");
    match media_dir.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(db_name),
        _ => PathBuf::from(db_name),
    }
}

#[derive(Debug, Clone)]
pub struct MediaRecord {
    pub name: String,
    pub sha1: [u8; 20],
    pub mtime: i64,
    pub dirty: bool,
}

pub fn record_media(
    path: &Path,
    records: &[MediaRecord],
) -> Result<(), FormatError> {
    if records.is_empty() {
        return Ok(());
    }
    let connection = open_with_schema(path)?;
    let mut statement = connection
        .prepare(
            "INSERT OR REPLACE INTO media (fname, csum, mtime, dirty) VALUES (?1, ?2, ?3, ?4)",
        )
        .map_err(db_error("cannot prepare media insert"))?;
    for record in records {
        let checksum = encode_hex(&record.sha1);
        statement
            .execute(rusqlite::params![
                record.name,
                checksum,
                record.mtime,
                i64::from(record.dirty)
            ])
            .map_err(db_error("cannot record media file"))?;
    }
    drop(statement);
    connection
        .execute_batch("COMMIT")
        .map_err(db_error("cannot commit media database"))?;
    drop(connection);
    Ok(())
}

/// Marks a file as deleted from `AnkiWeb`'s copy: a tombstone row has no
/// checksum, mtime zero, and the dirty flag set, so the next media sync
/// uploads the deletion. Written before the file moves, so a failed move
/// leaves a tombstone the next scan repairs by rehashing the file.
pub fn tombstone_media(path: &Path, name: &str) -> Result<(), FormatError> {
    let connection = open_with_schema(path)?;
    connection
        .execute(
            "INSERT OR REPLACE INTO media (fname, csum, mtime, dirty) VALUES (?1, NULL, 0, 1)",
            rusqlite::params![name],
        )
        .map_err(db_error("cannot tombstone media file"))?;
    connection
        .execute_batch("COMMIT")
        .map_err(db_error("cannot commit media database"))?;
    drop(connection);
    Ok(())
}

/// One media row as it stood before a file was trashed, so undoing the
/// trash can put the row back instead of leaving the tombstone behind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaRowBackup {
    pub csum: Option<String>,
    pub mtime: i64,
    pub dirty: bool,
}

/// The recorded row for a file, or `None` when the database or the row is
/// missing.
pub fn media_row_backup(
    path: &Path,
    name: &str,
) -> Result<Option<MediaRowBackup>, FormatError> {
    if !path.exists() {
        return Ok(None);
    }
    let connection = Connection::open(path).map_err(db_error(format!(
        "cannot open media database {}",
        path.display()
    )))?;
    if !media_table_exists(&connection)? {
        return Ok(None);
    }
    connection
        .query_row(
            "SELECT csum, mtime, dirty FROM media WHERE fname = ?1",
            [name],
            |row| {
                Ok(MediaRowBackup {
                    csum: row.get(0)?,
                    mtime: row.get(1)?,
                    dirty: row.get::<_, i64>(2)? != 0,
                })
            },
        )
        .optional()
        .map_err(db_error("cannot read media row"))
}

/// Writes a backed up row back, or deletes the row when there was none
/// before the file was trashed.
pub fn restore_media_row(
    path: &Path,
    name: &str,
    backup: Option<&MediaRowBackup>,
) -> Result<(), FormatError> {
    let Some(row) = backup else {
        if !path.exists() {
            return Ok(());
        }
        let connection = Connection::open(path).map_err(db_error(format!(
            "cannot open media database {}",
            path.display()
        )))?;
        if !media_table_exists(&connection)? {
            return Ok(());
        }
        connection
            .execute("DELETE FROM media WHERE fname = ?1", [name])
            .map_err(db_error("cannot delete media tombstone"))?;
        return Ok(());
    };
    let connection = open_with_schema(path)?;
    connection
        .execute(
            "INSERT OR REPLACE INTO media (fname, csum, mtime, dirty) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![name, row.csum, row.mtime, i64::from(row.dirty)],
        )
        .map_err(db_error("cannot restore media row"))?;
    connection
        .execute_batch("COMMIT")
        .map_err(db_error("cannot commit media database"))?;
    Ok(())
}

fn media_table_exists(connection: &Connection) -> Result<bool, FormatError> {
    connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'media')",
            [],
            |row| row.get(0),
        )
        .map_err(db_error("cannot inspect media database"))
}

fn open_with_schema(path: &Path) -> Result<Connection, FormatError> {
    ensure_parent(path)?;
    let connection = Connection::open(path).map_err(db_error(format!(
        "cannot open media database {}",
        path.display()
    )))?;
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS media (
                fname TEXT NOT NULL PRIMARY KEY,
                csum TEXT,
                mtime INTEGER NOT NULL,
                dirty INTEGER NOT NULL
            ) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS idx_media_dirty ON media (dirty) WHERE dirty = 1;
            CREATE TABLE IF NOT EXISTS meta (dirMod INTEGER, lastUsn INTEGER);
            INSERT INTO meta SELECT 0, 0 WHERE NOT EXISTS (SELECT 1 FROM meta);
            BEGIN;",
        )
        .map_err(db_error("cannot create media database schema"))?;
    Ok(connection)
}

/// The recorded checksums, keyed by file name. A missing database reads as empty.
pub fn media_checksums(
    path: &Path,
) -> Result<HashMap<String, String>, FormatError> {
    if !path.exists() {
        return Ok(HashMap::new());
    }
    let connection = Connection::open(path).map_err(db_error(format!(
        "cannot open media database {}",
        path.display()
    )))?;
    let exists: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'media')",
            [],
            |row| row.get(0),
        )
        .map_err(db_error("cannot inspect media database"))?;
    if !exists {
        return Ok(HashMap::new());
    }
    let mut statement = connection
        .prepare("SELECT fname, csum FROM media")
        .map_err(db_error("cannot read media checksums"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .map_err(db_error("cannot read media checksums"))?;
    let mut checksums = HashMap::new();
    for row in rows {
        let (name, checksum) =
            row.map_err(db_error("cannot read media checksums"))?;
        if let Some(value) = checksum {
            let _ = checksums.insert(name, value);
        }
    }
    Ok(checksums)
}
