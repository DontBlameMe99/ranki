use std::ffi::OsStr;
use std::path::Path;
use std::path::PathBuf;

use ranki_model::encode_hex;
use rusqlite::Connection;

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
