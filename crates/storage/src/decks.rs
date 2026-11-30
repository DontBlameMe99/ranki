//! Deck queries, hierarchy helpers and the plans that rename or remove decks.

use crate::HOME_DECK_SQL;
use crate::TRUE_DUE_SQL;
use crate::anki;
use crate::col::ColStamp;
use crate::col::uses_deck_table;
use crate::conn::backend;
use crate::conn::invalid;
use crate::ids::placeholders;
use crate::records;
use ranki_model::Deck;
use ranki_model::DeckStats;
use ranki_model::Id;
use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::params;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;
use serde_json::Value as Json;
use serde_json::json;
use std::collections::HashMap;
use std::collections::HashSet;
use std::str;

pub type Counts = (Option<i64>, Option<i64>, Option<i64>, i64);

pub type DeckRenames = Vec<(Id, String)>;

pub type CardsAndNotes = (Vec<Id>, Vec<Id>);

pub fn deck_list_from(conn: &Connection) -> Result<Vec<Deck>, StoreError> {
    let col = records::read_col(conn)?;
    if uses_deck_table(conn, &col)? {
        return records::decks_from_tables(conn);
    }
    records::decks_from_json(&col.decks)
}

/// Counts cards due at `now_secs` per deck id in one grouped query.
pub fn deck_card_counts(
    conn: &Connection,
    today: i64,
    learn_cutoff: i64,
) -> Result<HashMap<Id, DeckStats>, StoreError> {
    let mut statement = conn
        .prepare(&format!(
            "SELECT {HOME_DECK_SQL}, SUM(CASE WHEN c.queue = 0 THEN 1 ELSE 0 END), \
             SUM(CASE WHEN (c.queue = 1 AND {TRUE_DUE_SQL} <= ?1) OR (c.queue = 3 AND {TRUE_DUE_SQL} <= ?2) THEN 1 ELSE 0 END), \
             SUM(CASE WHEN c.queue = 2 AND {TRUE_DUE_SQL} <= ?2 THEN 1 ELSE 0 END), COUNT(*) FROM cards c GROUP BY \
             {HOME_DECK_SQL}",
        ))
        .map_err(backend)?;
    let rows = statement
        .query_map(params![learn_cutoff, today], |row| {
            Ok((
                row.get::<_, Id>(0)?,
                (row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?),
            ))
        })
        .map_err(backend)?;
    let mut counts = HashMap::new();
    for row in rows {
        let (id, tally) = row.map_err(backend)?;
        let _ = counts.insert(id, stats_from_counts(tally));
    }
    Ok(counts)
}

/// Adds one deck's counts to the deck and each id in `ids`.
pub fn add_deck_totals(
    totals: &mut HashMap<Id, DeckStats>,
    ids: &[Id],
    subdeck: DeckStats,
) {
    for id in ids {
        add_deck_stats(totals.entry(*id).or_default(), subdeck);
    }
}

/// Ids of a deck followed by each ancestor deck that is named in the map.
pub fn deck_and_ancestor_ids(
    deck: &Deck,
    ids_by_name: &HashMap<&str, Id>,
) -> Vec<Id> {
    let mut ids = vec![deck.id];
    for (index, _) in deck.name.char_indices() {
        if !deck
            .name
            .get(index..)
            .is_some_and(|tail| tail.starts_with("::"))
        {
            continue;
        }
        let Some(&ancestor) = ids_by_name.get(&deck.name[..index]) else {
            continue;
        };
        ids.push(ancestor);
    }
    ids
}

pub const fn add_deck_stats(total: &mut DeckStats, counts: DeckStats) {
    total.new_cards = total.new_cards.saturating_add(counts.new_cards);
    total.learning_cards =
        total.learning_cards.saturating_add(counts.learning_cards);
    total.review_cards = total.review_cards.saturating_add(counts.review_cards);
    total.total_cards = total.total_cards.saturating_add(counts.total_cards);
}

pub fn record_forecast_count(counts: &mut [usize], offset: usize, count: i64) {
    if let Some(slot) = counts.get_mut(offset) {
        *slot = usize::try_from(count).unwrap_or(usize::MAX);
    }
}

pub fn stats_from_counts(counts: Counts) -> DeckStats {
    DeckStats {
        new_cards: usize::try_from(counts.0.unwrap_or_default())
            .unwrap_or_default(),
        learning_cards: usize::try_from(counts.1.unwrap_or_default())
            .unwrap_or_default(),
        review_cards: usize::try_from(counts.2.unwrap_or_default())
            .unwrap_or_default(),
        total_cards: usize::try_from(counts.3).unwrap_or_default(),
    }
}

/// Ids of a deck and its subdecks, in deck-list order.
pub fn deck_subtree_ids(decks: &[Deck], root_name: &str) -> Vec<Id> {
    let Some(root) = decks.iter().find(|deck| deck.name == root_name) else {
        return Vec::new();
    };
    let prefix = format!("{}::", root.name);
    decks
        .iter()
        .filter(|deck| deck.id == root.id || deck.name.starts_with(&prefix))
        .map(|deck| deck.id)
        .collect()
}

/// Names of every deck needed for `name`, with the id of existing decks.
///
/// Existing ancestors keep their stored spelling, so `alpha::Beta` joins an
/// existing `Alpha` instead of creating a second parent.
pub fn deck_creation_plan(
    decks: &[Deck],
    name: &str,
) -> Vec<(String, Option<Id>)> {
    let mut canonical = String::new();
    let mut plan = Vec::new();
    for part in name.split("::") {
        let candidate = if canonical.is_empty() {
            part.to_owned()
        } else {
            format!("{canonical}::{part}")
        };
        if let Some(existing) = decks
            .iter()
            .find(|deck| deck.name.eq_ignore_ascii_case(&candidate))
        {
            canonical.clone_from(&existing.name);
            plan.push((canonical.clone(), Some(existing.id)));
        } else {
            canonical = candidate;
            plan.push((canonical.clone(), None));
        }
    }
    plan
}

pub fn validate_deck_name(name: &str) -> Result<&str, StoreError> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.split("::").any(|part| part.trim().is_empty())
    {
        Err(invalid("invalid deck name"))
    } else {
        Ok(trimmed)
    }
}

pub fn sql_params(ids: &[Id]) -> Vec<SqlValue> {
    ids.iter().copied().map(SqlValue::Integer).collect()
}

pub fn cards_in_decks(
    conn: &Connection,
    deck_ids: &[Id],
) -> Result<CardsAndNotes, StoreError> {
    if deck_ids.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let list = placeholders(1, deck_ids.len());
    let mut statement = conn
        .prepare(&format!("SELECT id, nid FROM cards WHERE did IN ({list})"))
        .map_err(backend)?;
    let rows = statement
        .query_map(params_from_iter(sql_params(deck_ids)), |row| {
            Ok((row.get::<_, Id>(0)?, row.get::<_, Id>(1)?))
        })
        .map_err(backend)?;
    let mut cards = Vec::new();
    let mut notes = Vec::new();
    for row in rows {
        let (card_id, note_id) = row.map_err(backend)?;
        cards.push(card_id);
        if !notes.contains(&note_id) {
            notes.push(note_id);
        }
    }
    Ok((cards, notes))
}

pub fn delete_cards(
    conn: &Connection,
    card_ids: &[Id],
) -> Result<(), StoreError> {
    if card_ids.is_empty() {
        return Ok(());
    }
    let list = placeholders(1, card_ids.len());
    conn.execute(
        &format!("DELETE FROM revlog WHERE cid IN ({list})"),
        params_from_iter(sql_params(card_ids)),
    )
    .map_err(backend)?;
    conn.execute(
        &format!("DELETE FROM cards WHERE id IN ({list})"),
        params_from_iter(sql_params(card_ids)),
    )
    .map_err(backend)?;
    Ok(())
}

pub fn reset_original_decks(
    conn: &Connection,
    deck_ids: &[Id],
) -> Result<(), StoreError> {
    if deck_ids.is_empty() {
        return Ok(());
    }
    let list = placeholders(1, deck_ids.len());
    conn.execute(
        &format!("UPDATE cards SET odid = 0 WHERE odid IN ({list})"),
        params_from_iter(sql_params(deck_ids)),
    )
    .map(|_| ())
    .map_err(backend)
}

pub fn delete_from_deck_table(
    conn: &Connection,
    deck_ids: &[Id],
) -> Result<(), StoreError> {
    if deck_ids.is_empty() {
        return Ok(());
    }
    let list = placeholders(1, deck_ids.len());
    conn.execute(
        &format!("DELETE FROM decks WHERE id IN ({list})"),
        params_from_iter(sql_params(deck_ids)),
    )
    .map(|_| ())
    .map_err(backend)
}

pub fn decks_json_without(
    json: &str,
    ids: &[Id],
) -> Result<String, StoreError> {
    let mut value: Json = serde_json::from_str(json)
        .map_err(|error| invalid(error.to_string()))?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| invalid("decks is not an object"))?;
    for id in ids {
        object.remove(&id.to_string());
    }
    serde_json::to_string(&value).map_err(|error| invalid(error.to_string()))
}

pub fn renamed_decks_json(
    json: &str,
    changes: &DeckRenames,
    stamp: &ColStamp,
) -> Result<String, StoreError> {
    let mut value: Json = serde_json::from_str(json)
        .map_err(|error| invalid(error.to_string()))?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| invalid("decks is not an object"))?;
    for (deck_id, deck_name) in changes {
        let key = deck_id.to_string();
        let entry = object.get_mut(&key).ok_or_else(|| {
            StoreError::NotFound(format!(
                "deck {deck_id} missing from col.decks"
            ))
        })?;
        let fields = entry
            .as_object_mut()
            .ok_or_else(|| invalid("deck entry is not an object"))?;
        fields.insert("name".into(), json!(deck_name));
        fields.insert("usn".into(), json!(stamp.usn));
        fields.insert("mod".into(), json!(stamp.now_secs));
    }
    serde_json::to_string(&value).map_err(|error| invalid(error.to_string()))
}

pub fn rename_in_deck_table(
    conn: &Connection,
    changes: &DeckRenames,
    stamp: &ColStamp,
) -> Result<(), StoreError> {
    for (deck_id, deck_name) in changes {
        let updated = conn
            .execute(
                "UPDATE decks SET name = ?1, mtime_secs = ?2, usn = ?3 WHERE id = ?4",
                params![
                    anki::encode_deck_name(deck_name),
                    stamp.now_secs,
                    stamp.usn,
                    deck_id,
                ],
            )
            .map_err(backend)?;
        if updated == 0 {
            return Err(StoreError::NotFound(format!("deck {deck_id}")));
        }
    }
    Ok(())
}

pub fn rename_plan(
    decks: &[Deck],
    id: Id,
    new_name: &str,
) -> Result<DeckRenames, StoreError> {
    let root = decks
        .iter()
        .find(|deck| deck.id == id)
        .ok_or_else(|| StoreError::NotFound(format!("deck {id}")))?;
    let prefix = format!("{}::", root.name);
    let mut changes = Vec::with_capacity(decks.len());
    for deck in decks {
        if deck.id == id {
            changes.push((deck.id, new_name.to_owned()));
        } else if let Some(suffix) = deck.name.strip_prefix(&prefix) {
            changes.push((deck.id, format!("{new_name}::{suffix}")));
        }
    }
    let mut seen: HashSet<String> = HashSet::with_capacity(decks.len());
    for deck in decks {
        let name = changes
            .iter()
            .find(|(changed_id, _)| *changed_id == deck.id)
            .map_or(deck.name.as_str(), |(_, name)| name.as_str());
        if !seen.insert(name.to_ascii_lowercase()) {
            return Err(invalid(format!("deck already exists: {name}")));
        }
    }
    Ok(changes)
}
