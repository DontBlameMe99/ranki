use crate::records::table_exists;
use rusqlite::Connection;
use rusqlite::types::Value as SqlValue;
use serde_json::Value as Json;

const DEFAULT_LEARN_AHEAD_SECS: i64 = 1200;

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

type ConfigRow = (SqlValue, SqlValue, SqlValue, SqlValue);

fn legacy_config_row(conn: &Connection) -> Option<ConfigRow> {
    let mut statement = conn
        .prepare_cached(
            "SELECT json_extract(conf, '$.collapseTime'), \
             json_extract(conf, '$.newCardsIgnoreReviewLimit'), \
             json_extract(conf, '$.applyAllParentLimits'), \
             json_extract(conf, '$.lastUnburied') FROM col WHERE id = 1",
        )
        .ok()?;
    statement
        .query_row([], |row| {
            Ok((
                row.get::<_, SqlValue>(0)?,
                row.get::<_, SqlValue>(1)?,
                row.get::<_, SqlValue>(2)?,
                row.get::<_, SqlValue>(3)?,
            ))
        })
        .ok()
}

fn apply_legacy_row(config: &mut QueueConfig, row: ConfigRow) {
    if let Some(value) = sql_number(row.0) {
        config.learn_ahead = value;
    }
    config.new_ignores_review = sql_number(row.1) == Some(1);
    config.all_parents = sql_number(row.2) == Some(1);
    if let Some(value) = sql_number(row.3) {
        config.last_unburied = value;
    }
}

fn apply_config_entry(config: &mut QueueConfig, key: &str, raw: &[u8]) {
    let parsed: Option<Json> = serde_json::from_slice(raw).ok();
    match (key, parsed) {
        ("collapseTime", Some(value)) => {
            config.learn_ahead = value.as_i64().unwrap_or(config.learn_ahead);
        }
        ("newCardsIgnoreReviewLimit", Some(value)) => {
            config.new_ignores_review = value.as_bool().unwrap_or(false);
        }
        ("applyAllParentLimits", Some(value)) => {
            config.all_parents = value.as_bool().unwrap_or(false);
        }
        ("lastUnburied", Some(value)) => {
            config.last_unburied = value.as_i64().unwrap_or(0);
        }
        _ => {}
    }
}

fn apply_config_table(conn: &Connection, config: &mut QueueConfig) {
    let Ok(mut statement) = conn.prepare_cached(
        "SELECT key, val FROM config WHERE key IN ('collapseTime', \
         'newCardsIgnoreReviewLimit', 'applyAllParentLimits', 'lastUnburied')",
    ) else {
        return;
    };
    let Ok(rows) = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
    }) else {
        return;
    };
    for row in rows.flatten() {
        apply_config_entry(config, &row.0, &row.1);
    }
}

pub(super) fn queue_config(conn: &Connection) -> QueueConfig {
    let mut config = QueueConfig::default();
    if let Some(row) = legacy_config_row(conn) {
        apply_legacy_row(&mut config, row);
    }
    // Legacy collections have no config table, so preparing against
    // it fails on every due query for nothing.
    if matches!(table_exists(conn, "config"), Ok(true)) {
        apply_config_table(conn, &mut config);
    }
    config.learn_ahead = config.learn_ahead.clamp(0, 86_400);
    config
}
