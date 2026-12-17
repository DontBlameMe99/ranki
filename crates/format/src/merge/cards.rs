use std::collections::BTreeSet;
use std::collections::HashSet;

use rusqlite::Connection;
use rusqlite::Transaction;
use rusqlite::params;
use rusqlite::types::Value as SqlValue;

use crate::FormatError;
use crate::ImportCounts;
use crate::error::Query;
use crate::error::QueryExt as _;
use crate::error::db_error;

use super::CardRow;
use super::MergeState;
use super::RevlogRow;
use super::claim_id;
use ranki_storage::sql_text;

fn read_cards(
    connection: &Connection,
    prefix: &str,
) -> Result<Vec<CardRow>, FormatError> {
    let sql = format!(
        "SELECT id, nid, did, ord, mod, type, queue, due, ivl, factor, reps,
                lapses, left, odue, odid, flags, data
         FROM {prefix}.cards ORDER BY id"
    );
    connection.query_all(Query::new(&sql, "cannot read package cards"), |row| {
        Ok(CardRow {
            id: row.get(0)?,
            note_id: row.get(1)?,
            deck_id: row.get(2)?,
            ordinal: row.get(3)?,
            modified: row.get(4)?,
            kind: row.get(5)?,
            queue: row.get(6)?,
            due: row.get(7)?,
            interval: row.get(8)?,
            factor: row.get(9)?,
            reps: row.get(10)?,
            lapses: row.get(11)?,
            left: row.get(12)?,
            original_due: row.get(13)?,
            original_deck_id: row.get(14)?,
            flags: row.get(15)?,
            data: sql_text(row.get::<_, SqlValue>(16)?),
        })
    })
}

fn shifted_due(
    value: i64,
    row: &CardRow,
    source_day_delta: i64,
) -> Result<i64, FormatError> {
    if !matches!(row.queue, 2 | 3) && row.kind != 2 {
        return Ok(value);
    }
    value.checked_sub(source_day_delta).ok_or_else(|| {
        FormatError::new("card due overflow while importing package")
    })
}

pub(super) fn merge_cards(
    transaction: &Transaction<'_>,
    state: &mut MergeState,
) -> Result<(), FormatError> {
    CardImporter::new(transaction, state)?.run()
}

struct CardImporter<'a, 'conn> {
    transaction: &'a Transaction<'conn>,
    state: &'a mut MergeState,
    existing_ords: BTreeSet<(i64, i64)>,
    used: HashSet<i64>,
    pending: Vec<CardInsert>,
}

impl<'a, 'conn> CardImporter<'a, 'conn> {
    fn new(
        transaction: &'a Transaction<'conn>,
        state: &'a mut MergeState,
    ) -> Result<Self, FormatError> {
        let rows = transaction.query_all(
            Query::new(
                "SELECT id, nid, ord FROM main.cards",
                "cannot read existing cards",
            ),
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )?;
        let mut existing_ords = BTreeSet::new();
        let mut used = HashSet::new();
        for (id, nid, ord) in rows {
            let _ = existing_ords.insert((nid, ord));
            let _ = used.insert(id);
        }
        Ok(Self {
            transaction,
            state,
            existing_ords,
            used,
            pending: Vec::new(),
        })
    }

    fn run(mut self) -> Result<(), FormatError> {
        let rows = read_cards(self.transaction, "incoming")?;
        for row in rows {
            self.import_card(row)?;
        }
        self.flush()
    }

    fn import_card(&mut self, row: CardRow) -> Result<(), FormatError> {
        if row.id <= 0 || row.note_id <= 0 || row.ordinal < 0 {
            return Err(FormatError::new("invalid card record in package"));
        }
        let Some(note_id) =
            self.state.note_map.get(&row.note_id).copied().flatten()
        else {
            let _ = self.state.card_map.insert(row.id, None);
            let _ =
                ImportCounts::increment(&mut self.state.report.cards_missing);
            return Ok(());
        };
        let Some(ordinal) = mapped_card_ordinal(self.state, &row) else {
            let _ = self.state.card_map.insert(row.id, None);
            return Ok(());
        };
        if self.existing_ords.contains(&(note_id, ordinal)) {
            let _ = self.state.card_map.insert(row.id, None);
            return Ok(());
        }
        let decks = card_decks(self.state, &row);
        let schedule = card_schedule(self.state, &row)?;
        let id = claim_id(self.state, &mut self.used, row.id)?;
        self.pending.push(CardInsert {
            id,
            note_id,
            deck_id: decks.deck_id,
            ordinal,
            modified: row.modified,
            usn: self.state.usn,
            kind: schedule.kind,
            queue: schedule.queue,
            due: schedule.due,
            interval: schedule.interval,
            factor: schedule.factor,
            reps: schedule.reps,
            lapses: schedule.lapses,
            left: schedule.left,
            original_due: schedule.original_due,
            original_deck_id: decks.original_deck_id,
            flags: row.flags,
            data: row.data,
        });
        if self.pending.len() >= 32 {
            self.flush()?;
        }
        let _ = self.state.card_map.insert(row.id, Some(id));
        let _ = self.existing_ords.insert((note_id, ordinal));
        ImportCounts::increment(&mut self.state.report.cards)?;
        Ok(())
    }

    fn flush(&mut self) -> Result<(), FormatError> {
        let mut insert = self
            .transaction
            .prepare_cached(
                "INSERT INTO main.cards (id, nid, did, ord, mod, usn, type, queue, due, ivl,
                     factor, reps, lapses, left, odue, odid, flags, data)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .map_err(db_error("cannot insert imported card"))?;
        for row in &self.pending {
            insert
                .execute(params![
                    row.id,
                    row.note_id,
                    row.deck_id,
                    row.ordinal,
                    row.modified,
                    row.usn,
                    row.kind,
                    row.queue,
                    row.due,
                    row.interval,
                    row.factor,
                    row.reps,
                    row.lapses,
                    row.left,
                    row.original_due,
                    row.original_deck_id,
                    row.flags,
                    row.data,
                ])
                .map_err(db_error("cannot insert imported card"))?;
        }
        self.pending.clear();
        Ok(())
    }
}

struct CardInsert {
    id: i64,
    note_id: i64,
    deck_id: i64,
    ordinal: i64,
    modified: i64,
    usn: i32,
    kind: i32,
    queue: i32,
    due: i64,
    interval: i32,
    factor: i32,
    reps: i32,
    lapses: i32,
    left: i32,
    original_due: i64,
    original_deck_id: i64,
    flags: i32,
    data: String,
}

struct CardDeckLocation {
    deck_id: i64,
    original_deck_id: i64,
}

struct CardSchedule {
    kind: i32,
    queue: i32,
    due: i64,
    interval: i32,
    factor: i32,
    reps: i32,
    lapses: i32,
    left: i32,
    original_due: i64,
}

fn mapped_card_ordinal(state: &MergeState, row: &CardRow) -> Option<i64> {
    let Some(source_mid) = state.note_model.get(&row.note_id).copied() else {
        return Some(row.ordinal);
    };
    let restricted = state.restricted_templates.contains(&source_mid)
        && !state.cloze_models.contains(&source_mid);
    let Some(template_map) = state.template_maps.get(&source_mid) else {
        return Some(row.ordinal);
    };
    match template_map.get(&row.ordinal).copied() {
        Some(ordinal) => Some(ordinal),
        None if restricted => None,
        None => Some(row.ordinal),
    }
}

fn card_decks(state: &MergeState, row: &CardRow) -> CardDeckLocation {
    let deck_id = state
        .deck_map
        .get(&row.deck_id)
        .copied()
        .unwrap_or(row.deck_id);
    let original_deck_id = if row.original_deck_id == 0 {
        0
    } else {
        state
            .deck_map
            .get(&row.original_deck_id)
            .copied()
            .unwrap_or(row.original_deck_id)
    };
    if state.options.with_scheduling {
        return CardDeckLocation {
            deck_id,
            original_deck_id,
        };
    }
    if original_deck_id == 0 {
        CardDeckLocation {
            deck_id,
            original_deck_id: 0,
        }
    } else {
        CardDeckLocation {
            deck_id: original_deck_id,
            original_deck_id: 0,
        }
    }
}

fn card_schedule(
    state: &MergeState,
    row: &CardRow,
) -> Result<CardSchedule, FormatError> {
    if !state.options.with_scheduling {
        return Ok(CardSchedule {
            kind: 0,
            queue: 0,
            due: i64::try_from(state.report.cards).unwrap_or(i64::MAX),
            interval: 0,
            factor: 0,
            reps: 0,
            lapses: 0,
            left: 0,
            original_due: 0,
        });
    }
    let original_due = if row.original_due == 0 {
        0
    } else {
        shifted_due(row.original_due, row, state.source_day_delta)?
    };
    Ok(CardSchedule {
        kind: row.kind,
        queue: row.queue,
        due: shifted_due(row.due, row, state.source_day_delta)?,
        interval: row.interval,
        factor: row.factor,
        reps: row.reps,
        lapses: row.lapses,
        left: row.left,
        original_due,
    })
}

pub(super) fn merge_revlog(
    transaction: &Transaction<'_>,
    state: &mut MergeState,
) -> Result<(), FormatError> {
    if !state.options.with_scheduling {
        return Ok(());
    }
    let rows = transaction.query_all(
        Query::new(
            "SELECT id, cid, usn, ease, ivl, lastIvl, factor, time, type
                  FROM incoming.revlog ORDER BY id",
            "cannot read package review log",
        ),
        |row| {
            Ok(RevlogRow {
                id: row.get(0)?,
                card_id: row.get(1)?,
                ease: row.get(3)?,
                interval: row.get(4)?,
                last_interval: row.get(5)?,
                factor: row.get(6)?,
                time_ms: row.get(7)?,
                kind: row.get(8)?,
            })
        },
    )?;

    let mut insert = transaction
        .prepare_cached(
            "INSERT INTO main.revlog (id, cid, usn, ease, ivl, lastIvl, factor, time, type)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .map_err(db_error("cannot insert imported review log entry"))?;
    for row in rows {
        if row.id <= 0 {
            return Err(FormatError::new(
                "invalid review log entry in package",
            ));
        }
        if state.used_revlog_ids.contains(&row.id) {
            continue;
        }
        let Some(card_id) = state.card_map.get(&row.card_id).copied().flatten()
        else {
            continue;
        };
        let _ = state.used_revlog_ids.insert(row.id);
        insert
            .execute(params![
                row.id,
                card_id,
                state.usn,
                row.ease,
                row.interval,
                row.last_interval,
                row.factor,
                row.time_ms,
                row.kind,
            ])
            .map_err(db_error("cannot insert imported review log entry"))?;
        ImportCounts::increment(&mut state.report.revlogs)?;
    }
    Ok(())
}
