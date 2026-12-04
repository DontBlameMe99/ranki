//! Removing cards so they can be put back, and putting them back.

use ranki_model::Card;
use ranki_model::Id;
use ranki_model::Note;
use ranki_model::RemovedCards;
use ranki_model::RevLog;
use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::params;
use rusqlite::params_from_iter;

use crate::anki;
use crate::col::col_stamp;
use crate::col::update_col;
use crate::col::write_col_metadata;
use crate::conn::backend;
use crate::decks::delete_cards;
use crate::decks::sql_params;
use crate::ids::placeholders;
use crate::notes::delete_orphan_notes;
use crate::records;

/// Deletes `cards` and the notes left without cards, returning what it deleted.
///
/// The caller writes the graves and the collection stamps in the same
/// transaction.
pub fn take_removed(
    conn: &Connection,
    cards: &[Card],
) -> Result<RemovedCards, StoreError> {
    let card_ids = cards.iter().map(|card| card.id).collect::<Vec<_>>();
    let logs = revlogs_for(conn, &card_ids)?;
    let mut note_ids: Vec<Id> = Vec::new();
    for card in cards {
        if !note_ids.contains(&card.note_id) {
            note_ids.push(card.note_id);
        }
    }
    let notes = notes_by_ids(conn, &note_ids)?;
    delete_cards(conn, &card_ids)?;
    let deleted = delete_orphan_notes(conn, &note_ids)?;
    Ok(RemovedCards {
        cards: cards.to_vec(),
        notes: notes
            .into_iter()
            .filter(|note| deleted.contains(&note.id))
            .collect(),
        logs,
    })
}

/// Puts back the cards, notes, and review logs of a removal, and drops the
/// graves it wrote.
///
/// A note the collection still holds is left as it is.
pub fn restore_removed(
    conn: &Connection,
    removed: &RemovedCards,
) -> Result<(), StoreError> {
    if removed.cards.is_empty() {
        return Ok(());
    }
    let usn = update_col(conn, false)?;
    insert_notes(conn, &removed.notes, usn)?;
    insert_cards(conn, &removed.cards, usn)?;
    insert_logs(conn, &removed.logs, usn)?;
    drop_graves(conn, &removed.cards, &removed.notes)?;
    let col = records::read_col(conn)?;
    let stamp = col_stamp(&col)?;
    write_col_metadata(conn, &stamp, None)
}

/// Inserts each note, keeping a note the collection still holds.
fn insert_notes(
    conn: &Connection,
    notes: &[Note],
    usn: i32,
) -> Result<(), StoreError> {
    let mut insert = conn
        .prepare_cached(
            "INSERT OR IGNORE INTO notes (id, guid, mid, mod, usn, tags, flds, \
             sfld, csum, flags, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, \
             ?9, ?10, ?11)",
        )
        .map_err(backend)?;
    for note in notes {
        insert
            .execute(params![
                note.id,
                note.guid,
                note.model_id,
                note.modified,
                usn,
                anki::encode_tags(&note.tags),
                anki::encode_fields(&note.fields),
                note.sort_field,
                note.checksum,
                note.flags,
                note.data,
            ])
            .map_err(backend)?;
    }
    Ok(())
}

/// Inserts each card with the scheduling it had.
fn insert_cards(
    conn: &Connection,
    cards: &[Card],
    usn: i32,
) -> Result<(), StoreError> {
    let mut insert = conn
        .prepare_cached(
            "INSERT INTO cards (id, nid, did, ord, mod, usn, type, queue, due, \
             ivl, factor, reps, lapses, left, odue, odid, flags, data) VALUES \
             (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, \
             ?15, ?16, ?17, ?18)",
        )
        .map_err(backend)?;
    for card in cards {
        insert
            .execute(params![
                card.id,
                card.note_id,
                card.deck_id,
                card.ordinal,
                card.modified,
                usn,
                card.card_type.code(),
                card.queue.code(),
                card.due,
                card.interval,
                card.factor,
                card.reps,
                card.lapses,
                card.left,
                card.original_due,
                card.original_deck_id,
                card.flags,
                card.data,
            ])
            .map_err(backend)?;
    }
    Ok(())
}

/// Inserts each review log with the id it had.
fn insert_logs(
    conn: &Connection,
    logs: &[RevLog],
    usn: i32,
) -> Result<(), StoreError> {
    let mut insert = conn
        .prepare_cached(
            "INSERT INTO revlog (id, cid, usn, ease, ivl, lastIvl, factor, \
             time, type) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )
        .map_err(backend)?;
    for log in logs {
        insert
            .execute(params![
                log.id,
                log.card_id,
                usn,
                log.ease,
                log.interval,
                log.last_interval,
                log.factor,
                log.time_ms,
                log.kind.code(),
            ])
            .map_err(backend)?;
    }
    Ok(())
}

/// Removes the card and note graves a removal wrote.
fn drop_graves(
    conn: &Connection,
    cards: &[Card],
    notes: &[Note],
) -> Result<(), StoreError> {
    for (kind, ids) in [
        (0_i64, cards.iter().map(|card| card.id).collect::<Vec<_>>()),
        (1_i64, notes.iter().map(|note| note.id).collect::<Vec<_>>()),
    ] {
        for id in ids {
            conn.execute(
                "DELETE FROM graves WHERE oid = ?1 AND type = ?2",
                params![id, kind],
            )
            .map_err(backend)?;
        }
    }
    Ok(())
}

fn notes_by_ids(
    conn: &Connection,
    note_ids: &[Id],
) -> Result<Vec<Note>, StoreError> {
    if note_ids.is_empty() {
        return Ok(Vec::new());
    }
    let list = placeholders(1, note_ids.len());
    let sql = format!(
        "SELECT id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data \
         FROM notes WHERE id IN ({list})"
    );
    let mut statement = conn.prepare(&sql).map_err(backend)?;
    let rows = statement
        .query_map(
            params_from_iter(sql_params(note_ids)),
            records::note_from_row,
        )
        .map_err(backend)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(backend)
}

fn revlogs_for(
    conn: &Connection,
    card_ids: &[Id],
) -> Result<Vec<RevLog>, StoreError> {
    if card_ids.is_empty() {
        return Ok(Vec::new());
    }
    let list = placeholders(1, card_ids.len());
    let sql = format!(
        "SELECT id, cid, usn, ease, ivl, lastIvl, factor, time, type \
         FROM revlog WHERE cid IN ({list}) ORDER BY id"
    );
    let mut statement = conn.prepare(&sql).map_err(backend)?;
    let rows = statement
        .query_map(
            params_from_iter(sql_params(card_ids)),
            records::revlog_from_row,
        )
        .map_err(backend)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(backend)
}
