use std::result::Result as StdResult;
use std::thread::sleep;
use std::time::Duration;

use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;

use crate::error::{Result, SyncError};

const CHECKPOINT_TRIES: u8 = 3;
const CHECKPOINT_PAUSE: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadStamps {
    pub usn: i32,
    pub scm: i64,
    pub modified: Option<i64>,
}

/// Pending rows are relabelled to the upload USN, and graves are kept, so change-pullers see them.
pub fn stamp_for_upload(
    connection: &Connection,
    stamps: &UploadStamps,
) -> Result<()> {
    for table in ["notes", "cards", "revlog"] {
        if table_exists(connection, table)? {
            let statement =
                format!("UPDATE {table} SET usn = ?1 WHERE usn = -1");
            connection.execute(&statement, params![stamps.usn])?;
        }
    }
    if table_exists(connection, "graves")? {
        connection.execute(
            "UPDATE graves SET usn = ?1 WHERE usn = -1",
            params![stamps.usn],
        )?;
    }
    let now = now_ms()?;
    match stamps.modified {
        Some(modified) => connection.execute(
            "UPDATE col SET usn = ?1, scm = ?2, ls = ?3, mod = ?4 WHERE id = 1",
            params![stamps.usn, stamps.scm, now, modified],
        )?,
        None => connection.execute(
            "UPDATE col SET usn = ?1, scm = ?2, ls = ?3 WHERE id = 1",
            params![stamps.usn, stamps.scm, now],
        )?,
    };
    Ok(())
}

/// A blocked checkpoint leaves committed rows in the WAL only,
/// and a file read after it would carry an older collection.
pub fn checkpoint(connection: &Connection) -> Result<()> {
    for attempt in 0..CHECKPOINT_TRIES {
        let busy: i64 = connection.query_row(
            "PRAGMA wal_checkpoint(TRUNCATE)",
            [],
            |row| row.get(0),
        )?;
        if busy == 0 {
            return Ok(());
        }
        if attempt.saturating_add(1) < CHECKPOINT_TRIES {
            sleep(CHECKPOINT_PAUSE);
        }
    }
    Err(SyncError::Database("wal checkpoint was busy".to_owned()))
}

pub fn register_collations(connection: &Connection) -> Result<()> {
    connection.create_collation("unicase", |left, right| {
        unicase::UniCase::new(left).cmp(&unicase::UniCase::new(right))
    })?;
    Ok(())
}

pub fn table_exists(connection: &Connection, name: &str) -> Result<bool> {
    let found = connection
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |_| Ok(()),
        )
        .optional()?;
    Ok(found.is_some())
}

fn clock_seen(value: StdResult<i64, ranki_model::ClockError>) -> Result<i64> {
    value.map_err(|clock_error| match clock_error {
        ranki_model::ClockError::BeforeEpoch(error) => {
            SyncError::State(error.to_string())
        }
        ranki_model::ClockError::OutOfRange => {
            SyncError::State("clock is out of range".to_owned())
        }
    })
}

pub fn now_secs() -> Result<i64> {
    clock_seen(ranki_model::now_secs())
}

pub fn now_ms() -> Result<i64> {
    clock_seen(ranki_model::now_ms())
}
