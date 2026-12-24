use std::collections::HashMap;

use ranki_model::{Id, NoteModel, StoreError};
use rusqlite::{
    Connection, params, params_from_iter, types::Value as SqlValue,
};

use crate::Collection;
use crate::anki;
use crate::col::{Graves, col_stamp, write_graves, write_modification};
use crate::conn::backend;
use crate::ids::placeholders;
use crate::records;

pub type GuidDuplicates = Vec<(String, Vec<Id>)>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CheckReport {
    pub integrity_errors: Vec<String>,
    pub orphan_cards: Vec<Id>,
    pub orphan_notes: Vec<Id>,
    pub notes_missing_model: Vec<Id>,
    pub orphan_revlog: Vec<Id>,
    pub duplicate_guids: GuidDuplicates,
    pub empty_cards: Vec<Id>,
}

impl CheckReport {
    #[must_use]
    pub const fn is_ok(&self) -> bool {
        self.integrity_errors.is_empty()
            && self.orphan_cards.is_empty()
            && self.orphan_notes.is_empty()
            && self.notes_missing_model.is_empty()
            && self.orphan_revlog.is_empty()
            && self.duplicate_guids.is_empty()
            && self.empty_cards.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CheckFix {
    pub removed_revlog: usize,
    pub removed_empty_cards: usize,
}

fn integrity_errors(conn: &Connection) -> Result<Vec<String>, StoreError> {
    let mut statement =
        conn.prepare("PRAGMA integrity_check").map_err(backend)?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(backend)?;
    let mut errors = Vec::new();
    for row in rows {
        let line = row.map_err(backend)?;
        if line != "ok" {
            errors.push(line);
        }
    }
    Ok(errors)
}

fn duplicate_guids(conn: &Connection) -> Result<GuidDuplicates, StoreError> {
    let mut statement = conn
        .prepare(
            "SELECT guid, group_concat(id) FROM notes \
             GROUP BY guid HAVING COUNT(*) > 1 ORDER BY guid",
        )
        .map_err(backend)?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(backend)?;
    let mut duplicates = Vec::new();
    for row in rows {
        let (guid, ids) = row.map_err(backend)?;
        let parsed = ids
            .split(',')
            .filter_map(|part| part.trim().parse::<Id>().ok())
            .collect();
        duplicates.push((guid, parsed));
    }
    Ok(duplicates)
}

fn notes_missing_model(
    conn: &Connection,
    models: &HashMap<Id, NoteModel>,
) -> Result<Vec<Id>, StoreError> {
    let mut statement = conn
        .prepare("SELECT id, mid FROM notes ORDER BY id")
        .map_err(backend)?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, Id>(0)?, row.get::<_, Id>(1)?)))
        .map_err(backend)?;
    let mut missing = Vec::new();
    for row in rows {
        let (note_id, model_id) = row.map_err(backend)?;
        if !models.contains_key(&model_id) {
            missing.push(note_id);
        }
    }
    Ok(missing)
}

fn remove_card_revlogs(
    conn: &Connection,
    card_ids: &[Id],
) -> Result<usize, StoreError> {
    let mut removed = 0_usize;
    for id in card_ids {
        let deleted = conn
            .execute("DELETE FROM revlog WHERE cid = ?1", params![id])
            .map_err(backend)?;
        removed = removed.saturating_add(deleted);
    }
    Ok(removed)
}

fn collect_missing_ordinals(
    empty: &mut Vec<Id>,
    cards: &[(Id, u16)],
    ordinals: &[u16],
) {
    for (card_id, ordinal) in cards {
        if !ordinals.contains(ordinal) {
            empty.push(*card_id);
        }
    }
}
fn id_list(conn: &Connection, sql: &str) -> Result<Vec<Id>, StoreError> {
    let mut statement = conn.prepare(sql).map_err(backend)?;
    let rows = statement
        .query_map([], |row| row.get::<_, Id>(0))
        .map_err(backend)?;
    let mut ids = Vec::new();
    for row in rows {
        ids.push(row.map_err(backend)?);
    }
    Ok(ids)
}

impl Collection {
    pub fn check_database(&self) -> Result<CheckReport, StoreError> {
        let models: HashMap<Id, NoteModel> = self
            .model_list()?
            .into_iter()
            .map(|model| (model.id, model))
            .collect();
        Ok(CheckReport {
            integrity_errors: integrity_errors(&self.conn)?,
            orphan_cards: id_list(
                &self.conn,
                "SELECT c.id FROM cards c LEFT JOIN notes n ON n.id = c.nid \
                 WHERE n.id IS NULL ORDER BY c.id",
            )?,
            orphan_notes: id_list(
                &self.conn,
                "SELECT n.id FROM notes n LEFT JOIN cards c ON c.nid = n.id \
                 WHERE c.id IS NULL ORDER BY n.id",
            )?,
            notes_missing_model: notes_missing_model(&self.conn, &models)?,
            orphan_revlog: id_list(
                &self.conn,
                "SELECT r.id FROM revlog r LEFT JOIN cards c ON c.id = r.cid \
                 WHERE c.id IS NULL ORDER BY r.id",
            )?,
            duplicate_guids: duplicate_guids(&self.conn)?,
            empty_cards: empty_cards(&self.conn, &models)?,
        })
    }

    pub fn fix_database(&mut self) -> Result<CheckFix, StoreError> {
        let report = self.check_database()?;
        let transaction = self.conn.transaction().map_err(backend)?;
        let mut removed_revlog = transaction
            .execute(
                "DELETE FROM revlog WHERE cid NOT IN (SELECT id FROM cards)",
                [],
            )
            .map_err(backend)?;
        let mut removed_empty = 0_usize;
        if !report.empty_cards.is_empty() {
            removed_revlog = removed_revlog.saturating_add(
                remove_card_revlogs(&transaction, &report.empty_cards)?,
            );
            let placeholders = placeholders(1, report.empty_cards.len());
            let sql = format!("DELETE FROM cards WHERE id IN ({placeholders})");
            removed_empty = transaction
                .execute(&sql, params_from_iter(report.empty_cards.iter()))
                .map_err(backend)?;
        }
        let fix = CheckFix {
            removed_revlog,
            removed_empty_cards: removed_empty,
        };
        if removed_revlog > 0 || removed_empty > 0 {
            let col = records::read_col(&transaction)?;
            let stamp = col_stamp(&col)?;
            write_modification(&transaction, &stamp)?;
            write_graves(
                &transaction,
                &stamp,
                &Graves {
                    cards: report.empty_cards,
                    notes: Vec::new(),
                    decks: Vec::new(),
                },
            )?;
        }
        transaction.commit().map_err(backend)?;
        Ok(fix)
    }
}

type NoteCards = (Id, String, Vec<(Id, u16)>);

fn empty_cards(
    conn: &Connection,
    models: &HashMap<Id, NoteModel>,
) -> Result<Vec<Id>, StoreError> {
    let mut statement = conn
        .prepare(
            "SELECT c.id, c.nid, c.ord, n.mid, n.flds FROM cards c \
             JOIN notes n ON n.id = c.nid ORDER BY c.id",
        )
        .map_err(backend)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, Id>(0)?,
                row.get::<_, Id>(1)?,
                row.get::<_, u16>(2)?,
                row.get::<_, Id>(3)?,
                records::text(row.get::<_, SqlValue>(4)?),
            ))
        })
        .map_err(backend)?;
    let mut by_note: HashMap<Id, NoteCards> = HashMap::new();
    for row in rows {
        let (card_id, nid, ordinal, model_id, fields) = row.map_err(backend)?;
        by_note
            .entry(nid)
            .or_insert_with(|| (model_id, fields, Vec::new()))
            .2
            .push((card_id, ordinal));
    }
    drop(statement);
    let mut empty = Vec::new();
    for (model_id, fields, cards) in by_note.values() {
        let Some(model) = models.get(model_id) else {
            continue;
        };
        let decoded = anki::decode_fields(fields);
        let ordinals = model.card_ordinals(&decoded);
        let fallback_only = ordinals.is_empty() && cards.len() == 1;
        if !fallback_only {
            collect_missing_ordinals(&mut empty, cards, &ordinals);
        }
    }
    empty.sort_unstable();
    Ok(empty)
}

#[cfg(test)]
mod tests {
    use super::empty_cards;
    use crate::Collection;
    use ranki_core::Store;
    use ranki_model::{NewNote, StockModelKind};
    use std::collections::HashMap;

    #[test]
    fn only_the_card_no_template_generates_is_empty() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        let model = store
            .ensure_model(StockModelKind::BasicOptionalReversed)
            .unwrap();
        let front_only = store
            .add_note(&NewNote {
                model_id: model.id,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec![
                    "Front".to_owned(),
                    "Back".to_owned(),
                    String::new(),
                ],
                tags: Vec::new(),
            })
            .unwrap();
        let both = store
            .add_note(&NewNote {
                model_id: model.id,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec![
                    "Q2".to_owned(),
                    "A2".to_owned(),
                    "yes".to_owned(),
                ],
                tags: Vec::new(),
            })
            .unwrap();
        assert_eq!(front_only.len(), 1);
        assert_eq!(both.len(), 2);

        let connection = rusqlite::Connection::open(&path).unwrap();
        connection
            .execute(
                "INSERT INTO cards VALUES (900_000_003, ?1, 1, 1, 0, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 0, 0, '{}')",
                rusqlite::params![store.card(front_only[0]).unwrap().unwrap().note_id],
            )
            .unwrap();
        drop(connection);
        let models: HashMap<_, _> = store
            .model_list()
            .unwrap()
            .into_iter()
            .map(|model| (model.id, model))
            .collect();
        let found = empty_cards(&store.conn, &models).unwrap();
        assert_eq!(found, [900_000_003]);
    }
}
