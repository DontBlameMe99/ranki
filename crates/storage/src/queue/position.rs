//! New card positions, restored queue states and the day rollover unbury.

use rand::RngExt as _;
use rand::SeedableRng as _;
use rand::rngs::StdRng;
use ranki_model::CardType;
use ranki_model::StoreError;
use rusqlite::Connection;

use serde_json::json;

use crate::backend;
use crate::col::config_i64;
use crate::col::set_config_value;
use crate::col::update_col;

const UNIX_DUE_THRESHOLD: i64 = 1_000_000_000;

#[must_use]
pub const fn restore_queue(card_type: CardType, due: i64) -> i64 {
    match card_type {
        CardType::New => 0,
        CardType::Review => 2,
        CardType::Learning | CardType::Relearning => {
            if due > UNIX_DUE_THRESHOLD { 1 } else { 3 }
        }
    }
}

pub(super) fn unbury_if_day_rolled_over(
    conn: &Connection,
    today: u32,
    prefetched_last: i64,
) -> Result<(), StoreError> {
    // The prefetched stamp came from the same config sources this reads
    // again inside the transaction, so a fresh value skips the write
    // probe entirely. A stale value rechecks under the transaction.
    if prefetched_last >= i64::from(today)
        && prefetched_last <= i64::from(today.saturating_add(7))
    {
        return Ok(());
    }
    // A read-only view keeps `query_only` on and cannot persist the unbury.
    // Anki only restores buried cards when it opens the collection for writing.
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
    set_config_value(
        &transaction,
        "lastUnburied",
        &json!(i64::from(today)),
        false,
        false,
    )?;
    update_col(&transaction, false)?;
    transaction.commit().map_err(backend)
}

/// Anki's seeded position for `new.order = Random`.
pub fn random_position(highest_position: u32) -> i64 {
    let mut rng = StdRng::seed_from_u64(u64::from(highest_position));
    let upper = highest_position.max(1000);
    let value = rng.random_range(1..upper);
    i64::from(value)
}

/// Position for a generated card under the destination deck's insert order.
pub fn new_card_position(next: i64, offset: i64, random: bool) -> i64 {
    if !random {
        return next.saturating_add(offset);
    }
    let highest = u32::try_from(next).unwrap_or(u32::MAX);
    random_position(highest)
}
