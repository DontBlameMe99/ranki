//! Note helpers for duplicate checks, text normalization and orphan cleanup.

use crate::anki;
use crate::col::parse_conf;
use crate::conn::backend;
use crate::decks::deck_list_from;
use crate::decks::deck_subtree_ids;
use crate::records;
use ranki_model::DuplicateScope;
use ranki_model::Id;
use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;
use serde_json::Value as Json;
use std::fmt::Write as _;
use std::str;

#[expect(
    clippy::too_many_arguments,
    reason = "the duplicate check needs both checksums, both field texts, and scope inputs"
)]
pub fn duplicate_exists(
    conn: &Connection,
    model_id: Id,
    checksum: i32,
    legacy_sum: i32,
    first_field: &str,
    legacy_first: &str,
    normalize_text: bool,
    scope: &DuplicateScope,
) -> Result<bool, StoreError> {
    let mut sql = String::from(
        "SELECT id, flds FROM notes WHERE (csum = ?1 OR csum = ?2)",
    );
    let mut parameters = vec![
        SqlValue::Integer(anki::csum_value(checksum)),
        SqlValue::Integer(anki::csum_value(legacy_sum)),
    ];
    if !scope.check_all_models {
        let _ = write!(sql, " AND mid = ?3");
        parameters.push(SqlValue::Integer(model_id));
    }

    let allowed_decks = if scope.use_deck {
        let Some(deck_id) = scope.deck_id else {
            return Ok(false);
        };
        if scope.check_children {
            let decks = deck_list_from(conn)?;
            let Some(name) = decks.iter().find(|deck| deck.id == deck_id)
            else {
                return Ok(false);
            };
            deck_subtree_ids(&decks, &name.name)
        } else {
            vec![deck_id]
        }
    } else {
        Vec::new()
    };

    let mut statement = conn.prepare(&sql).map_err(backend)?;
    let rows = statement
        .query_map(params_from_iter(parameters), |row| {
            Ok((row.get::<_, Id>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(backend)?;
    for row in rows {
        let (id, fields) = row.map_err(backend)?;
        let note_fields = anki::decode_fields(&fields);
        let other = note_fields.first().map_or("", String::as_str);
        let current = anki::strip_html_preserving_media_filenames_with(
            other,
            normalize_text,
        );
        if current != first_field
            && anki::legacy_field_text(other) != legacy_first
        {
            continue;
        }
        if scope.use_deck && !note_has_card_in(conn, id, &allowed_decks)? {
            continue;
        }
        return Ok(true);
    }
    Ok(false)
}

pub fn note_has_card_in(
    conn: &Connection,
    note_id: Id,
    deck_ids: &[Id],
) -> Result<bool, StoreError> {
    let mut statement = conn
        .prepare("SELECT did FROM cards WHERE nid = ?1")
        .map_err(backend)?;
    let rows = statement
        .query_map([note_id], |row| row.get::<_, Id>(0))
        .map_err(backend)?;
    for row in rows {
        if deck_ids.contains(&row.map_err(backend)?) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn delete_orphan_notes(
    conn: &Connection,
    note_ids: &[Id],
) -> Result<Vec<Id>, StoreError> {
    let mut deleted = Vec::new();
    for note_id in note_ids {
        let remaining: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM cards WHERE nid = ?1",
                [*note_id],
                |row| row.get(0),
            )
            .map_err(backend)?;
        if remaining == 0 {
            conn.execute("DELETE FROM notes WHERE id = ?1", [*note_id])
                .map_err(backend)?;
            deleted.push(*note_id);
        }
    }
    Ok(deleted)
}

/// Anki's `normalize_note_text` preference, enabled by default.
pub fn normalize_note_text(conn: &Connection) -> Result<bool, StoreError> {
    if records::table_exists(conn, "config")? {
        let raw: Option<Vec<u8>> = conn
            .query_row(
                "SELECT val FROM config WHERE key = 'normalize_note_text'",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)?;
        return Ok(raw
            .and_then(|value| serde_json::from_slice(&value).ok())
            .unwrap_or(true));
    }
    let col = records::read_col(conn)?;
    let config = parse_conf(&col.conf)?;
    Ok(config
        .get("normalize_note_text")
        .and_then(Json::as_bool)
        .unwrap_or(true))
}
