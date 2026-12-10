//! Rewriting an export snapshot into Anki's canonical form.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;
use serde_json::Value;

use crate::FormatError;
use crate::error::db_error;
use crate::error::json_error;
use crate::package::sql::ids_from;
use crate::package::sql::placeholders;
use crate::package::sql::table_exists;

fn canonical_tags(tags: &str) -> String {
    let kept = tags
        .split_whitespace()
        .filter(|tag| {
            !tag.eq_ignore_ascii_case("marked")
                && !tag.eq_ignore_ascii_case("leech")
        })
        .collect::<Vec<_>>()
        .join(" ");
    if kept.is_empty() {
        String::new()
    } else {
        format!(" {kept} ")
    }
}

fn conf_id(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|text| text.parse::<i64>().ok()))
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the two export choices map directly onto CLI flags"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "connection, three export choices, and filtering mode are separate inputs"
)]
pub fn apply_normalization(
    connection: &Connection,
    with_scheduling: bool,
    with_deck_configs: bool,
    prune: bool,
    preserve_filtered: bool,
) -> Result<(), FormatError> {
    let transaction = connection
        .unchecked_transaction()
        .map_err(db_error("cannot start export normalization"))?;
    transaction
        .execute_batch(
            "DELETE FROM graves;
             DELETE FROM cards WHERE nid NOT IN (SELECT id FROM notes);
             DELETE FROM revlog WHERE cid NOT IN (SELECT id FROM cards);",
        )
        .map_err(db_error("cannot remove unused export records"))?;
    if !with_scheduling {
        transaction
            .execute_batch(
                "DELETE FROM revlog;
                 UPDATE cards SET did = odid WHERE odid != 0;
                 UPDATE cards SET type = 0, queue = 0,
                     due = (
                         SELECT ordered.position - 1
                         FROM (SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS position FROM cards) AS ordered
                         WHERE ordered.id = cards.id
                     ),
                     ivl = 0, factor = 0, reps = 0, lapses = 0, left = 0,
                     odid = 0, odue = 0, flags = 0, data = '';",
            )
            .map_err(db_error("cannot reset exported scheduling"))?;
        remove_system_tags(&transaction)?;
    }
    let (filtered, decks_state) = normalize_decks(
        &transaction,
        with_scheduling,
        with_deck_configs,
        preserve_filtered,
    )?;
    if !preserve_filtered && with_scheduling && !filtered.is_empty() {
        let list = placeholders(filtered.len());
        transaction
            .execute(
                &format!(
                    "UPDATE cards SET
                        due = CASE WHEN odue > 0 THEN odue ELSE due END,
                        odid = 0, odue = 0
                     WHERE did IN ({list})"
                ),
                rusqlite::params_from_iter(filtered.iter().copied()),
            )
            .map_err(db_error("cannot restore cards from filtered decks"))?;
    }
    if prune {
        prune_metadata(&transaction, with_deck_configs, decks_state)?;
    } else if !with_deck_configs {
        let mut configs = BTreeMap::new();
        configs.insert(
            "1".to_owned(),
            ranki_storage::schema11_default_deck_config(0),
        );
        transaction
            .execute(
                "UPDATE col SET dconf = ?1 WHERE id = 1",
                params![
                    serde_json::to_string(&configs)
                        .map_err(json_error("cannot encode deck configs"))?
                ],
            )
            .map_err(db_error("cannot clear exported deck configs"))?;
    }
    transaction
        .commit()
        .map_err(db_error("cannot commit export normalization"))
}

fn remove_system_tags(connection: &Connection) -> Result<(), FormatError> {
    let mut statement = connection
        .prepare("SELECT id, tags FROM notes")
        .map_err(db_error("cannot read exported tags"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(db_error("cannot read exported tags"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error("cannot read exported tags"))?;
    drop(statement);
    let mut update = connection
        .prepare("UPDATE notes SET tags = ?1 WHERE id = ?2")
        .map_err(db_error("cannot write exported tags"))?;
    for (id, tags) in rows {
        let normalized_tags = canonical_tags(&tags);
        if normalized_tags != tags {
            update
                .execute(params![normalized_tags, id])
                .map_err(db_error("cannot write exported tags"))?;
        }
    }
    Ok(())
}

/// The parsed decks document from normalization and the text now in
/// `col`, threaded into pruning so the document parses once per export.
type DecksState = Option<(Value, String)>;

#[expect(
    clippy::excessive_nesting,
    reason = "deck metadata handling is clearer inline"
)]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the two export choices map directly onto CLI flags"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "connection and three export choices are separate inputs"
)]
fn normalize_decks(
    connection: &Connection,
    with_scheduling: bool,
    with_deck_configs: bool,
    preserve_filtered: bool,
) -> Result<(Vec<i64>, DecksState), FormatError> {
    let stored: Option<String> = connection
        .query_row("SELECT decks FROM col WHERE id = 1", [], |row| row.get(0))
        .optional()
        .map_err(db_error("cannot read exported decks"))?;
    let Some(decks_json) = stored.filter(|value| !value.trim().is_empty())
    else {
        return Ok((Vec::new(), None));
    };
    let Ok(mut value) = serde_json::from_str::<Value>(&decks_json) else {
        return Ok((Vec::new(), None));
    };
    let mut filtered = Vec::new();
    if let Some(object) = value.as_object_mut() {
        for (key, entry) in object.iter_mut() {
            let is_filtered = entry
                .get("dyn")
                .is_some_and(|value| value.as_i64().unwrap_or_default() != 0);
            if !with_scheduling && let Some(deck) = entry.as_object_mut() {
                for key in ["lrnToday", "revToday", "newToday", "timeToday"] {
                    let _ =
                        deck.insert(key.to_owned(), serde_json::json!([0, 0]));
                }
            }
            if !is_filtered || preserve_filtered {
                continue;
            }
            if let Ok(id) = key.parse::<i64>() {
                filtered.push(id);
            }
            if let Some(filtered) = entry.as_object_mut() {
                let _ = filtered.insert("dyn".to_owned(), Value::from(0));
                for key in ["lrnToday", "revToday", "newToday", "timeToday"] {
                    let _ = filtered
                        .insert(key.to_owned(), serde_json::json!([0, 0]));
                }
                let _ = filtered.insert("extendNew".to_owned(), Value::from(0));
                let _ = filtered.insert("extendRev".to_owned(), Value::from(0));
                if with_deck_configs
                    && filtered.get("conf").and_then(conf_id).is_none()
                {
                    let _ = filtered.insert("conf".to_owned(), Value::from(1));
                }
            }
        }
        if !with_deck_configs {
            for entry in object.values_mut() {
                if let Some(deck) = entry.as_object_mut() {
                    let _ = deck.insert("conf".to_owned(), Value::from(1));
                }
            }
        }
    }
    let encoded = serde_json::to_string(&value)
        .map_err(json_error("cannot write exported decks"))?;
    if encoded != decks_json {
        connection
            .execute(
                "UPDATE col SET decks = ?1 WHERE id = 1",
                params![encoded.as_str()],
            )
            .map_err(db_error("cannot write exported decks"))?;
        return Ok((filtered, Some((value, encoded))));
    }
    Ok((filtered, Some((value, decks_json))))
}

fn prune_metadata(
    connection: &Connection,
    with_deck_configs: bool,
    decks_state: DecksState,
) -> Result<(), FormatError> {
    let used_models = ids_from(connection, "SELECT DISTINCT mid FROM notes")?;
    let used_decks = ids_from(connection, "SELECT DISTINCT did FROM cards")?;
    let used_original = ids_from(
        connection,
        "SELECT DISTINCT odid FROM cards WHERE odid != 0",
    )?;
    let mut decks = used_decks.clone();
    decks.extend(used_original);
    let names: BTreeMap<i64, String> = decks_state
        .as_ref()
        .and_then(|(value, _)| value.as_object())
        .map(|object| {
            object
                .iter()
                .filter_map(|(id, deck)| {
                    let deck_id = id.parse::<i64>().ok()?;
                    let name = deck.get("name")?.as_str()?.to_owned();
                    Some((deck_id, name))
                })
                .collect()
        })
        .unwrap_or_default();
    let by_name: BTreeMap<String, i64> =
        names.iter().map(|(id, name)| (name.clone(), *id)).collect();
    for deck in used_decks.iter().copied().collect::<Vec<_>>() {
        add_parent_decks(&mut decks, &names, &by_name, deck);
    }
    let mut decks_state = decks_state;
    let retained_configs =
        prune_decks_value(connection, &mut decks_state, &decks)?;
    prune_json_ids(connection, "models", &used_models)?;
    let configs = if with_deck_configs {
        retained_configs
    } else {
        BTreeSet::from([1_i64])
    };
    prune_json_ids(connection, "dconf", &configs)?;
    if !with_deck_configs {
        let mut defaults = BTreeMap::new();
        defaults.insert(
            "1".to_owned(),
            ranki_storage::schema11_default_deck_config(0),
        );
        connection
            .execute(
                "UPDATE col SET dconf = ?1 WHERE id = 1",
                params![
                    serde_json::to_string(&defaults)
                        .map_err(json_error("cannot encode deck configs"))?
                ],
            )
            .map_err(db_error("cannot reset exported deck configs"))?;
    }
    if table_exists(connection, "notetypes")? {
        let list = placeholders(used_models.len());
        connection
            .execute(
                &format!("DELETE FROM notetypes WHERE id NOT IN ({list})"),
                rusqlite::params_from_iter(used_models.iter().copied()),
            )
            .map_err(db_error("cannot prune exported note types"))?;
        connection
            .execute_batch(
                "DELETE FROM fields WHERE ntid NOT IN (SELECT id FROM notetypes);
                 DELETE FROM templates WHERE ntid NOT IN (SELECT id FROM notetypes);",
            )
            .map_err(db_error("cannot prune exported note type fields"))?;
    }
    if table_exists(connection, "decks")? && !decks.is_empty() {
        let list = placeholders(decks.len());
        connection
            .execute(
                &format!("DELETE FROM decks WHERE id NOT IN ({list})"),
                rusqlite::params_from_iter(decks.iter().copied()),
            )
            .map_err(db_error("cannot prune exported decks"))?;
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "the deck sets, lookup maps, and starting deck are separate inputs"
)]
fn add_parent_decks(
    decks: &mut BTreeSet<i64>,
    names: &BTreeMap<i64, String>,
    by_name: &BTreeMap<String, i64>,
    deck_id: i64,
) {
    let Some(name) = names.get(&deck_id) else {
        return;
    };
    let mut parts = name.split("::").collect::<Vec<_>>();
    while parts.len() > 1 {
        parts.pop();
        let parent = parts.join("::");
        if let Some(id) = by_name.get(&parent) {
            let _ = decks.insert(*id);
        }
    }
}

/// Prunes the threaded decks document to `decks`, writes it back when
/// it changed, and returns the deck-config ids the retained decks use.
fn prune_decks_value(
    connection: &Connection,
    decks_state: &mut DecksState,
    decks: &BTreeSet<i64>,
) -> Result<BTreeSet<i64>, FormatError> {
    let Some((value, text)) = decks_state else {
        return Ok(BTreeSet::new());
    };
    if let Some(object) = value.as_object_mut() {
        object.retain(|id, _| {
            id.parse::<i64>().is_ok_and(|value| decks.contains(&value))
        });
    }
    let encoded = serde_json::to_string(value)
        .map_err(json_error("cannot write exported metadata"))?;
    if encoded != *text {
        connection
            .execute("UPDATE col SET decks = ?1 WHERE id = 1", params![encoded])
            .map_err(db_error("cannot write exported metadata"))?;
    }
    Ok(value
        .as_object()
        .map(|object| {
            object
                .values()
                .filter_map(|deck| deck.get("conf").and_then(conf_id))
                .collect()
        })
        .unwrap_or_default())
}

fn prune_json_ids(
    connection: &Connection,
    key: &str,
    ids: &BTreeSet<i64>,
) -> Result<(), FormatError> {
    let stored: Option<String> = connection
        .query_row(&format!("SELECT {key} FROM col WHERE id = 1"), [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(db_error("cannot read exported metadata"))?;
    let Some(json_text) = stored.filter(|value| !value.trim().is_empty())
    else {
        return Ok(());
    };
    let Ok(mut value) = serde_json::from_str::<Value>(&json_text) else {
        return Ok(());
    };
    let Some(object) = value.as_object_mut() else {
        return Ok(());
    };
    object.retain(|id, _| {
        id.parse::<i64>().is_ok_and(|value| ids.contains(&value))
    });
    let encoded = serde_json::to_string(&value)
        .map_err(json_error("cannot write exported metadata"))?;
    if encoded != json_text {
        connection
            .execute(
                &format!("UPDATE col SET {key} = ?1 WHERE id = 1"),
                params![encoded],
            )
            .map_err(db_error("cannot write exported metadata"))?;
    }
    Ok(())
}
