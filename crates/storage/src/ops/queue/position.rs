use rand::RngExt as _;
use rand::SeedableRng as _;
use rand::rngs::StdRng;
use ranki_model::CardType;
use ranki_model::StoreError;
use rusqlite::{Connection, OptionalExtension, Transaction};

use serde_json::{Value as Json, json};

use crate::backend;
use crate::col::update_col;
use crate::col::{ConfigEntry, config_i64};
use crate::col::{config_table_value, parse_conf};
use crate::records;
fn fallback_position(conn: &Connection) -> Result<i64, StoreError> {
    let highest: Option<Option<i64>> = conn
        .query_row("SELECT MAX(due) FROM cards WHERE type = 0", [], |row| {
            row.get::<_, Option<i64>>(0)
        })
        .optional()
        .map_err(backend)?;
    Ok(highest.flatten().map_or(1, |due| due.saturating_add(1)))
}

pub fn next_position(conn: &Connection) -> Result<i64, StoreError> {
    if records::table_exists(conn, "config")? {
        let position = config_table_value(conn, "nextPos")?
            .and_then(|value| value.as_i64());
        return position.map_or_else(|| fallback_position(conn), Ok);
    }
    let col = records::read_col(conn)?;
    let config = parse_conf(&col.conf)?;
    config
        .get("nextPos")
        .and_then(Json::as_i64)
        .map_or_else(|| fallback_position(conn), Ok)
}

pub fn set_next_position(
    transaction: &Transaction<'_>,
    position: i64,
) -> Result<(), StoreError> {
    ConfigEntry::synced("nextPos", &json!(position)).write(transaction)
}

const UNIX_DUE_THRESHOLD: i64 = 1_000_000_000;

#[must_use]
pub fn restore_queue(card_type: CardType, due: i64) -> i64 {
    ranki_model::restored_queue(card_type, due).code()
}

pub fn unbury_if_day_rolled_over(
    conn: &Connection,
    today: u32,
    prefetched_last: i64,
) -> Result<(), StoreError> {
    if prefetched_last >= i64::from(today)
        && prefetched_last <= i64::from(today.saturating_add(7))
    {
        return Ok(());
    }
    // A read-only view cannot persist the unbury; Anki only restores buried cards when the collection opens for writing.
    let query_only = conn
        .pragma_query_value(None, "query_only", |row| row.get::<_, bool>(0))
        .map_err(backend)?;
    if query_only {
        return Ok(());
    }
    let transaction = conn.unchecked_transaction().map_err(backend)?;
    let last = config_i64(&transaction, "lastUnburied", 0);
    if last >= i64::from(today) && last <= i64::from(today.saturating_add(7)) {
        return Ok(());
    }
    transaction
        .execute(
            "UPDATE cards SET usn = -1, queue = CASE \
             WHEN type = 2 THEN 2 \
             WHEN type IN (1, 3) AND due > ?1 THEN 1 \
             WHEN type IN (1, 3) THEN 3 \
             ELSE 0 END \
             WHERE queue IN (-2, -3)",
            [UNIX_DUE_THRESHOLD],
        )
        .map_err(backend)?;
    ConfigEntry::local("lastUnburied", &json!(i64::from(today)))
        .write(&transaction)?;
    update_col(&transaction, false)?;
    transaction.commit().map_err(backend)
}

pub fn random_position(highest_position: u32) -> i64 {
    let mut rng = StdRng::seed_from_u64(u64::from(highest_position));
    let upper = highest_position.max(1000);
    let value = rng.random_range(1..upper);
    i64::from(value)
}

pub fn new_card_position(next: i64, offset: i64, random: bool) -> i64 {
    if !random {
        return next.saturating_add(offset);
    }
    let highest = u32::try_from(next).unwrap_or(u32::MAX);
    random_position(highest)
}
