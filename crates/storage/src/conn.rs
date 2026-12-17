use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::Row;
use rusqlite::functions::FunctionFlags;
use std::fmt::Display;
use std::str;
use std::time::Duration;

pub fn configure_connection(conn: &Connection) -> Result<(), StoreError> {
    // Writers wait out a concurrent commit instead of failing with SQLITE_BUSY. The read-only probe sets its own zero timeout.
    conn.busy_timeout(Duration::from_secs(5)).map_err(backend)?;
    conn.set_prepared_statement_cache_capacity(64);
    // Anki expects WAL. NORMAL avoids an fsync on every grade.
    let journal: String = conn
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .map_err(backend)?;
    if !journal.eq_ignore_ascii_case("wal") {
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(backend)?;
    }
    let synchronous: i64 = conn
        .pragma_query_value(None, "synchronous", |row| row.get(0))
        .map_err(backend)?;
    if synchronous != 1 {
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(backend)?;
    }
    Ok(())
}

pub fn register_collations(conn: &Connection) -> Result<(), StoreError> {
    conn.create_collation("unicase", |left, right| {
        unicase::UniCase::new(left).cmp(&unicase::UniCase::new(right))
    })
    .map_err(backend)
}

pub fn register_functions(conn: &Connection) -> Result<(), StoreError> {
    conn.create_scalar_function(
        "fnvhash",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let id: i64 = ctx.get(0)?;
            let modified: i64 = ctx.get(1)?;
            Ok(fnv_hash(id, modified))
        },
    )
    .map_err(backend)
}

pub fn fnv_hash(first: i64, second: i64) -> i64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    for value in [first, second] {
        for byte in value.to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(PRIME);
        }
    }
    i64::from_ne_bytes(hash.to_ne_bytes())
}

pub struct Query<'a, P> {
    sql: &'a str,
    params: P,
}

impl<'a, P> Query<'a, P> {
    #[must_use]
    pub const fn new(sql: &'a str, params: P) -> Self {
        Self { sql, params }
    }

    pub fn fetch_all<T, F>(
        self,
        conn: &Connection,
        map: F,
    ) -> Result<Vec<T>, StoreError>
    where
        P: rusqlite::Params,
        F: FnMut(&Row<'_>) -> rusqlite::Result<T>,
    {
        let mut statement = conn.prepare(self.sql).map_err(backend)?;
        let rows = statement.query_map(self.params, map).map_err(backend)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(backend)
    }
}

pub fn backend(error: impl Display) -> StoreError {
    StoreError::Backend(error.to_string())
}

pub fn invalid(message: impl Into<String>) -> StoreError {
    StoreError::InvalidData(message.into())
}

pub fn column_exists(
    conn: &Connection,
    table: &str,
    column: &str,
) -> Result<bool, StoreError> {
    let mut statement = conn
        .prepare_cached(&format!("PRAGMA table_info({table})"))
        .map_err(backend)?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(backend)?;
    for row in rows {
        if row.map_err(backend)? == column {
            return Ok(true);
        }
    }
    Ok(false)
}
