//! Creating, editing and deleting note types.
//!
//! Note fields are positional, so an edit follows Anki's rule: with the same
//! field count, field `i` keeps the text of field `i`, which makes a rename
//! keep every note. A count change matches fields by name, and a field that
//! does not match starts empty. Cards follow the card template ordinals, so
//! removing a template removes its cards and adding one fills in the cards it
//! makes.

use std::collections::HashSet;

use ranki_model::CardTemplate;
use ranki_model::Id;
use ranki_model::NoteKind;
use ranki_model::NoteModel;
use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::Transaction;
use rusqlite::params;
use rusqlite::types::Value;
use unicase::UniCase;

use crate::Collection;
use crate::anki;
use crate::col::ColStamp;
use crate::col::Graves;
use crate::col::col_stamp;
use crate::col::write_col_metadata;
use crate::col::write_graves;
use crate::conn::backend;
use crate::conn::invalid;
use crate::decks::delete_cards;
use crate::ids::delete_model_tables;
use crate::ids::fresh_id;
use crate::ids::fresh_model_id;
use crate::ids::insert_model_tables;
use crate::ids::models_in_tables;
use crate::ids::models_json_installing;
use crate::ids::models_json_without;
use crate::ids::update_model_tables;
use crate::notes::normalize_note_text;
use crate::records;
use crate::scheduling::next_position;
use crate::scheduling::set_next_position;

impl Collection {
    /// Creates a note type under a fresh id.
    pub(crate) fn add_model(
        &mut self,
        model: &NoteModel,
    ) -> Result<NoteModel, StoreError> {
        let existing = self.model_list()?;
        let mut stored = model.clone();
        stored.id = fresh_model_id(&self.conn, &existing)?;
        normalize_model(&mut stored)?;
        if let Some(kept) = existing.iter().find(|entry| {
            UniCase::new(entry.name.as_str())
                == UniCase::new(stored.name.as_str())
        }) {
            return Err(invalid(format!(
                "A note type named {} already exists",
                kept.name
            )));
        }
        validate_model(&stored)?;
        let col = records::read_col(&self.conn)?;
        let stamp = col_stamp(&col)?;
        let tables = models_in_tables(&self.conn, &col)?;
        let json = if tables { None } else { Some(col.models) };
        let transaction = self.conn.transaction().map_err(backend)?;
        let row = ModelRow {
            model: &stored,
            stamp: &stamp,
            scm: stamp.scm,
            insert: true,
            json: json.as_deref(),
        };
        write_model_row(&transaction, &row)?;
        transaction.commit().map_err(backend)?;
        Ok(stored)
    }

    /// Replaces a note type and rewrites the notes and cards it changes.
    #[expect(
        clippy::too_many_lines,
        reason = "the field, card and row writes share one transaction"
    )]
    pub(crate) fn save_model(
        &mut self,
        model: &NoteModel,
    ) -> Result<(), StoreError> {
        let existing = self.model_list()?;
        let old = existing
            .iter()
            .find(|entry| entry.id == model.id)
            .cloned()
            .ok_or_else(|| {
                StoreError::NotFound(format!("model {}", model.id))
            })?;
        let mut stored = model.clone();
        stored.name = unique_model_name(&existing, &stored.name, Some(old.id));
        normalize_model(&mut stored)?;
        validate_model(&stored)?;
        let fields = field_plan(&old.fields, &stored.fields);
        let templates = template_plan(&old, &stored);
        let sort_changed = old.sort_field_index != stored.sort_field_index;
        let schema_changed = fields.needs_write()
            || sort_changed
            || !templates.added.is_empty()
            || !templates.removed.is_empty();
        let edited = NoteModel {
            templates: stored
                .templates
                .iter()
                .map(|template| CardTemplate {
                    name: template.name.clone(),
                    question_format: rewrite_template(
                        &template.question_format,
                        &fields,
                    ),
                    answer_format: rewrite_template(
                        &template.answer_format,
                        &fields,
                    ),
                    ord: template.ord,
                })
                .collect(),
            ..stored
        };
        let transaction = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(backend)?;
        let col = records::read_col(&transaction)?;
        let stamp = col_stamp(&col)?;
        let tables = models_in_tables(&transaction, &col)?;
        if fields.needs_write() || sort_changed {
            let normalize_text = normalize_note_text(&transaction)?;
            rewrite_note_fields(
                &transaction,
                &edited,
                &fields,
                &stamp,
                normalize_text,
            )?;
        }
        let mut removed_cards = Vec::new();
        if !templates.removed.is_empty() || !templates.added.is_empty() {
            removed_cards =
                remove_model_cards(&transaction, old.id, &templates)?;
            fill_model_cards(&transaction, &edited, &templates, &stamp)?;
        }
        let json = if tables { None } else { Some(col.models) };
        let row = ModelRow {
            model: &edited,
            stamp: &stamp,
            scm: if schema_changed { stamp.scm } else { col.scm },
            insert: false,
            json: json.as_deref(),
        };
        write_model_row(&transaction, &row)?;
        if !removed_cards.is_empty() {
            write_graves(
                &transaction,
                &stamp,
                &Graves {
                    cards: removed_cards,
                    notes: Vec::new(),
                    decks: Vec::new(),
                },
            )?;
        }
        transaction.commit().map_err(backend)
    }

    /// Deletes a note type with every note and card of it.
    pub(crate) fn drop_model(&mut self, id: Id) -> Result<(), StoreError> {
        let existing = self.model_list()?;
        if !existing.iter().any(|model| model.id == id) {
            return Err(StoreError::NotFound(format!("model {id}")));
        }
        if existing.len() <= 1 {
            return Err(invalid("a collection keeps at least one note type"));
        }
        let transaction = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(backend)?;
        let col = records::read_col(&transaction)?;
        let stamp = col_stamp(&col)?;
        let tables = models_in_tables(&transaction, &col)?;
        let card_ids = ids_where(
            &transaction,
            "SELECT id FROM cards WHERE nid IN \
             (SELECT id FROM notes WHERE mid = ?1)",
            id,
        )?;
        let note_ids =
            ids_where(&transaction, "SELECT id FROM notes WHERE mid = ?1", id)?;
        delete_cards(&transaction, &card_ids)?;
        transaction
            .execute("DELETE FROM notes WHERE mid = ?1", params![id])
            .map_err(backend)?;
        if tables {
            delete_model_tables(&transaction, id)?;
            write_col_metadata(&transaction, &stamp, None)?;
        } else {
            let json = models_json_without(&col.models, id)?;
            transaction
                .execute(
                    "UPDATE col SET mod = ?1, scm = ?2, models = ?3 WHERE id = 1",
                    params![stamp.modified, stamp.scm, json],
                )
                .map_err(backend)?;
        }
        write_graves(
            &transaction,
            &stamp,
            &Graves {
                cards: card_ids,
                notes: note_ids,
                decks: Vec::new(),
            },
        )?;
        transaction.commit().map_err(backend)
    }
}

/// The note type ids at least one card belongs to.
pub fn models_with_cards(conn: &Connection) -> Result<Vec<Id>, StoreError> {
    let mut statement = conn
        .prepare(
            "SELECT DISTINCT n.mid FROM cards c JOIN notes n ON n.id = c.nid",
        )
        .map_err(backend)?;
    let rows = statement
        .query_map([], |row| row.get::<_, Id>(0))
        .map_err(backend)?;
    let mut ids = Vec::new();
    for row in rows {
        ids.push(row.map_err(backend)?);
    }
    Ok(ids)
}

/// One note type row write, in either collection layout.
struct ModelRow<'a> {
    model: &'a NoteModel,
    stamp: &'a ColStamp,
    scm: i64,
    insert: bool,
    json: Option<&'a str>,
}

fn write_model_row(
    conn: &Connection,
    row: &ModelRow<'_>,
) -> Result<(), StoreError> {
    if let Some(models) = row.json {
        let merged = models_json_installing(models, row.model)?;
        conn.execute(
            "UPDATE col SET mod = ?1, scm = ?2, models = ?3 WHERE id = 1",
            params![row.stamp.modified, row.scm, merged],
        )
        .map_err(backend)?;
        return Ok(());
    }
    conn.execute(
        "UPDATE col SET mod = ?1, scm = ?2 WHERE id = 1",
        params![row.stamp.modified, row.scm],
    )
    .map_err(backend)?;
    if row.insert {
        return insert_model_tables(conn, row.model, row.stamp);
    }
    update_model_tables(conn, row.model, row.stamp)
}

fn ids_where(
    conn: &Connection,
    sql: &str,
    id: Id,
) -> Result<Vec<Id>, StoreError> {
    let mut statement = conn.prepare(sql).map_err(backend)?;
    let rows = statement
        .query_map([id], |row| row.get::<_, Id>(0))
        .map_err(backend)?;
    let mut ids = Vec::new();
    for row in rows {
        ids.push(row.map_err(backend)?);
    }
    Ok(ids)
}

/// How a saved field list maps onto the stored one.
#[derive(Debug, Default)]
struct FieldPlan {
    /// Stored position each new field takes its text from.
    slots: Vec<Option<usize>>,
    /// Stored name and the name the save gives it.
    renames: Vec<(String, String)>,
    /// Stored names the save drops.
    removed: Vec<String>,
}

impl FieldPlan {
    /// True when note field strings or their order change.
    fn needs_write(&self) -> bool {
        !self.removed.is_empty()
            || self
                .slots
                .iter()
                .enumerate()
                .any(|(index, slot)| *slot != Some(index))
    }
}

fn field_plan(old: &[String], new: &[String]) -> FieldPlan {
    if old.len() == new.len() {
        let renames = new
            .iter()
            .enumerate()
            .filter_map(|(index, name)| {
                let before = old.get(index)?;
                (before != name).then(|| (before.clone(), name.clone()))
            })
            .collect();
        return FieldPlan {
            slots: (0..new.len()).map(Some).collect(),
            renames,
            removed: Vec::new(),
        };
    }
    let mut slots = Vec::with_capacity(new.len());
    let mut used = vec![false; old.len()];
    for name in new {
        let found = old.iter().enumerate().find_map(|(index, before)| {
            let taken = used.get(index).copied().unwrap_or(true);
            (!taken && before == name).then_some(index)
        });
        if let Some(index) = found
            && let Some(slot) = used.get_mut(index)
        {
            *slot = true;
        }
        slots.push(found);
    }
    let removed = old
        .iter()
        .enumerate()
        .filter(|(index, _)| !used.get(*index).copied().unwrap_or(true))
        .map(|(_, name)| name.clone())
        .collect();
    FieldPlan {
        slots,
        renames: Vec::new(),
        removed,
    }
}

/// Card template ordinals the save adds and removes.
#[derive(Debug, Default)]
struct TemplatePlan {
    added: Vec<u16>,
    removed: Vec<u16>,
}

fn template_plan(old: &NoteModel, new: &NoteModel) -> TemplatePlan {
    let before = template_ordinals(old);
    let after = template_ordinals(new);
    TemplatePlan {
        added: after
            .iter()
            .copied()
            .filter(|ord| !before.contains(ord))
            .collect(),
        removed: before
            .iter()
            .copied()
            .filter(|ord| !after.contains(ord))
            .collect(),
    }
}

fn template_ordinals(model: &NoteModel) -> Vec<u16> {
    model
        .templates
        .iter()
        .enumerate()
        .map(|(position, template)| {
            model
                .template_ordinals
                .get(position)
                .copied()
                .unwrap_or(template.ord)
        })
        .collect()
}

/// Rewrites the note text of every note the field plan changes.
#[expect(
    clippy::too_many_arguments,
    reason = "the plan, the model and their stamps travel together"
)]
fn rewrite_note_fields(
    conn: &Connection,
    model: &NoteModel,
    plan: &FieldPlan,
    stamp: &ColStamp,
    normalize_text: bool,
) -> Result<(), StoreError> {
    let sort_index = usize::from(model.sort_field_index);
    let mut statement = conn
        .prepare("SELECT id, flds FROM notes WHERE mid = ?1")
        .map_err(backend)?;
    let rows = statement
        .query_map([model.id], |row| {
            Ok((row.get::<_, Id>(0)?, row.get::<_, Value>(1)?))
        })
        .map_err(backend)?;
    let mut updates = Vec::new();
    for row in rows {
        let (id, flds) = row.map_err(backend)?;
        let stored = anki::decode_fields(&records::text(flds));
        let fields: Vec<String> = plan
            .slots
            .iter()
            .map(|slot| {
                slot.and_then(|index| stored.get(index).cloned())
                    .unwrap_or_default()
            })
            .collect();
        let sort_field =
            anki::sort_field_with(&fields, sort_index, normalize_text);
        let first = fields.first().map_or("", String::as_str);
        let checksum = anki::checksum_with(first, normalize_text);
        updates.push((
            id,
            anki::encode_fields(&fields),
            sort_field,
            anki::csum_value(checksum),
        ));
    }
    drop(statement);
    for (id, flds, sort_field, checksum) in updates {
        conn.execute(
            "UPDATE notes SET flds = ?1, sfld = ?2, csum = ?3, mod = ?4, \
             usn = ?5 WHERE id = ?6",
            params![flds, sort_field, checksum, stamp.now_secs, stamp.usn, id],
        )
        .map_err(backend)?;
    }
    Ok(())
}

/// Deletes the cards of the templates the save removes.
fn remove_model_cards(
    conn: &Connection,
    model_id: Id,
    plan: &TemplatePlan,
) -> Result<Vec<Id>, StoreError> {
    if plan.removed.is_empty() {
        return Ok(Vec::new());
    }
    let mut statement = conn
        .prepare(
            "SELECT c.id FROM cards c JOIN notes n ON n.id = c.nid \
             WHERE n.mid = ?1 AND c.ord = ?2",
        )
        .map_err(backend)?;
    let mut removed = Vec::new();
    for ord in &plan.removed {
        let rows = statement
            .query_map(params![model_id, i64::from(*ord)], |row| {
                row.get::<_, Id>(0)
            })
            .map_err(backend)?;
        for row in rows {
            removed.push(row.map_err(backend)?);
        }
    }
    drop(statement);
    delete_cards(conn, &removed)?;
    Ok(removed)
}

/// Adds the cards the new templates make, and one card to a note the edit
/// would otherwise leave without any.
#[expect(
    clippy::too_many_arguments,
    reason = "the plan, the model and their stamps travel together"
)]
fn fill_model_cards(
    transaction: &Transaction<'_>,
    model: &NoteModel,
    plan: &TemplatePlan,
    stamp: &ColStamp,
) -> Result<(), StoreError> {
    let mut next = next_position(transaction)?;
    let mut statement = transaction
        .prepare("SELECT id, flds FROM notes WHERE mid = ?1 ORDER BY id")
        .map_err(backend)?;
    let rows = statement
        .query_map([model.id], |row| {
            Ok((row.get::<_, Id>(0)?, row.get::<_, Value>(1)?))
        })
        .map_err(backend)?;
    let mut missing: Vec<(Id, Vec<u16>)> = Vec::new();
    for row in rows {
        let (note_id, flds) = row.map_err(backend)?;
        let fields = anki::decode_fields(&records::text(flds));
        let wanted = model.card_ordinals(&fields);
        let mut ords: Vec<u16> = wanted
            .iter()
            .copied()
            .filter(|ord| plan.added.contains(ord))
            .collect();
        if ords.is_empty() && !has_cards(transaction, note_id)? {
            ords.push(fallback_ordinal(model));
        }
        if !ords.is_empty() {
            missing.push((note_id, ords));
        }
    }
    drop(statement);
    for (note_id, ords) in missing {
        let deck_id = card_deck(transaction, note_id)?;
        for ord in ords {
            let due = next;
            let card_id = fresh_id(transaction, "cards")?;
            transaction
                .execute(
                    "INSERT INTO cards (id, nid, did, ord, mod, usn, type, \
                     queue, due, ivl, factor, reps, lapses, left, odue, \
                     odid, flags, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, \
                     0, ?7, 0, 0, 0, 0, 0, 0, 0, 0, ?8)",
                    params![
                        card_id,
                        note_id,
                        deck_id,
                        i64::from(ord),
                        stamp.now_secs,
                        stamp.usn,
                        due,
                        format!("{{\"pos\":{due}}}"),
                    ],
                )
                .map_err(backend)?;
            next = next.saturating_add(1);
        }
    }
    set_next_position(transaction, next)
}

fn has_cards(conn: &Connection, note_id: Id) -> Result<bool, StoreError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM cards WHERE nid = ?1)",
        [note_id],
        |row| row.get(0),
    )
    .map_err(backend)
}

fn card_deck(conn: &Connection, note_id: Id) -> Result<Id, StoreError> {
    let deck: Option<Id> = conn
        .query_row(
            "SELECT did FROM cards WHERE nid = ?1 ORDER BY id LIMIT 1",
            [note_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(backend)?;
    Ok(deck.unwrap_or(1))
}

/// Ordinal a note keeps when the edit would leave it without a card.
fn fallback_ordinal(model: &NoteModel) -> u16 {
    if model.is_cloze() {
        return 0;
    }
    template_ordinals(model)
        .first()
        .copied()
        .unwrap_or_default()
}

/// Rewrites `{{Field}}` references for a field plan: a rename follows the
/// field, and a removed field drops its reference while keeping the text its
/// conditional wrapped.
fn rewrite_template(text: &str, plan: &FieldPlan) -> String {
    if plan.renames.is_empty() && plan.removed.is_empty() {
        return text.to_owned();
    }
    let references = references(text);
    let mut drop = vec![false; references.len()];
    let mut stack: Vec<(usize, String)> = Vec::new();
    for (index, reference) in references.iter().enumerate() {
        match reference.kind {
            RefKind::Open => {
                if plan.removed.iter().any(|name| name == &reference.key) {
                    mark(&mut drop, index);
                    stack.push((index, reference.key.clone()));
                }
            }
            RefKind::Close => {
                let found =
                    stack.iter().rposition(|(_, key)| key == &reference.key);
                if let Some(position) = found {
                    let open = stack.remove(position).0;
                    mark(&mut drop, index);
                    mark(&mut drop, open);
                }
            }
            RefKind::Value => {
                if plan.removed.iter().any(|name| name == &reference.key) {
                    mark(&mut drop, index);
                }
            }
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (index, reference) in references.iter().enumerate() {
        out.push_str(text.get(cursor..reference.start).unwrap_or_default());
        if !drop.get(index).copied().unwrap_or(true) {
            match plan
                .renames
                .iter()
                .find(|(before, _)| before == &reference.key)
            {
                Some((_, after)) => out.push_str(&reference.renamed(after)),
                None => out.push_str(&reference.raw),
            }
        }
        cursor = reference.end;
    }
    out.push_str(text.get(cursor..).unwrap_or_default());
    out
}

fn mark(flags: &mut [bool], index: usize) {
    if let Some(flag) = flags.get_mut(index) {
        *flag = true;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefKind {
    Open,
    Close,
    Value,
}

struct Reference {
    raw: String,
    key: String,
    kind: RefKind,
    /// The marker and filters that stay in front of the field name.
    prefix: String,
    start: usize,
    end: usize,
}

impl Reference {
    /// The same reference with another field name.
    fn renamed(&self, name: &str) -> String {
        format!("{{{{{}{name}}}}}", self.prefix)
    }
}

/// Splits a tag body into its kind, its marker and its field reference.
fn marker_of(inner: &str) -> (RefKind, &str, &str) {
    inner.strip_prefix('#').map_or_else(
        || {
            inner.strip_prefix('^').map_or_else(
                || {
                    inner
                        .strip_prefix('/')
                        .map_or((RefKind::Value, "", inner), |rest| {
                            (RefKind::Close, "/", rest)
                        })
                },
                |rest| (RefKind::Open, "^", rest),
            )
        },
        |rest| (RefKind::Open, "#", rest),
    )
}

fn references(text: &str) -> Vec<Reference> {
    let mut found = Vec::new();
    let mut cursor = 0;
    while let Some(offset) = text.get(cursor..).and_then(|rest| rest.find("{{"))
    {
        let start = cursor.saturating_add(offset);
        let body = text.get(start.saturating_add(2)..).unwrap_or_default();
        let Some(length) = body.find("}}") else {
            break;
        };
        let end = start
            .saturating_add(2)
            .saturating_add(length)
            .saturating_add(2);
        let inner = body.get(..length).unwrap_or_default().trim();
        cursor = end;
        if inner.starts_with('!') {
            continue;
        }
        let (kind, marker, rest) = marker_of(inner);
        let (filters, key) = rest.rsplit_once(':').map_or_else(
            || (String::new(), rest.trim().to_owned()),
            |(filters, key)| (format!("{filters}:"), key.trim().to_owned()),
        );
        if key.is_empty() {
            continue;
        }
        found.push(Reference {
            raw: text.get(start..end).unwrap_or_default().to_owned(),
            key,
            kind,
            prefix: format!("{marker}{filters}"),
            start,
            end,
        });
    }
    found
}

/// Trims and de-duplicates the names a stored note type holds.
fn normalize_model(model: &mut NoteModel) -> Result<(), StoreError> {
    let mut fields = Vec::with_capacity(model.fields.len());
    let mut field_names: HashSet<String> = HashSet::new();
    for name in &model.fields {
        let mut unique = clean_field_name(name)?;
        while !field_names.insert(unique.to_ascii_lowercase()) {
            unique.push('+');
        }
        fields.push(unique);
    }
    let mut templates = Vec::with_capacity(model.templates.len());
    let mut template_names: HashSet<String> = HashSet::new();
    for template in &model.templates {
        let cleaned: String = template
            .name
            .chars()
            .filter(|character| *character != '"')
            .collect();
        let mut unique = cleaned.trim().to_owned();
        if unique.is_empty() {
            return Err(invalid("a card template needs a name"));
        }
        while !template_names.insert(unique.to_ascii_lowercase()) {
            unique.push('+');
        }
        templates.push(CardTemplate {
            name: unique,
            question_format: template.question_format.clone(),
            answer_format: template.answer_format.clone(),
            ord: template.ord,
        });
    }
    let stripped = model.name.replace('"', "");
    stripped.trim().clone_into(&mut model.name);
    model.fields = fields;
    model.templates = templates;
    model.field_tags.resize(model.fields.len(), None);
    model.template_ordinals = template_ordinals(model);
    Ok(())
}

fn clean_field_name(name: &str) -> Result<String, StoreError> {
    let stripped: String = name
        .chars()
        .filter(|character| !matches!(character, ':' | '{' | '}' | '"'))
        .collect();
    let trimmed = stripped.trim();
    let cleaned = trimmed.trim_start_matches(['#', '/', '^']).trim();
    if cleaned.is_empty() {
        return Err(invalid("a field needs a name"));
    }
    Ok(cleaned.to_owned())
}

fn validate_model(model: &NoteModel) -> Result<(), StoreError> {
    if model.name.is_empty() {
        return Err(invalid("a note type needs a name"));
    }
    if model.fields.is_empty() {
        return Err(invalid("a note type needs at least one field"));
    }
    if model.templates.is_empty() {
        return Err(invalid("a note type needs at least one card template"));
    }
    let ordinals = template_ordinals(model);
    let unique: HashSet<u16> = ordinals.iter().copied().collect();
    if unique.len() != ordinals.len() {
        return Err(invalid("card templates share an ordinal"));
    }
    if model.kind == NoteKind::Cloze && model.templates.len() > 1 {
        return Err(invalid("a cloze note type has one card template"));
    }
    for template in &model.templates {
        if template.question_format.trim().is_empty() {
            return Err(invalid("a card template needs a front"));
        }
        if model.kind == NoteKind::Cloze
            && !template
                .question_format
                .to_ascii_lowercase()
                .contains("cloze:")
        {
            return Err(invalid("a cloze card template needs a cloze field"));
        }
    }
    Ok(())
}

/// The name a saved note type is stored under. A `+` marks a duplicate, as in
/// Anki, so a rename onto a taken name still saves.
fn unique_model_name(
    models: &[NoteModel],
    name: &str,
    keep: Option<Id>,
) -> String {
    let stripped = name.replace('"', "");
    let trimmed = stripped.trim();
    let mut candidate = trimmed.to_owned();
    while models.iter().any(|model| {
        Some(model.id) != keep && model.name.eq_ignore_ascii_case(&candidate)
    }) {
        candidate.push('+');
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::FieldPlan;
    use super::field_plan;
    use super::rewrite_template;
    use super::template_plan;
    use super::unique_model_name;
    use ranki_model::StockModelKind;
    use std::slice;

    fn names(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn rename(before: &str, after: &str) -> FieldPlan {
        field_plan(&names(&["Front", before]), &names(&["Front", after]))
    }

    #[test]
    fn a_rename_keeps_the_field_position() {
        let plan = rename("Back", "Answer");
        assert_eq!(plan.slots, [Some(0), Some(1)]);
        assert_eq!(
            plan.renames,
            [(String::from("Back"), String::from("Answer"))]
        );
        assert_eq!(plan.removed, Vec::<String>::new());
        assert!(!plan.needs_write(), "a rename moves no note text");
    }

    #[test]
    fn adding_a_field_matches_the_rest_by_name() {
        let plan = field_plan(
            &names(&["Front", "Back"]),
            &names(&["Front", "Extra", "Back"]),
        );
        assert_eq!(plan.slots, [Some(0), None, Some(1)]);
        assert!(plan.needs_write());
    }

    #[test]
    fn removing_a_field_drops_its_text() {
        let plan = field_plan(
            &names(&["Front", "Middle", "Back"]),
            &names(&["Front", "Back"]),
        );
        assert_eq!(plan.slots, [Some(0), Some(2)]);
        assert_eq!(plan.removed, names(&["Middle"]));
        assert!(plan.needs_write());
    }

    #[test]
    fn a_template_edit_reads_its_ordinals() {
        let before = StockModelKind::BasicAndReversed.definition();
        let mut after = before.clone();
        after.templates.truncate(1);
        after.template_ordinals.truncate(1);
        let removed = template_plan(&before, &after);
        assert_eq!(removed.removed, [1]);
        assert_eq!(removed.added, Vec::<u16>::new());
        let unchanged = template_plan(&after, &after);
        assert_eq!(unchanged.removed, Vec::<u16>::new());
        assert_eq!(unchanged.added, Vec::<u16>::new());
    }

    #[test]
    fn a_renamed_field_follows_into_the_templates() {
        let plan = rename("Back", "Answer");
        assert_eq!(
            rewrite_template("{{Front}} {{Back}}", &plan),
            "{{Front}} {{Answer}}"
        );
        assert_eq!(
            rewrite_template("{{#Back}}{{type:Back}}{{/Back}}", &plan),
            "{{#Answer}}{{type:Answer}}{{/Answer}}"
        );
        assert_eq!(
            rewrite_template("<hr id=answer>{{FrontSide}}", &plan),
            "<hr id=answer>{{FrontSide}}"
        );
    }

    #[test]
    fn a_removed_field_loses_its_reference_and_keeps_its_condition_text() {
        let plan = field_plan(&names(&["Front", "Hint"]), &names(&["Front"]));
        assert_eq!(
            rewrite_template(
                "{{Front}}{{#Hint}}<div>{{Hint}}</div>{{/Hint}}",
                &plan
            ),
            "{{Front}}<div></div>"
        );
    }

    #[test]
    fn a_saved_name_is_made_unique() {
        let model = StockModelKind::Basic.definition();
        assert_eq!(
            unique_model_name(slice::from_ref(&model), "Basic", None),
            "Basic+"
        );
        assert_eq!(
            unique_model_name(slice::from_ref(&model), "Basic", Some(model.id)),
            "Basic"
        );
        assert_eq!(
            unique_model_name(&[], "  Vocabulary  ", None),
            "Vocabulary"
        );
    }
}
