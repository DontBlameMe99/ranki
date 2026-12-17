use crate::Collection;
use crate::anki;
use crate::answers::write_card;
use crate::col::Graves;
use crate::col::col_stamp;
use crate::col::config_table_value;
use crate::col::parse_conf;
use crate::col::update_col;
use crate::col::write_graves;
use crate::col::write_modification;
use crate::conn::Query;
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
use ranki_model::DeckKind;
use ranki_model::DuplicateScope;
use ranki_model::Id;
use ranki_model::NewNote;
use ranki_model::Note;
use ranki_model::NoteModel;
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

type CardOrdinal = (Id, u16);

pub struct DuplicateCheck<'a> {
    pub model_id: Id,
    pub checksum: i32,
    pub legacy_sum: i32,
    pub first_field: &'a str,
    pub legacy_first: &'a str,
    pub normalize_text: bool,
    pub scope: &'a DuplicateScope,
}

impl DuplicateCheck<'_> {
    pub fn exists(&self, conn: &Connection) -> Result<bool, StoreError> {
        duplicate_exists(conn, self)
    }

    fn matches(&self, raw_first: &str) -> bool {
        let current = anki::strip_html_preserving_media_filenames_with(
            raw_first,
            self.normalize_text,
        );
        current == self.first_field
            || anki::legacy_field_text(raw_first) == self.legacy_first
    }
}

fn allowed_duplicate_decks(
    conn: &Connection,
    scope: &DuplicateScope,
) -> Result<Option<Vec<Id>>, StoreError> {
    let Some(deck) = scope.deck else {
        return Ok(Some(Vec::new()));
    };
    let Some(deck_id) = deck.id else {
        return Ok(None);
    };
    if !deck.children {
        return Ok(Some(vec![deck_id]));
    }
    let decks = deck_list_from(conn)?;
    let Some(deck) = decks.iter().find(|deck| deck.id == deck_id) else {
        return Ok(None);
    };
    Ok(Some(deck_subtree_ids(&decks, &deck.name)))
}

fn duplicate_exists(
    conn: &Connection,
    check: &DuplicateCheck<'_>,
) -> Result<bool, StoreError> {
    let allowed_decks = allowed_duplicate_decks(conn, check.scope)?;
    let Some(allowed) = allowed_decks else {
        return Ok(false);
    };
    let mut sql = String::from(
        "SELECT id, flds FROM notes WHERE (csum = ?1 OR csum = ?2)",
    );
    let mut parameters = vec![
        SqlValue::Integer(anki::csum_value(check.checksum)),
        SqlValue::Integer(anki::csum_value(check.legacy_sum)),
    ];
    if !check.scope.models {
        let _ = write!(sql, " AND mid = ?3");
        parameters.push(SqlValue::Integer(check.model_id));
    }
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
        if !check.matches(other) {
            continue;
        }
        if check.scope.deck.is_some() && !note_has_card_in(conn, id, &allowed)?
        {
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
    let deleted = Query::new(
        &format!(
            "SELECT id FROM notes WHERE id IN ({list}) AND NOT EXISTS \
             (SELECT 1 FROM cards WHERE cards.nid = notes.id)"
        ),
        params_from_iter(note_ids),
    )
    .fetch_all(conn, |row| row.get(0))?;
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
    Query::new("SELECT id FROM cards WHERE nid = ?1 ORDER BY id", [note_id])
        .fetch_all(conn, |row| row.get(0))
}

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

struct CardReshape<'a> {
    stored: &'a [(Id, u16)],
    expected: &'a [u16],
    deck_id: Id,
    modified: i64,
    usn: i32,
}

fn reshape_cards(
    transaction: &Transaction<'_>,
    note_id: Id,
    reshape: &CardReshape<'_>,
) -> Result<Vec<Id>, StoreError> {
    let removed = reshape
        .stored
        .iter()
        .filter(|(_, ordinal)| !reshape.expected.contains(ordinal))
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
    let added = reshape
        .expected
        .iter()
        .filter(|ordinal| {
            !reshape.stored.iter().any(|(_, kept)| kept == *ordinal)
        })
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
        records::NewCardRow {
            card_id,
            note_id,
            deck_id: reshape.deck_id,
            ordinal: i64::from(**ordinal),
            modified: reshape.modified,
            usn: reshape.usn,
            due,
        }
        .insert(transaction)?;
    }
    set_next_position(
        transaction,
        next_position
            .saturating_add(i64::try_from(added.len()).unwrap_or_default()),
    )?;
    Ok(removed)
}

pub fn normalize_note_text(conn: &Connection) -> Result<bool, StoreError> {
    if records::table_exists(conn, "config")? {
        return Ok(config_table_value(conn, "normalize_note_text")?
            .and_then(|value| value.as_bool())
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
    // Take the write lock before selecting, so no writer adds a card between selection and delete.
    pub fn remove_note(&mut self, note_id: Id) -> Result<Vec<Id>, StoreError> {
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

    pub fn card_ids_for_note(
        &self,
        note_id: Id,
    ) -> Result<Vec<Id>, StoreError> {
        select_card_ids(&self.conn, note_id)
    }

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
        if self.effective_decks()?.iter().any(|deck| {
            deck.id == note.deck_id && deck.kind == DeckKind::Filtered
        }) {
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
        Ok(!DuplicateCheck {
            model_id: note.model_id,
            checksum,
            legacy_sum,
            first_field: &stripped_first,
            legacy_first: &legacy_first,
            normalize_text,
            scope: &options.duplicate_scope,
        }
        .exists(&self.conn)?)
    }

    pub fn update_note_checked(
        &mut self,
        update: NoteUpdate<'_>,
    ) -> Result<(), StoreError> {
        self.write_note(update).map(drop)
    }

    fn prepare_note_draft<'a>(
        &self,
        update: &NoteUpdate<'a>,
    ) -> Result<NoteDraft<'a>, StoreError> {
        let note = update.note;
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
        if let Some(target) = update.deck_id
            && !self.deck_subtree(target)?.contains(&target)
        {
            return Err(StoreError::NotFound(format!("deck {target}")));
        }
        let normalize_text = normalize_note_text(&self.conn)?;
        let mut fields = note.fields.clone();
        for field in &mut fields {
            anki::normalize_field(field, normalize_text);
        }
        Ok(NoteDraft {
            note,
            model,
            fields,
            normalize_text,
        })
    }

    pub(crate) fn write_note(
        &mut self,
        update: NoteUpdate<'_>,
    ) -> Result<Vec<Id>, StoreError> {
        let draft = self.prepare_note_draft(&update)?;
        let transaction = self.conn.transaction().map_err(backend)?;
        let (current_modified, stored_model) =
            load_note_stamp(&transaction, update.note.id)?;
        if update
            .expected_modified
            .is_some_and(|expected| expected != current_modified)
        {
            return Err(invalid("note changed; read it again"));
        }
        let expected = draft.expected_ordinals();
        let stored = load_card_ordinals(&transaction, update.note.id)?;
        let stored_ordinals: Vec<u16> =
            stored.iter().map(|(_, ordinal)| *ordinal).collect();
        let model_changed = stored_model != update.note.model_id;
        let keeps_stored_cards = !draft.model.is_cloze()
            && expected
                .iter()
                .all(|ordinal| stored_ordinals.contains(ordinal));
        if !model_changed && !keeps_stored_cards && expected != stored_ordinals
        {
            return Err(invalid("editing would change the card set"));
        }
        let (modified, usn) =
            draft.write_row(&transaction, current_modified)?;
        if let Some(target) = update.deck_id {
            let moved = NoteDeckMove {
                target,
                modified,
                usn,
            };
            move_note_cards(&transaction, update.note.id, &moved)?;
        }
        let mut removed = Vec::new();
        if model_changed && expected != stored_ordinals {
            let deck = update
                .deck_id
                .or(first_card_deck(&transaction, update.note.id)?)
                .ok_or_else(|| invalid("no deck to add the new cards to"))?;
            let reshape = CardReshape {
                stored: &stored,
                expected: &expected,
                deck_id: deck,
                modified,
                usn,
            };
            removed = reshape_cards(&transaction, update.note.id, &reshape)?;
        }
        transaction.commit().map_err(backend)?;
        Ok(removed)
    }

    /// One transaction, a savepoint per card: a stale card keeps earlier writes and returns its error.
    pub fn update_cards(
        &mut self,
        cards: &[Card],
        now_secs: i64,
    ) -> Result<(), StoreError> {
        let transaction = self.conn.transaction().map_err(backend)?;
        update_cards_batch(transaction, cards, now_secs)
    }
}

#[derive(Clone, Copy)]
pub struct NoteUpdate<'a> {
    pub note: &'a Note,
    pub deck_id: Option<Id>,
    pub expected_modified: Option<i64>,
}

impl<'a> NoteUpdate<'a> {
    #[must_use]
    pub const fn new(
        note: &'a Note,
        deck_id: Option<Id>,
        expected_modified: Option<i64>,
    ) -> Self {
        Self {
            note,
            deck_id,
            expected_modified,
        }
    }

    #[must_use]
    pub const fn in_place(note: &'a Note) -> Self {
        Self {
            note,
            deck_id: None,
            expected_modified: None,
        }
    }
}

struct NoteDraft<'a> {
    note: &'a Note,
    model: NoteModel,
    fields: Vec<String>,
    normalize_text: bool,
}

impl NoteDraft<'_> {
    fn first(&self) -> &str {
        self.fields.first().map_or("", String::as_str)
    }

    fn sort_field(&self) -> String {
        anki::sort_field_with(
            &self.fields,
            usize::from(self.model.sort_field_index),
            self.normalize_text,
        )
    }

    fn checksum(&self) -> i32 {
        anki::checksum_with(self.first(), self.normalize_text)
    }

    fn expected_ordinals(&self) -> Vec<u16> {
        let mut expected = self.model.card_ordinals(&self.fields);
        expected.sort_unstable();
        expected
    }

    fn write_row(
        &self,
        transaction: &Transaction<'_>,
        current_modified: i64,
    ) -> Result<(i64, i32), StoreError> {
        let usn = update_col(transaction, false)?;
        let tags = tags::canonify(&self.note.tags, transaction, usn)?;
        let modified =
            anki::now_secs()?.max(current_modified.saturating_add(1));
        transaction
            .execute(
                "UPDATE notes SET mid = ?1, mod = ?2, usn = ?3, tags = ?4, flds = ?5, \
                 sfld = ?6, csum = ?7 WHERE id = ?8",
                params![
                    self.note.model_id,
                    modified,
                    usn,
                    anki::encode_tags(&tags),
                    anki::encode_fields(&self.fields),
                    self.sort_field(),
                    anki::csum_value(self.checksum()),
                    self.note.id,
                ],
            )
            .map_err(backend)?;
        Ok((modified, usn))
    }
}

fn load_note_stamp(
    transaction: &Transaction<'_>,
    note_id: Id,
) -> Result<(i64, Id), StoreError> {
    let stored: Option<(i64, Id)> = transaction
        .query_row(
            "SELECT mod, mid FROM notes WHERE id = ?1",
            [note_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(backend)?;
    stored.ok_or_else(|| StoreError::NotFound(format!("note {note_id}")))
}

fn load_card_ordinals(
    transaction: &Transaction<'_>,
    note_id: Id,
) -> Result<Vec<CardOrdinal>, StoreError> {
    let mut statement = transaction
        .prepare("SELECT id, ord FROM cards WHERE nid = ?1 ORDER BY ord")
        .map_err(backend)?;
    let rows = statement
        .query_map([note_id], |row| {
            Ok((row.get::<_, Id>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(backend)?;
    let mut stored = Vec::new();
    for row in rows {
        let (id, stored_ordinal) = row.map_err(backend)?;
        let ordinal = u16::try_from(stored_ordinal)
            .map_err(|_| invalid("card ordinal out of range"))?;
        stored.push((id, ordinal));
    }
    Ok(stored)
}

struct NoteDeckMove {
    target: Id,
    modified: i64,
    usn: i32,
}

fn move_note_cards(
    transaction: &Transaction<'_>,
    note_id: Id,
    moved: &NoteDeckMove,
) -> Result<(), StoreError> {
    let mut statement = transaction
        .prepare(&format!(
            "SELECT {} FROM cards WHERE nid = ?1",
            records::CARD_COLUMNS
        ))
        .map_err(backend)?;
    let rows = statement
        .query_map([note_id], records::card_from_row)
        .map_err(backend)?;
    let mut cards = Vec::new();
    for row in rows {
        cards.push(row.map_err(backend)?);
    }
    drop(statement);
    for mut card in cards {
        card.move_out_of_filtered_deck(moved.target);
        transaction
            .execute(
                "UPDATE cards SET did = ?1, due = ?2, queue = ?3, odue = ?4, \
                 odid = ?5, mod = ?6, usn = ?7 WHERE id = ?8",
                params![
                    card.deck_id,
                    card.due,
                    card.queue.code(),
                    card.original_due,
                    card.original_deck_id,
                    moved.modified,
                    moved.usn,
                    card.id,
                ],
            )
            .map_err(backend)?;
    }
    Ok(())
}

fn update_cards_batch(
    mut transaction: Transaction<'_>,
    cards: &[Card],
    now_secs: i64,
) -> Result<(), StoreError> {
    for card in cards {
        if let Err(error) =
            update_card_savepoint(&mut transaction, card, now_secs)
        {
            transaction.commit().map_err(backend)?;
            return Err(error);
        }
    }
    transaction.commit().map_err(backend)
}

fn update_card_savepoint(
    transaction: &mut Transaction<'_>,
    card: &Card,
    now_secs: i64,
) -> Result<(), StoreError> {
    let mut savepoint = transaction.savepoint().map_err(backend)?;
    match write_card(&savepoint, card, now_secs) {
        Ok(()) => savepoint.commit().map_err(backend),
        Err(error) => {
            savepoint.rollback().map_err(backend)?;
            savepoint.finish().map_err(backend)?;
            Err(error)
        }
    }
}
