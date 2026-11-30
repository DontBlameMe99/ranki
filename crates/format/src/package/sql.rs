//! Small SQLite helpers shared by the package writers and normalization.

use std::collections::BTreeSet;

use rusqlite::Connection;
use rusqlite::params;

use crate::FormatError;
use crate::error::db_error;

pub fn placeholders(count: usize) -> String {
    (0..count).map(|_| "?").collect::<Vec<_>>().join(", ")
}

pub(super) fn table_exists(
    connection: &Connection,
    table: &str,
) -> Result<bool, FormatError> {
    let exists: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            params![table],
            |row| row.get(0),
        )
        .map_err(db_error("cannot inspect collection tables"))?;
    Ok(exists)
}

pub(super) fn ids_from(
    connection: &Connection,
    sql: &str,
) -> Result<BTreeSet<i64>, FormatError> {
    let mut statement = connection
        .prepare(sql)
        .map_err(db_error("cannot read export identifiers"))?;
    let rows = statement
        .query_map([], |row| row.get::<_, Option<i64>>(0))
        .map_err(db_error("cannot read export identifiers"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error("cannot read export identifiers"))?;
    Ok(rows.into_iter().flatten().collect())
}
