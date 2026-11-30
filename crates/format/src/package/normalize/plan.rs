//! Detecting which parts of an export snapshot need normalization.

use std::collections::BTreeSet;

use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params_from_iter;
use serde_json::Value;

use crate::FormatError;
use crate::error::db_error;
use crate::package::sql::ids_from;
use crate::package::sql::placeholders;
use crate::package::sql::table_exists;

use super::canonical_tags;
use super::conf_id;

fn exists(connection: &Connection, sql: &str) -> Result<bool, FormatError> {
    connection
        .query_row(sql, [], |row| row.get::<_, bool>(0))
        .map_err(db_error("cannot plan export normalization"))
}

fn json_column(
    connection: &Connection,
    key: &str,
) -> Result<Option<Value>, FormatError> {
    let raw: Option<String> = connection
        .query_row(&format!("SELECT {key} FROM col WHERE id = 1"), [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(db_error("cannot plan export normalization"))?;
    Ok(raw.and_then(|text| serde_json::from_str::<Value>(&text).ok()))
}

pub(super) fn plan_orphan_records(
    connection: &Connection,
) -> Result<usize, FormatError> {
    let mut count: usize = 0;
    for sql in [
        "SELECT EXISTS(SELECT 1 FROM graves)",
        "SELECT EXISTS(SELECT 1 FROM cards WHERE nid NOT IN (SELECT id FROM notes))",
        "SELECT EXISTS(SELECT 1 FROM revlog WHERE cid NOT IN (SELECT id FROM cards))",
    ] {
        if exists(connection, sql)? {
            count = count.saturating_add(1);
        }
    }
    Ok(count)
}

pub(super) fn plan_scheduling_reset(
    connection: &Connection,
    with_scheduling: bool,
) -> Result<usize, FormatError> {
    if !with_scheduling
        && exists(
            connection,
            "SELECT EXISTS(SELECT 1 FROM revlog) OR EXISTS(
                SELECT 1 FROM cards WHERE type != 0 OR queue != 0 OR ivl != 0
                    OR factor != 0 OR reps != 0 OR lapses != 0 OR left != 0
                    OR odid != 0 OR odue != 0 OR flags != 0 OR data != ''
                    OR due != (
                        SELECT ordered.position - 1
                        FROM (SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS position FROM cards) AS ordered
                        WHERE ordered.id = cards.id
                    ))",
        )?
    {
        Ok(1)
    } else {
        Ok(0)
    }
}

pub(super) fn plan_tag_canonicalization(
    connection: &Connection,
) -> Result<usize, FormatError> {
    let mut statement = connection
        .prepare("SELECT tags FROM notes")
        .map_err(db_error("cannot plan export normalization"))?;
    let tags = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(db_error("cannot plan export normalization"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error("cannot plan export normalization"))?;
    if tags.iter().any(|value| canonical_tags(value) != *value) {
        Ok(1)
    } else {
        Ok(0)
    }
}

pub(super) fn plan_negative_usn(
    connection: &Connection,
) -> Result<usize, FormatError> {
    if exists(
        connection,
        "SELECT EXISTS(SELECT 1 FROM notes WHERE usn < 0)
            OR EXISTS(SELECT 1 FROM cards WHERE usn < 0)
            OR EXISTS(SELECT 1 FROM revlog WHERE usn < 0)
            OR EXISTS(SELECT 1 FROM graves WHERE usn < 0)",
    )? {
        Ok(1)
    } else {
        Ok(0)
    }
}

#[expect(
    clippy::excessive_nesting,
    clippy::fn_params_excessive_bools,
    clippy::too_many_arguments,
    reason = "normalization planning mirrors the fixed write logic"
)]
pub(super) fn plan_deck_updates(
    connection: &Connection,
    with_scheduling: bool,
    with_deck_configs: bool,
    prune: bool,
    preserve_filtered: bool,
    used_decks: &BTreeSet<i64>,
) -> Result<usize, FormatError> {
    let mut count: usize = 0;
    if let Some(Value::Object(object)) = json_column(connection, "decks")? {
        for (_, deck) in &object {
            if !with_scheduling
                && ["lrnToday", "revToday", "newToday", "timeToday"]
                    .iter()
                    .any(|key| {
                        deck.get(*key) != Some(&serde_json::json!([0, 0]))
                    })
            {
                count = count.saturating_add(1);
            }
            let filtered = deck
                .get("dyn")
                .is_some_and(|value| value.as_i64().unwrap_or_default() != 0);
            if !preserve_filtered && filtered {
                count = count.saturating_add(1);
            }
            if !with_deck_configs
                && deck.get("conf").and_then(conf_id) != Some(1)
            {
                count = count.saturating_add(1);
            }
        }
        if prune && with_deck_configs {
            let expected = object
                .iter()
                .filter(|(key, _)| {
                    key.parse::<i64>().is_ok_and(|id| used_decks.contains(&id))
                })
                .filter_map(|(_, deck)| deck.get("conf").and_then(conf_id))
                .collect::<BTreeSet<_>>();
            let configured = json_column(connection, "dconf")?
                .and_then(|value| value.as_object().cloned())
                .unwrap_or_default()
                .keys()
                .filter_map(|key| key.parse::<i64>().ok())
                .collect::<BTreeSet<_>>();
            if configured != expected {
                count = count.saturating_add(1);
            }
        }
    }
    Ok(count)
}

pub(super) fn plan_deck_config_default(
    connection: &Connection,
    with_deck_configs: bool,
) -> Result<usize, FormatError> {
    if with_deck_configs {
        return Ok(0);
    }
    let default_config = ranki_storage::schema11_default_deck_config(0);
    let expected = serde_json::json!({"1": default_config});
    if json_column(connection, "dconf")?.as_ref() == Some(&expected) {
        Ok(0)
    } else {
        Ok(1)
    }
}

#[expect(
    clippy::excessive_nesting,
    reason = "normalization planning mirrors the fixed write logic"
)]
pub(super) fn plan_pruned_metadata(
    connection: &Connection,
    used_decks: &BTreeSet<i64>,
) -> Result<usize, FormatError> {
    let mut count: usize = 0;
    let used_models = ids_from(connection, "SELECT DISTINCT mid FROM notes")?;
    for (key, expected) in [("models", &used_models), ("decks", used_decks)] {
        if let Some(Value::Object(object)) = json_column(connection, key)? {
            let keys = object
                .keys()
                .filter_map(|key| key.parse::<i64>().ok())
                .collect::<BTreeSet<_>>();
            if keys != *expected {
                count = count.saturating_add(1);
            }
        }
    }
    for (table, ids) in [("notetypes", &used_models), ("decks", used_decks)] {
        if !table_exists(connection, table)? {
            continue;
        }
        let dirty = if ids.is_empty() {
            exists(
                connection,
                &format!("SELECT EXISTS(SELECT 1 FROM {table})"),
            )?
        } else {
            let mut statement = connection
                .prepare(&format!(
                    "SELECT EXISTS(SELECT 1 FROM {table} WHERE id NOT IN ({}))",
                    placeholders(ids.len())
                ))
                .map_err(db_error("cannot plan export normalization"))?;
            statement
                .query_row(params_from_iter(ids.iter().copied()), |row| {
                    row.get::<_, bool>(0)
                })
                .map_err(db_error("cannot plan export normalization"))?
        };
        if dirty {
            count = count.saturating_add(1);
        }
    }
    Ok(count)
}
