//! Note helpers for duplicate checks, text normalization, orphan
//! cleanup and note edits.

use crate::Collection;
use crate::anki;
use crate::answers::write_card;
use crate::col::Graves;
use crate::col::col_stamp;
use crate::col::parse_conf;
use crate::col::update_col;
use crate::col::write_graves;
use crate::col::write_modification;
use crate::conn::backend;
use crate::conn::invalid;
use crate::decks::deck_list_from;
use crate::decks::deck_subtree_ids;
use crate::decks::delete_cards;
use crate::ids::fresh_id;
use crate::ids::placeholders;
use crate::queue;
use crate::records;
use crate::scheduling::next_position;
use crate::scheduling::set_next_position;
use crate::tags;
use ranki_model::AddNoteOptions;
use ranki_model::Card;
use ranki_model::DuplicateScope;
use ranki_model::Id;
use ranki_model::NewNote;
use ranki_model::Note;
use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::Transaction;
use rusqlite::TransactionBehavior;
use rusqlite::params;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;
use serde_json::Value as Json;
use std::collections::HashMap;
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

/// Every note type with the number of notes it has, leaving out types with
/// no notes.
///
/// # Errors
/// Returns an error when the notes cannot be read.
pub fn model_counts(
    conn: &Connection,
) -> Result<HashMap<Id, usize>, StoreError> {
    let mut statement = conn
        .prepare("SELECT mid, COUNT(*) FROM notes GROUP BY mid")
        .map_err(backend)?;
    let rows = statement
        .query_map([], |row| {
            let notes: i64 = row.get(1)?;
            Ok((row.get::<_, Id>(0)?, usize::try_from(notes).unwrap_or(0)))
        })
        .map_err(backend)?;
    rows.map(|row| row.map_err(backend)).collect()
}

pub fn delete_orphan_notes(
    conn: &Connection,
    note_ids: &[Id],
) -> Result<Vec<Id>, StoreError> {
    if note_ids.is_empty() {
        return Ok(Vec::new());
    }
    let list = placeholders(1, note_ids.len());
    let mut statement = conn
        .prepare(&format!(
            "SELECT id FROM notes WHERE id IN ({list}) AND NOT EXISTS \
             (SELECT 1 FROM cards WHERE cards.nid = notes.id)"
        ))
        .map_err(backend)?;
    let rows = statement
        .query_map(params_from_iter(note_ids), |row| row.get::<_, Id>(0))
        .map_err(backend)?;
    let deleted = rows.collect::<Result<Vec<_>, _>>().map_err(backend)?;
    drop(statement);
    if !deleted.is_empty() {
        let list = placeholders(1, deleted.len());
        conn.execute(
            &format!("DELETE FROM notes WHERE id IN ({list})"),
            params_from_iter(&deleted),
        )
        .map_err(backend)?;
    }
    Ok(deleted)
}

fn select_card_ids(
    conn: &Connection,
    note_id: Id,
) -> Result<Vec<Id>, StoreError> {
    let mut statement = conn
        .prepare("SELECT id FROM cards WHERE nid = ?1 ORDER BY id")
        .map_err(backend)?;
    let rows = statement
        .query_map([note_id], |row| row.get::<_, Id>(0))
        .map_err(backend)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(backend)
}

/// Deck of a note's first card, used when a write does not name one. A card
/// in a filtered deck names its home deck, so new cards do not land in the
/// filtered deck.
pub fn first_card_deck(
    conn: &Connection,
    note_id: Id,
) -> Result<Option<Id>, StoreError> {
    conn.query_row(
        "SELECT CASE WHEN odid != 0 THEN odid ELSE did END FROM cards \
         WHERE nid = ?1 LIMIT 1",
        [note_id],
        |row| row.get(0),
    )
    .optional()
    .map_err(backend)
}

/// Gives a note the cards its new note type asks for.
///
/// Cards keep their scheduling while their ordinal survives. Ordinals the new
/// type drops take their card and review log with them, and ordinals it adds
/// arrive at the end of the new-card queue.
#[expect(
    clippy::too_many_arguments,
    reason = "one call rewrites a note's cards under its new type"
)]
fn reshape_cards(
    transaction: &Transaction<'_>,
    note_id: Id,
    stored: &[(Id, u16)],
    expected: &[u16],
    deck_id: Id,
    modified: i64,
    usn: i32,
) -> Result<Vec<Id>, StoreError> {
    let removed = stored
        .iter()
        .filter(|(_, ordinal)| !expected.contains(ordinal))
        .map(|(id, _)| *id)
        .collect::<Vec<_>>();
    if !removed.is_empty() {
        delete_cards(transaction, &removed)?;
        let col = records::read_col(transaction)?;
        let stamp = col_stamp(&col)?;
        write_graves(
            transaction,
            &stamp,
            &Graves {
                cards: removed.clone(),
                notes: Vec::new(),
                decks: Vec::new(),
            },
        )?;
    }
    let added = expected
        .iter()
        .filter(|ordinal| !stored.iter().any(|(_, kept)| kept == *ordinal))
        .collect::<Vec<_>>();
    if added.is_empty() {
        return Ok(removed);
    }
    let next_position = next_position(transaction)?;
    for (offset, ordinal) in added.iter().enumerate() {
        let card_id = fresh_id(transaction, "cards")?;
        let due = queue::new_card_position(
            next_position,
            i64::try_from(offset).unwrap_or_default(),
            false,
        );
        transaction
            .execute(
                "INSERT INTO cards (id, nid, did, ord, mod, usn, type, queue, \
                 due, ivl, factor, reps, lapses, left, odue, odid, flags, \
                 data) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, 0, ?7, 0, 0, 0, 0, \
                 0, 0, 0, 0, ?8)",
                params![
                    card_id,
                    note_id,
                    deck_id,
                    **ordinal,
                    modified,
                    usn,
                    due,
                    format!("{{\"pos\":{due}}}"),
                ],
            )
            .map_err(backend)?;
    }
    set_next_position(
        transaction,
        next_position
            .saturating_add(i64::try_from(added.len()).unwrap_or_default()),
    )?;
    Ok(removed)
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

impl Collection {
    /// Returns the deck of the first card for a note, if it has one.
    ///
    /// # Errors
    /// Returns an error when the database cannot be read.
    pub fn note_deck_id(&self, note_id: Id) -> Result<Option<Id>, StoreError> {
        first_card_deck(&self.conn, note_id)
    }

    /// Removes a note, every card that belongs to it, and their review logs.
    ///
    /// One immediate transaction covers the selection, the cards, the note
    /// row, the collection stamp, and the sync graves. A failure leaves the
    /// note and all of its cards in place.
    ///
    /// # Errors
    /// Returns an error when the collection cannot be read or written.
    pub fn remove_note(&mut self, note_id: Id) -> Result<Vec<Id>, StoreError> {
        // Take the write lock before selecting, so another writer cannot add
        // a card between the selection and the delete.
        let transaction = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(backend)?;
        let card_ids = select_card_ids(&transaction, note_id)?;
        delete_cards(&transaction, &card_ids)?;
        let deleted_notes = delete_orphan_notes(&transaction, &[note_id])?;
        let col = records::read_col(&transaction)?;
        let stamp = col_stamp(&col)?;
        write_modification(&transaction, &stamp)?;
        write_graves(
            &transaction,
            &stamp,
            &Graves {
                cards: card_ids.clone(),
                notes: deleted_notes,
                decks: Vec::new(),
            },
        )?;
        transaction.commit().map_err(backend)?;
        Ok(card_ids)
    }

    /// Returns the ids of a note's cards, ordered by id.
    ///
    /// # Errors
    /// Returns an error when the database cannot be read.
    pub fn card_ids_for_note(
        &self,
        note_id: Id,
    ) -> Result<Vec<Id>, StoreError> {
        select_card_ids(&self.conn, note_id)
    }

    /// Reports whether a note could be added, without writing it.
    ///
    /// Mirrors the checks `add_note` runs before its write: the model and
    /// deck exist, the field count matches, the first field is not empty,
    /// and no duplicate sits in scope.
    ///
    /// # Errors
    /// Returns an error when the collection cannot be read.
    pub fn can_add_note(
        &self,
        note: &NewNote,
        options: &AddNoteOptions,
    ) -> Result<bool, StoreError> {
        let Some(model) = self
            .model_list()?
            .into_iter()
            .find(|model| model.id == note.model_id)
        else {
            return Ok(false);
        };
        if note.fields.is_empty() || note.fields.len() != model.fields.len() {
            return Ok(false);
        }
        if !self.deck_subtree(note.deck_id)?.contains(&note.deck_id) {
            return Ok(false);
        }
        let normalize_text = normalize_note_text(&self.conn)?;
        let mut fields = note.fields.clone();
        for field in &mut fields {
            anki::normalize_field(field, normalize_text);
        }
        let first = fields.first().map_or("", String::as_str);
        let stripped_first = anki::strip_html_preserving_media_filenames_with(
            first,
            normalize_text,
        );
        if stripped_first.trim().is_empty() {
            return Ok(false);
        }
        if options.allow_duplicate {
            return Ok(true);
        }
        let checksum = anki::checksum_with(first, normalize_text);
        let original_first = note.fields.first().map_or("", String::as_str);
        let legacy_sum = anki::legacy_checksum(original_first);
        let legacy_first = anki::legacy_field_text(original_first);
        Ok(!duplicate_exists(
            &self.conn,
            note.model_id,
            checksum,
            legacy_sum,
            &stripped_first,
            &legacy_first,
            normalize_text,
            &options.duplicate_scope,
        )?)
    }

    /// Replaces a note's fields, tags, and note type.
    ///
    /// Cards move only when `deck_id` is set. `expected_modified` rejects the
    /// write inside the transaction when another writer changed the note.
    ///
    /// # Errors
    /// Returns an error when the note or model is missing, the field count does
    /// not match the model, an edit under the same note type would change the
    /// card set, a supplied revision is stale, or the write fails.
    #[expect(
        clippy::too_many_arguments,
        reason = "the revision and deck move are independent write guards"
    )]
    pub fn update_note_checked(
        &mut self,
        note: &Note,
        deck_id: Option<Id>,
        expected_modified: Option<i64>,
    ) -> Result<(), StoreError> {
        self.write_note(note, deck_id, expected_modified).map(drop)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "note updates keep validation and writes in one transaction"
    )]
    #[expect(
        clippy::too_many_arguments,
        reason = "the revision and deck move are independent write guards"
    )]
    pub(crate) fn write_note(
        &mut self,
        note: &Note,
        deck_id: Option<Id>,
        expected_modified: Option<i64>,
    ) -> Result<Vec<Id>, StoreError> {
        let model = self
            .model_list()?
            .into_iter()
            .find(|model| model.id == note.model_id)
            .ok_or_else(|| {
                StoreError::NotFound(format!("model {}", note.model_id))
            })?;
        if note.fields.is_empty() || note.fields.len() != model.fields.len() {
            return Err(invalid("field count does not match model"));
        }
        if let Some(target) = deck_id
            && !self.deck_subtree(target)?.contains(&target)
        {
            return Err(StoreError::NotFound(format!("deck {target}")));
        }
        let normalize_text = normalize_note_text(&self.conn)?;
        let mut fields = note.fields.clone();
        for field in &mut fields {
            anki::normalize_field(field, normalize_text);
        }
        let first = fields.first().map_or("", String::as_str);
        let transaction = self.conn.transaction().map_err(backend)?;
        let stored: Option<(i64, Id)> = transaction
            .query_row(
                "SELECT mod, mid FROM notes WHERE id = ?1",
                [note.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(backend)?;
        let Some((current_modified, stored_model)) = stored else {
            return Err(StoreError::NotFound(format!("note {}", note.id)));
        };
        if expected_modified
            .is_some_and(|expected| expected != current_modified)
        {
            return Err(invalid("note changed; read it again"));
        }
        let mut expected = model.card_ordinals(&fields);
        expected.sort_unstable();
        let mut statement = transaction
            .prepare("SELECT id, ord FROM cards WHERE nid = ?1 ORDER BY ord")
            .map_err(backend)?;
        let rows = statement
            .query_map([note.id], |row| {
                Ok((row.get::<_, Id>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(backend)?;
        let mut stored = Vec::new();
        for row in rows {
            let (id, ordinal) = row.map_err(backend)?;
            stored.push((
                id,
                u16::try_from(ordinal)
                    .map_err(|_| invalid("card ordinal out of range"))?,
            ));
        }
        drop(statement);
        let model_changed = stored_model != note.model_id;
        let stored_ordinals: Vec<u16> =
            stored.iter().map(|(_, ordinal)| *ordinal).collect();
        // Legacy rows for guarded templates stay valid during edits.
        let keeps_stored_cards = !model.is_cloze()
            && expected
                .iter()
                .all(|ordinal| stored_ordinals.contains(ordinal));
        if !model_changed && !keeps_stored_cards && expected != stored_ordinals
        {
            return Err(invalid("editing would change the card set"));
        }
        let usn = update_col(&transaction, false)?;
        let tags = tags::canonify(&note.tags, &transaction, usn)?;
        let modified =
            anki::now_secs()?.max(current_modified.saturating_add(1));
        let sort_field = anki::sort_field_with(
            &fields,
            usize::from(model.sort_field_index),
            normalize_text,
        );
        let checksum = anki::checksum_with(first, normalize_text);
        transaction
            .execute(
                "UPDATE notes SET mid = ?1, mod = ?2, usn = ?3, tags = ?4, flds = ?5, \
                 sfld = ?6, csum = ?7 WHERE id = ?8",
                params![
                    note.model_id,
                    modified,
                    usn,
                    anki::encode_tags(&tags),
                    anki::encode_fields(&fields),
                    sort_field,
                    anki::csum_value(checksum),
                    note.id,
                ],
            )
            .map_err(backend)?;
        if let Some(target) = deck_id {
            transaction
                .execute(
                    "UPDATE cards SET did = ?1, mod = ?2, usn = ?3 WHERE nid = ?4",
                    params![target, modified, usn, note.id],
                )
                .map_err(backend)?;
        }
        let mut removed = Vec::new();
        if model_changed && expected != stored_ordinals {
            let Some(deck) =
                deck_id.or(first_card_deck(&transaction, note.id)?)
            else {
                return Err(invalid("no deck to add the new cards to"));
            };
            removed = reshape_cards(
                &transaction,
                note.id,
                &stored,
                &expected,
                deck,
                modified,
                usn,
            )?;
        }
        transaction.commit().map_err(backend)?;
        Ok(removed)
    }

    /// Updates every card in one transaction. Each card uses a savepoint, so a
    /// failed stale or modification check keeps writes made for earlier cards
    /// and returns that error.
    ///
    /// # Errors
    ///
    /// Returns the first card error. Cards before it stay committed.
    pub fn update_cards(
        &mut self,
        cards: &[Card],
        now_secs: i64,
    ) -> Result<(), StoreError> {
        let mut transaction = self.conn.transaction().map_err(backend)?;
        for card in cards {
            let mut savepoint = transaction.savepoint().map_err(backend)?;
            match write_card(&savepoint, card, now_secs) {
                Ok(()) => savepoint.commit().map_err(backend)?,
                Err(error) => {
                    savepoint.rollback().map_err(backend)?;
                    savepoint.finish().map_err(backend)?;
                    transaction.commit().map_err(backend)?;
                    return Err(error);
                }
            }
        }
        transaction.commit().map_err(backend)
    }
}
