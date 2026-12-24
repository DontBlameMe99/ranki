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
use crate::col::Graves;
use crate::col::col_stamp;
use crate::col::write_col_metadata;
use crate::col::write_graves;
use crate::conn::Query;
use crate::conn::backend;
use crate::conn::invalid;
use crate::ids::ColStamp;
use crate::ids::delete_model_tables;
use crate::ids::fresh_id;
use crate::ids::fresh_model_id;
use crate::ids::insert_model_tables;
use crate::ids::models_in_tables;
use crate::ids::models_json_installing;
use crate::ids::models_json_without;
use crate::ids::update_model_tables;
use crate::ops::decks::delete_cards;
use crate::ops::notes::normalize_note_text;
use crate::ops::queue::{next_position, set_next_position};
use crate::records;

impl Collection {
    pub fn add_model(
        &mut self,
        model: &NoteModel,
    ) -> Result<NoteModel, StoreError> {
        let transaction = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(backend)?;
        let col = records::read_col(&transaction)?;
        let existing = if models_in_tables(&transaction, &col)? {
            records::models_from_tables(&transaction)?
        } else {
            records::models_from_json(&col.models)?
        };
        let mut stored = model.clone();
        stored.id = fresh_model_id(&transaction, &existing)?;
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
        let stamp = col_stamp(&col)?;
        let tables = models_in_tables(&transaction, &col)?;
        let json = if tables { None } else { Some(col.models) };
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

    pub fn save_model(&mut self, model: &NoteModel) -> Result<(), StoreError> {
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
        let edited = edited_model(stored, &fields);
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
                &FieldRewrite {
                    model: &edited,
                    plan: &fields,
                    stamp: &stamp,
                    normalize_text,
                },
            )?;
        }
        let mut removed_cards = Vec::new();
        if !templates.removed.is_empty() || !templates.added.is_empty() {
            removed_cards =
                remove_model_cards(&transaction, old.id, &templates)?;
            fill_model_cards(
                &transaction,
                &CardFill {
                    model: &edited,
                    plan: &templates,
                    stamp: &stamp,
                },
            )?;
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

    pub fn drop_model(&mut self, id: Id) -> Result<(), StoreError> {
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
        let card_ids = Query::new(
            "SELECT id FROM cards WHERE nid IN \
             (SELECT id FROM notes WHERE mid = ?1)",
            [id],
        )
        .fetch_all(&transaction, |row| row.get(0))?;
        let note_ids = Query::new("SELECT id FROM notes WHERE mid = ?1", [id])
            .fetch_all(&transaction, |row| row.get(0))?;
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

pub fn models_with_cards(conn: &Connection) -> Result<Vec<Id>, StoreError> {
    Query::new(
        "SELECT DISTINCT n.mid FROM cards c JOIN notes n ON n.id = c.nid",
        [],
    )
    .fetch_all(conn, |row| row.get(0))
}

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
        let merged = models_json_installing(models, row.model, row.stamp)?;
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

#[derive(Debug, Default)]
struct FieldPlan {
    slots: Vec<Option<usize>>,
    renames: Vec<(String, String)>,
    removed: Vec<String>,
}

impl FieldPlan {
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

struct FieldRewrite<'a> {
    model: &'a NoteModel,
    plan: &'a FieldPlan,
    stamp: &'a ColStamp,
    normalize_text: bool,
}

fn rewrite_note_fields(
    conn: &Connection,
    rewrite: &FieldRewrite<'_>,
) -> Result<(), StoreError> {
    let sort_index = usize::from(rewrite.model.sort_field_index);
    let mut statement = conn
        .prepare("SELECT id, flds FROM notes WHERE mid = ?1")
        .map_err(backend)?;
    let rows = statement
        .query_map([rewrite.model.id], |row| {
            Ok((row.get::<_, Id>(0)?, row.get::<_, Value>(1)?))
        })
        .map_err(backend)?;
    let mut updates = Vec::new();
    for row in rows {
        let (id, flds) = row.map_err(backend)?;
        let stored = anki::decode_fields(&records::text(flds));
        let fields: Vec<String> = rewrite
            .plan
            .slots
            .iter()
            .map(|slot| {
                slot.and_then(|index| stored.get(index).cloned())
                    .unwrap_or_default()
            })
            .collect();
        let sort_field =
            anki::sort_field_with(&fields, sort_index, rewrite.normalize_text);
        let first = fields.first().map_or("", String::as_str);
        let checksum = anki::checksum_with(first, rewrite.normalize_text);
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
            params![
                flds,
                sort_field,
                checksum,
                rewrite.stamp.now_secs,
                rewrite.stamp.usn,
                id
            ],
        )
        .map_err(backend)?;
    }
    Ok(())
}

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

struct CardFill<'a> {
    model: &'a NoteModel,
    plan: &'a TemplatePlan,
    stamp: &'a ColStamp,
}

fn fill_model_cards(
    transaction: &Transaction<'_>,
    fill: &CardFill<'_>,
) -> Result<(), StoreError> {
    let mut next = next_position(transaction)?;
    let mut statement = transaction
        .prepare("SELECT id, flds FROM notes WHERE mid = ?1 ORDER BY id")
        .map_err(backend)?;
    let rows = statement
        .query_map([fill.model.id], |row| {
            Ok((row.get::<_, Id>(0)?, row.get::<_, Value>(1)?))
        })
        .map_err(backend)?;
    let mut missing: Vec<(Id, Vec<u16>)> = Vec::new();
    for row in rows {
        let (note_id, flds) = row.map_err(backend)?;
        let fields = anki::decode_fields(&records::text(flds));
        let wanted = fill.model.card_ordinals(&fields);
        let mut ords: Vec<u16> = wanted
            .iter()
            .copied()
            .filter(|ord| fill.plan.added.contains(ord))
            .collect();
        if ords.is_empty() && !has_cards(transaction, note_id)? {
            ords.push(fallback_ordinal(fill.model));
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
            records::NewCardRow {
                card_id,
                note_id,
                deck_id,
                ordinal: i64::from(ord),
                modified: fill.stamp.now_secs,
                usn: fill.stamp.usn,
                due,
            }
            .insert(transaction)?;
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

fn fallback_ordinal(model: &NoteModel) -> u16 {
    if model.is_cloze() {
        return 0;
    }
    template_ordinals(model)
        .first()
        .copied()
        .unwrap_or_default()
}

struct DropPlan<'a> {
    plan: &'a FieldPlan,
    flags: Vec<bool>,
    stack: Vec<(usize, String)>,
}

impl<'a> DropPlan<'a> {
    fn new(references: &[Reference], plan: &'a FieldPlan) -> Self {
        Self {
            plan,
            flags: vec![false; references.len()],
            stack: Vec::new(),
        }
    }

    fn scan(&mut self, references: &[Reference]) {
        for (index, reference) in references.iter().enumerate() {
            self.visit(index, reference);
        }
    }

    fn visit(&mut self, index: usize, reference: &Reference) {
        match reference.kind {
            RefKind::Open => self.open(index, reference),
            RefKind::Close => self.close(index, reference),
            RefKind::Value => self.value(index, reference),
        }
    }

    fn open(&mut self, index: usize, reference: &Reference) {
        if self.is_removed(reference) {
            self.mark(index);
            self.stack.push((index, reference.key.clone()));
        }
    }

    fn close(&mut self, index: usize, reference: &Reference) {
        let found = self
            .stack
            .iter()
            .rposition(|(_, key)| key == &reference.key);
        if let Some(position) = found {
            let open = self.stack.remove(position).0;
            self.mark(index);
            self.mark(open);
        }
    }

    fn value(&mut self, index: usize, reference: &Reference) {
        if self.is_removed(reference) {
            self.mark(index);
        }
    }

    fn is_removed(&self, reference: &Reference) -> bool {
        self.plan.removed.iter().any(|name| name == &reference.key)
    }

    fn mark(&mut self, index: usize) {
        if let Some(flag) = self.flags.get_mut(index) {
            *flag = true;
        }
    }

    fn dropped(&self, index: usize) -> bool {
        self.flags.get(index).copied().unwrap_or(true)
    }
}

fn render_reference(plan: &FieldPlan, reference: &Reference) -> String {
    plan.renames
        .iter()
        .find_map(|(before, after)| {
            (before == &reference.key).then(|| reference.renamed(after))
        })
        .unwrap_or_else(|| reference.raw.clone())
}

fn rewrite_template(text: &str, plan: &FieldPlan) -> String {
    if plan.renames.is_empty() && plan.removed.is_empty() {
        return text.to_owned();
    }
    let references = references(text);
    let mut drop = DropPlan::new(&references, plan);
    drop.scan(&references);
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (index, reference) in references.iter().enumerate() {
        out.push_str(text.get(cursor..reference.start).unwrap_or_default());
        if !drop.dropped(index) {
            out.push_str(&render_reference(plan, reference));
        }
        cursor = reference.end;
    }
    out.push_str(text.get(cursor..).unwrap_or_default());
    out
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
    prefix: String,
    start: usize,
    end: usize,
}

impl Reference {
    fn renamed(&self, name: &str) -> String {
        format!("{{{{{}{name}}}}}", self.prefix)
    }
}

fn marker_of(inner: &str) -> (RefKind, &str, &str) {
    if let Some(rest) = inner.strip_prefix('#') {
        return (RefKind::Open, "#", rest);
    }
    if let Some(rest) = inner.strip_prefix('^') {
        return (RefKind::Open, "^", rest);
    }
    if let Some(rest) = inner.strip_prefix('/') {
        return (RefKind::Close, "/", rest);
    }
    (RefKind::Value, "", inner)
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

fn edited_model(stored: NoteModel, fields: &FieldPlan) -> NoteModel {
    NoteModel {
        templates: stored
            .templates
            .iter()
            .map(|template| CardTemplate {
                name: template.name.clone(),
                question_format: rewrite_template(
                    &template.question_format,
                    fields,
                ),
                answer_format: rewrite_template(
                    &template.answer_format,
                    fields,
                ),
                ord: template.ord,
            })
            .collect(),
        ..stored
    }
}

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
