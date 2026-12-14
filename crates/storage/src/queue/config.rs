use crate::records::table_exists;
use rusqlite::Connection;
use rusqlite::types::Value as SqlValue;
use serde_json::Value as Json;

const DEFAULT_LEARN_AHEAD_SECS: i64 = 1200;

#[expect(
    clippy::struct_excessive_bools,
    reason = "these flags mirror independent collection booleans"
)]
#[derive(Clone, Copy)]
pub(super) struct QueueConfig {
    pub(super) learn_ahead: i64,
    pub(super) new_ignores_review: bool,
    pub(super) all_parents: bool,
    pub(super) last_unburied: i64,
}

impl Default for QueueConfig {
    fn default() -> Self {
        Self {
            learn_ahead: DEFAULT_LEARN_AHEAD_SECS,
            new_ignores_review: false,
            all_parents: false,
            last_unburied: 0,
        }
    }
}

fn sql_number(value: SqlValue) -> Option<i64> {
    match value {
        SqlValue::Integer(number) => Some(number),
        SqlValue::Text(text) => text.parse().ok(),
        SqlValue::Real(_) | SqlValue::Null | SqlValue::Blob(_) => None,
    }
}

pub(super) fn queue_config(conn: &Connection) -> QueueConfig {
    let mut config = QueueConfig::default();
    if let Ok(mut statement) = conn.prepare_cached(
        "SELECT json_extract(conf, '$.collapseTime'), \
         json_extract(conf, '$.newCardsIgnoreReviewLimit'), \
         json_extract(conf, '$.applyAllParentLimits'), \
         json_extract(conf, '$.lastUnburied') FROM col WHERE id = 1",
    ) && let Ok(row) = statement.query_row([], |row| {
        Ok((
            row.get::<_, SqlValue>(0)?,
            row.get::<_, SqlValue>(1)?,
            row.get::<_, SqlValue>(2)?,
            row.get::<_, SqlValue>(3)?,
        ))
    }) {
        if let Some(value) = sql_number(row.0) {
            config.learn_ahead = value;
        }
        config.new_ignores_review = sql_number(row.1) == Some(1);
        config.all_parents = sql_number(row.2) == Some(1);
        if let Some(value) = sql_number(row.3) {
            config.last_unburied = value;
        }
    }
    // Legacy collections have no config table, so preparing against
    // it fails on every due query for nothing.
    if matches!(table_exists(conn, "config"), Ok(true))
        && let Ok(mut statement) = conn.prepare_cached(
            "SELECT key, val FROM config WHERE key IN ('collapseTime', \
             'newCardsIgnoreReviewLimit', 'applyAllParentLimits', 'lastUnburied')",
        )
        && let Ok(rows) = statement.query_map([], |row| {
        let key: String = row.get(0)?;
        let value: Vec<u8> = row.get(1)?;
        Ok((key, value))
    }) {
        for row in rows.flatten() {
            let parsed: Option<Json> = serde_json::from_slice(&row.1).ok();
            match (row.0.as_str(), parsed) {
                ("collapseTime", Some(value)) => {
                    if let Some(number) = value.as_i64() {
                        config.learn_ahead = number;
                    }
                }
                ("newCardsIgnoreReviewLimit", Some(value)) => {
                    config.new_ignores_review =
                        value.as_bool().unwrap_or(false);
                }
                // A present row is authoritative even when it does not parse as an integer, matching config_number.
                ("applyAllParentLimits", Some(value)) => {
                    config.all_parents = value.as_bool().unwrap_or(false);
                }
                ("lastUnburied", Some(value)) => {
                    config.last_unburied = value.as_i64().unwrap_or(0);
                }
                _ => {}
            }
        }
    }
    config.learn_ahead = config.learn_ahead.clamp(0, 86_400);
    config
}
