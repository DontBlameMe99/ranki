use crate::Collection;
use crate::TagsCache;
use crate::anki;
use crate::answers::DuePlan;
use crate::answers::ReschedulePlan;
use crate::answers::bury_card;
use crate::answers::bury_cards;
use crate::answers::forget_cards;
use crate::answers::reschedule_cards;
use crate::answers::set_due_cards;
use crate::answers::suspend_card;
use crate::answers::unbury_cards;
use crate::answers::write_card;
use crate::col::ColStamp;
use crate::col::Graves;
use crate::col::col_mod;
use crate::col::col_stamp;
use crate::col::ensure_due_indexes;
use crate::col::legacy_scheduler_v1;
use crate::col::read_stamps;
use crate::col::update_col;
use crate::col::upgrade_scheduler_v2;
use crate::col::uses_deck_table;
use crate::col::write_col_metadata;
use crate::col::write_graves;
use crate::col::write_modification;
use crate::conn::backend;
use crate::conn::configure_connection;
use crate::conn::invalid;
use crate::conn::register_collations;
use crate::conn::register_functions;
use crate::decks::add_deck_stats;
use crate::decks::cards_in_decks;
use crate::decks::deck_card_counts;
use crate::decks::deck_creation_plan;
use crate::decks::deck_list_from;
use crate::decks::deck_subtree_ids;
use crate::decks::decks_json_without;
use crate::decks::delete_cards;
use crate::decks::delete_from_deck_table;
use crate::decks::record_forecast_count;
use crate::decks::rename_in_deck_table;
use crate::decks::rename_plan;
use crate::decks::renamed_decks_json;
use crate::decks::sql_params;
use crate::decks::stats_from_counts;
use crate::decks::validate_deck_name;
use crate::exam;
use crate::ids::fresh_deck_id;
use crate::ids::fresh_id;
use crate::ids::fresh_model_id;
use crate::ids::insert_model_tables;
use crate::ids::models_in_tables;
use crate::ids::models_json_installing;
use crate::ids::placeholders;
use crate::notes;
use crate::notes::DuplicateCheck;
use crate::notes::delete_orphan_notes;
use crate::notes::normalize_note_text;
use crate::notetypes::models_with_cards;
use crate::options;
use crate::options::f32_to_ease;
use crate::queue;
use crate::records;
use crate::restore;
use crate::scheduling::clamped_retention;
use crate::scheduling::next_position;
use crate::scheduling::read_deck_steps;
use crate::scheduling::set_next_position;
use crate::scheduling::timing_config;
use crate::schema;
use crate::search::PlainMatch;
use crate::tags;
use ranki_model::AddNoteOptions;
use ranki_model::AnkiConfig;
use ranki_model::Card;
use ranki_model::CardWithNote;
use ranki_model::DEFAULT_DECK_ID;
use ranki_model::Deck;
use ranki_model::DeckFsrsConfig;
use ranki_model::DeckKind;
use ranki_model::DeckPreset;
use ranki_model::DeckSettings;
use ranki_model::DeckStats;
use ranki_model::DeckSteps;
use ranki_model::DeckTotals;
use ranki_model::DueCardsQuery;
use ranki_model::DueForecast;
use ranki_model::ExamPlan;
use ranki_model::ExamStatus;
use ranki_model::FilteredDeck;
use ranki_model::Id;
use ranki_model::LoadBalance;
use ranki_model::NewNote;
use ranki_model::Note;
use ranki_model::NoteModel;
use ranki_model::RemovedCards;
use ranki_model::RevLog;
use ranki_model::ReviewDecision;
use ranki_model::StockModelKind;
use ranki_model::Store;
use ranki_model::StoreError;
use ranki_model::TagEdit;
use ranki_model::Timing;
use rusqlite::Connection;
use rusqlite::OpenFlags;
use rusqlite::OptionalExtension;
use rusqlite::Transaction;
use rusqlite::TransactionBehavior;
use rusqlite::params;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;
use serde_json::Value as Json;
use serde_json::json;
use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::ffi::OsString;
use std::fs;
use std::fs::File;
use std::io;
use std::path::Path;
use std::path::PathBuf;
use std::str;

struct PreparedNote {
    model_id: Id,
    normalize_text: bool,
    fields: Vec<String>,
    checksum: i32,
    legacy_sum: i32,
    stripped_first: String,
    legacy_first: String,
}

impl PreparedNote {
    fn duplicate_check<'a>(
        &'a self,
        scope: &'a ranki_model::DuplicateScope,
    ) -> DuplicateCheck<'a> {
        DuplicateCheck {
            model_id: self.model_id,
            checksum: self.checksum,
            legacy_sum: self.legacy_sum,
            first_field: &self.stripped_first,
            legacy_first: &self.legacy_first,
            normalize_text: self.normalize_text,
            scope,
        }
    }
}

fn prepare_new_note(
    note: &NewNote,
    normalize_text: bool,
) -> Result<PreparedNote, StoreError> {
    let mut fields = note.fields.clone();
    for field in &mut fields {
        anki::normalize_field(field, normalize_text);
    }
    let first = fields.first().map_or("", String::as_str);
    let checksum = anki::checksum_with(first, normalize_text);
    let original_first = note.fields.first().map_or("", String::as_str);
    let legacy_sum = anki::legacy_checksum(original_first);
    let stripped_first =
        anki::strip_html_preserving_media_filenames_with(first, normalize_text);
    let legacy_first = anki::legacy_field_text(original_first);
    if stripped_first.trim().is_empty() {
        return Err(invalid("empty question"));
    }
    Ok(PreparedNote {
        model_id: note.model_id,
        normalize_text,
        fields,
        checksum,
        legacy_sum,
        stripped_first,
        legacy_first,
    })
}

fn random_insert_enabled(transaction: &Connection, deck_id: Id) -> bool {
    let Ok(decks) = options::effective_decks(transaction) else {
        return false;
    };
    let Some(deck) = decks.into_iter().find(|deck| deck.id == deck_id) else {
        return false;
    };
    let Ok(presets) = options::presets(transaction) else {
        return false;
    };
    presets
        .into_iter()
        .find(|preset| preset.id == deck.preset_id)
        .is_some_and(|preset| preset.new_card_insert_order == 1)
}

fn deck_is_nested(name: &str, names: &HashSet<&str>) -> bool {
    name.match_indices("::").any(|(index, _)| {
        name.get(..index)
            .is_some_and(|prefix| names.contains(&prefix))
    })
}

fn deck_json_document(
    modern: bool,
    col_decks: &str,
) -> Result<Option<Json>, StoreError> {
    if modern {
        return Ok(None);
    }
    let value: Json = serde_json::from_str(col_decks)
        .map_err(|error| invalid(error.to_string()))?;
    if !value.is_object() {
        return Err(invalid("decks is not an object"));
    }
    Ok(Some(value))
}

fn decks_json_text(
    modern: bool,
    json_decks: Option<&Json>,
) -> Result<Option<String>, StoreError> {
    if modern {
        return Ok(None);
    }
    let text = serde_json::to_string(&json_decks)
        .map_err(|error| invalid(error.to_string()))?;
    Ok(Some(text))
}

type DeckEntry = (Id, String);

struct DeckCreation<'a> {
    transaction: &'a Connection,
    stamp: &'a ColStamp,
    modern: bool,
    json_decks: Option<Json>,
    next_id: Id,
}

impl DeckCreation<'_> {
    fn create_entry(
        &mut self,
        deck_name: &str,
    ) -> Result<DeckEntry, StoreError> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        if self.modern {
            self.insert_modern(id, deck_name)?;
        } else {
            self.insert_json(id, deck_name);
        }
        Ok((id, deck_name.to_owned()))
    }

    fn insert_modern(&self, id: Id, deck_name: &str) -> Result<(), StoreError> {
        self.transaction
            .execute(
                "INSERT INTO decks (id, name, mtime_secs, usn, common, kind) VALUES (?1, ?2, \
                 ?3, ?4, ?5, ?6)",
                params![
                    id,
                    anki::encode_deck_name(deck_name),
                    self.stamp.now_secs,
                    self.stamp.usn,
                    Vec::<u8>::new(),
                    anki::normal_deck_kind(1),
                ],
            )
            .map_err(backend)?;
        Ok(())
    }

    fn insert_json(&mut self, id: Id, deck_name: &str) {
        let Some(object) =
            self.json_decks.as_mut().and_then(Json::as_object_mut)
        else {
            return;
        };
        let _ = object.insert(
            id.to_string(),
            json!({"id": id, "name": deck_name, "usn": self.stamp.usn, "mod": self.stamp.now_secs, "conf": 1, "desc": "", "dyn": 0, "collapsed": false, "browserCollapsed": false, "lrnToday": [0, 0], "revToday": [0, 0], "newToday": [0, 0], "timeToday": [0, 0], "extendNew": 0, "extendRev": 0}),
        );
    }
}

fn create_deck_entries(
    creator: &mut DeckCreation<'_>,
    plan: &[(String, Option<Id>)],
) -> Result<Vec<DeckEntry>, StoreError> {
    let mut created = Vec::new();
    for (deck_name, existing) in plan {
        if existing.is_none() {
            created.push(creator.create_entry(deck_name)?);
        }
    }
    Ok(created)
}

fn load_cards_chunk(
    conn: &Connection,
    chunk: &[Id],
) -> Result<Vec<Card>, StoreError> {
    let list = placeholders(1, chunk.len());
    let sql = format!(
        "SELECT {} FROM cards WHERE id IN ({list})",
        records::CARD_COLUMNS
    );
    let mut statement = conn.prepare(&sql).map_err(backend)?;
    let rows = statement
        .query_map(
            params_from_iter(chunk.iter().copied()),
            records::card_from_row,
        )
        .map_err(backend)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(backend)
}

fn fill_cards_chunk(
    conn: &Connection,
    chunk: &[Id],
    cards: &mut HashMap<Id, Card>,
) -> Result<(), StoreError> {
    for card in load_cards_chunk(conn, chunk)? {
        let _ = cards.insert(card.id, card);
    }
    Ok(())
}

fn load_notes_chunk(
    conn: &Connection,
    chunk: &[Id],
) -> Result<Vec<Note>, StoreError> {
    let list = placeholders(1, chunk.len());
    let sql = format!(
        "SELECT id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, \
         data FROM notes WHERE id IN ({list})"
    );
    let mut statement = conn.prepare(&sql).map_err(backend)?;
    let rows = statement
        .query_map(
            params_from_iter(chunk.iter().copied()),
            records::note_from_row,
        )
        .map_err(backend)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(backend)
}

fn fill_notes_chunk(
    conn: &Connection,
    chunk: &[Id],
    notes: &mut HashMap<Id, Note>,
) -> Result<(), StoreError> {
    for note in load_notes_chunk(conn, chunk)? {
        let _ = notes.insert(note.id, note);
    }
    Ok(())
}

fn card_with_note(
    cards: &HashMap<Id, Card>,
    notes: &HashMap<Id, Note>,
    id: Id,
) -> Option<(Card, Note)> {
    let card = cards.get(&id)?;
    let note = notes.get(&card.note_id)?;
    Some((card.clone(), note.clone()))
}

fn dedup_card_ids(ids: &[Id]) -> Vec<Id> {
    let mut unique = Vec::with_capacity(ids.len());
    let mut seen = HashSet::with_capacity(ids.len());
    for id in ids {
        if seen.insert(*id) {
            unique.push(*id);
        }
    }
    unique
}

fn take_found_cards(
    unique: &[Id],
    found: &mut HashMap<Id, Card>,
) -> Result<Vec<Card>, StoreError> {
    unique
        .iter()
        .map(|id| {
            found
                .remove(id)
                .ok_or_else(|| StoreError::NotFound(format!("card {id}")))
        })
        .collect()
}

fn valid_retention(value: f32) -> bool {
    (0.7..=0.99).contains(&value)
}

fn valid_steps(steps: &[f32]) -> bool {
    steps.iter().all(|step| {
        step.is_finite() && *step > 0. && *step <= ranki_model::MAX_STEP_MINUTES
    })
}

fn copy_collection_file(
    source: &Path,
    destination: &Path,
) -> Result<(), StoreError> {
    let mut input = File::open(source).map_err(|error| {
        backend(format!(
            "cannot read collection at {}: {error}",
            source.display()
        ))
    })?;
    let mut output = File::create(destination).map_err(|error| {
        backend(format!("cannot create scratch file: {error}"))
    })?;
    let _ = io::copy(&mut input, &mut output).map_err(|error| {
        backend(format!(
            "cannot read collection at {}: {error}",
            source.display()
        ))
    })?;
    Ok(())
}

fn copy_collection_into(
    path: &Path,
    name: &OsStr,
    scratch: &Path,
) -> Result<PathBuf, StoreError> {
    let target = scratch.join(name);
    copy_collection_file(path, &target)?;
    for suffix in ["-wal", "-journal"] {
        let mut sidecar = name.to_os_string();
        sidecar.push(suffix);
        let source = path.with_file_name(&sidecar);
        if source.is_file() {
            copy_collection_file(&source, &scratch.join(sidecar))?;
        }
    }
    Ok(target)
}

impl Collection {
    fn validate_new_note(
        &self,
        note: &NewNote,
    ) -> Result<NoteModel, StoreError> {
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
        if !self.deck_subtree(note.deck_id)?.contains(&note.deck_id) {
            return Err(StoreError::NotFound(format!("deck {}", note.deck_id)));
        }
        if self.effective_decks()?.iter().any(|deck| {
            deck.id == note.deck_id && deck.kind == DeckKind::Filtered
        }) {
            return Err(invalid("cannot add a note to a filtered deck"));
        }
        Ok(model)
    }
    fn with_transaction<T>(
        &mut self,
        run: impl FnOnce(&Transaction) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let transaction = self.conn.transaction().map_err(backend)?;
        let value = run(&transaction)?;
        transaction.commit().map_err(backend)?;
        Ok(value)
    }

    pub fn capped_stats(
        &self,
        deck_id: Option<Id>,
        now_secs: i64,
    ) -> Result<DeckStats, StoreError> {
        let totals: HashMap<Id, DeckStats> =
            self.deck_stats(now_secs)?.into_iter().collect();
        if let Some(id) = deck_id {
            return totals.get(&id).map_or_else(
                || self.stats(Some(id), now_secs),
                |stats| Ok(*stats),
            );
        }
        let decks = self.deck_list()?;
        if decks.is_empty() {
            return self.stats(None, now_secs);
        }
        let names: HashSet<&str> =
            decks.iter().map(|deck| deck.name.as_str()).collect();
        let mut sum = DeckStats::default();
        for deck in decks
            .iter()
            .filter(|deck| !deck_is_nested(&deck.name, &names))
        {
            add_deck_stats(
                &mut sum,
                totals.get(&deck.id).copied().unwrap_or_default(),
            );
        }
        Ok(sum)
    }
}

impl Store for Collection {
    fn decks(&self) -> Result<Vec<Deck>, StoreError> {
        let decks = self.deck_list()?;
        if decks.len() <= 1 {
            return Ok(decks);
        }
        let Some(default) =
            decks.iter().find(|deck| deck.id == DEFAULT_DECK_ID)
        else {
            return Ok(decks);
        };
        let child_prefix = format!("{}::", default.name);
        if decks
            .iter()
            .any(|deck| deck.name.starts_with(&child_prefix))
        {
            return Ok(decks);
        }
        let occupied = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM cards WHERE did = ?1)",
                [DEFAULT_DECK_ID],
                |row| row.get::<_, bool>(0),
            )
            .map_err(backend)?;
        if occupied {
            return Ok(decks);
        }
        Ok(decks
            .into_iter()
            .filter(|deck| deck.id != DEFAULT_DECK_ID)
            .collect())
    }

    fn anki_config(&self) -> Result<AnkiConfig, StoreError> {
        let rollover = timing_config(&self.conn)?.rollover.unwrap_or(4).min(23);
        Ok(AnkiConfig { rollover })
    }

    fn set_rollover(&mut self, hour: u8) -> Result<(), StoreError> {
        self.write_rollover(hour)
    }

    fn deck_presets(&self) -> Result<Vec<DeckPreset>, StoreError> {
        self.presets()
    }

    fn deck_fsrs_config(
        &self,
        deck_id: Id,
    ) -> Result<Option<DeckFsrsConfig>, StoreError> {
        let decks = self.effective_decks()?;
        let Some(deck) = decks.iter().find(|deck| deck.id == deck_id) else {
            return Ok(None);
        };
        let Some(preset) = self.preset(deck.preset_id)? else {
            return Ok(None);
        };
        Ok(Some(DeckFsrsConfig {
            params: preset.fsrs_params().to_vec(),
            maximum_interval: i32::try_from(preset.maximum_interval)
                .unwrap_or(i32::MAX),
        }))
    }

    fn write_preset(&mut self, preset: &DeckPreset) -> Result<(), StoreError> {
        Self::write_preset(self, preset)
    }

    fn exam_plans(&self) -> Result<Vec<ExamPlan>, StoreError> {
        let modified = col_mod(&self.conn)?;
        if self.exam_empty_at.get() == Some(modified) {
            return Ok(Vec::new());
        }
        let plans = exam::read_exam_plans(&self.conn)?;
        if plans.is_empty() {
            self.exam_empty_at.set(Some(modified));
        }
        Ok(plans)
    }

    fn write_exam_plan(&mut self, plan: &ExamPlan) -> Result<(), StoreError> {
        exam::write_exam_plan(self, plan)
    }

    fn delete_exam_plan(&mut self, deck: Id) -> Result<bool, StoreError> {
        exam::delete_exam_plan(self, deck)
    }

    fn exam_status(
        &self,
        now_secs: i64,
    ) -> Result<Vec<ExamStatus>, StoreError> {
        exam::exam_status(self, now_secs)
    }

    fn exam_preview(
        &self,
        plan: &ExamPlan,
        now_secs: i64,
    ) -> Result<ExamStatus, StoreError> {
        exam::exam_preview(self, plan, now_secs)
    }

    fn create_deck(&mut self, name: &str) -> Result<Deck, StoreError> {
        let requested = validate_deck_name(name)?;
        // Snapshot inside the write transaction: writing a stale decks document later would erase a concurrent deck.
        let transaction = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(backend)?;
        let decks = deck_list_from(&transaction)?;
        if decks
            .iter()
            .any(|deck| deck.name.eq_ignore_ascii_case(requested))
        {
            return Err(invalid(format!("deck already exists: {requested}")));
        }
        let plan = deck_creation_plan(&decks, requested);
        let col = records::read_col(&transaction)?;
        let stamp = col_stamp(&col)?;
        let modern = uses_deck_table(&transaction, &col)?;
        let missing = plan.iter().filter(|entry| entry.1.is_none()).count();
        let next_id = fresh_deck_id(&transaction, &decks, missing)?;
        let json_decks = deck_json_document(modern, &col.decks)?;
        let mut creator = DeckCreation {
            transaction: &transaction,
            stamp: &stamp,
            modern,
            json_decks,
            next_id,
        };
        let mut created = create_deck_entries(&mut creator, &plan)?;
        let json_decks = creator.json_decks;
        let decks_json = decks_json_text(modern, json_decks.as_ref())?;
        write_col_metadata(&transaction, &stamp, decks_json.as_deref())?;
        transaction.commit().map_err(backend)?;
        let (id, name) = created.pop().ok_or_else(|| {
            StoreError::InvalidData("deck hierarchy already exists".into())
        })?;
        Ok(Deck {
            id,
            name,
            description: String::new(),
        })
    }

    fn filtered_deck(
        &self,
        deck_id: Id,
    ) -> Result<Option<FilteredDeck>, StoreError> {
        Self::filtered_deck(self, deck_id)
    }

    fn create_filtered_deck(
        &mut self,
        name: &str,
        definition: &FilteredDeck,
    ) -> Result<(Id, usize), StoreError> {
        Self::create_filtered_deck(self, name, definition)
    }

    fn create_filtered_deck_allowing_empty(
        &mut self,
        name: &str,
        definition: &FilteredDeck,
    ) -> Result<(Id, usize), StoreError> {
        Self::create_filtered_deck_allowing_empty(self, name, definition)
    }

    fn update_filtered_deck(
        &mut self,
        deck_id: Id,
        definition: &FilteredDeck,
    ) -> Result<usize, StoreError> {
        Self::update_filtered_deck(self, deck_id, definition)
    }

    fn update_filtered_deck_allowing_empty(
        &mut self,
        deck_id: Id,
        definition: &FilteredDeck,
    ) -> Result<usize, StoreError> {
        Self::update_filtered_deck_allowing_empty(self, deck_id, definition)
    }

    fn rebuild_filtered_deck(
        &mut self,
        deck_id: Id,
    ) -> Result<usize, StoreError> {
        Self::rebuild_filtered_deck(self, deck_id)
    }

    fn empty_filtered_deck(
        &mut self,
        deck_id: Id,
    ) -> Result<usize, StoreError> {
        Self::empty_filtered_deck(self, deck_id)
    }

    fn remove_deck(&mut self, id: Id) -> Result<(), StoreError> {
        if id == DEFAULT_DECK_ID {
            return Err(invalid("the Default deck cannot be removed"));
        }
        if self
            .effective_decks()?
            .iter()
            .any(|deck| deck.id == id && deck.kind == DeckKind::Filtered)
        {
            self.empty_filtered_deck(id)?;
        }
        let transaction = self.conn.transaction().map_err(backend)?;
        let decks = deck_list_from(&transaction)?;
        let Some(root) = decks.iter().find(|deck| deck.id == id) else {
            return Err(StoreError::NotFound(format!("deck {id}")));
        };
        let subtree = deck_subtree_ids(&decks, &root.name);
        let (card_ids, note_ids) = cards_in_decks(&transaction, &subtree)?;
        delete_cards(&transaction, &card_ids)?;
        let deleted_notes = delete_orphan_notes(&transaction, &note_ids)?;

        let col = records::read_col(&transaction)?;
        let stamp = col_stamp(&col)?;
        let modern = uses_deck_table(&transaction, &col)?;
        let decks_json = if modern {
            None
        } else {
            Some(decks_json_without(&col.decks, &subtree)?)
        };
        write_col_metadata(&transaction, &stamp, decks_json.as_deref())?;
        if modern {
            delete_from_deck_table(&transaction, &subtree)?;
        }
        let graves = Graves {
            cards: card_ids,
            notes: deleted_notes,
            decks: subtree,
        };
        write_graves(&transaction, &stamp, &graves)?;
        exam::drop_plans(&transaction, &graves.decks)?;
        transaction.commit().map_err(backend)
    }

    fn rename_deck(&mut self, id: Id, name: &str) -> Result<Deck, StoreError> {
        let new_name = validate_deck_name(name)?;
        let transaction = self.conn.transaction().map_err(backend)?;
        let decks = deck_list_from(&transaction)?;
        let changes = rename_plan(&decks, id, new_name)?;
        let description = decks
            .iter()
            .find(|deck| deck.id == id)
            .map_or(String::new(), |deck| deck.description.clone());
        let col = records::read_col(&transaction)?;
        let stamp = col_stamp(&col)?;
        let modern = uses_deck_table(&transaction, &col)?;
        let decks_json = if modern {
            None
        } else {
            Some(renamed_decks_json(&col.decks, &changes, &stamp)?)
        };
        write_col_metadata(&transaction, &stamp, decks_json.as_deref())?;
        if modern {
            rename_in_deck_table(&transaction, &changes, &stamp)?;
        }
        transaction.commit().map_err(backend)?;
        Ok(Deck {
            id,
            name: new_name.into(),
            description,
        })
    }

    fn models(&self) -> Result<Vec<NoteModel>, StoreError> {
        self.model_list()
    }

    fn models_with_cards(&self) -> Result<Vec<Id>, StoreError> {
        models_with_cards(&self.conn)
    }

    fn model_note_counts(&self) -> Result<HashMap<Id, usize>, StoreError> {
        notes::model_counts(&self.conn)
    }

    fn tags(&self) -> Result<Vec<String>, StoreError> {
        let modified = col_mod(&self.conn)?;
        let registry = tags::registry_names(&self.conn)?;
        let cached = match self.tags_cache.borrow().as_ref() {
            Some(cache)
                if cache.modified == modified && cache.registry == registry =>
            {
                Some(cache.tags.clone())
            }
            Some(_) | None => None,
        };
        if let Some(tags) = cached {
            return Ok(tags);
        }
        let tags = tags::all_from_registry(&self.conn, &registry)?;
        let _ = self.tags_cache.borrow_mut().replace(TagsCache {
            modified,
            registry,
            tags: tags.clone(),
        });
        Ok(tags)
    }

    fn ensure_model(
        &mut self,
        kind: StockModelKind,
    ) -> Result<NoteModel, StoreError> {
        self.install_model(kind)
    }

    fn tag_counts(&self) -> Result<Vec<ranki_model::TagUsage>, StoreError> {
        tags::counts(&self.conn)
    }

    fn unused_tags(&self) -> Result<Vec<String>, StoreError> {
        tags::unused(&self.conn)
    }

    fn rename_tag(
        &mut self,
        from: &str,
        to: &str,
    ) -> Result<usize, StoreError> {
        tags::rename(&self.conn, from, to)
    }

    fn remove_tag(&mut self, tag: &str) -> Result<usize, StoreError> {
        tags::remove(&self.conn, tag)
    }

    fn remove_tags(&mut self, names: &[String]) -> Result<usize, StoreError> {
        tags::remove_many(&self.conn, names)
    }

    fn remove_unused_tags(&mut self) -> Result<usize, StoreError> {
        tags::remove_unused(&self.conn)
    }

    fn register_tag(&mut self, tag: &str) -> Result<String, StoreError> {
        tags::register(&self.conn, tag)
    }

    fn create_model(
        &mut self,
        model: &NoteModel,
    ) -> Result<NoteModel, StoreError> {
        self.add_model(model)
    }

    fn update_model(&mut self, model: &NoteModel) -> Result<(), StoreError> {
        self.save_model(model)
    }

    fn remove_model(&mut self, id: Id) -> Result<(), StoreError> {
        self.drop_model(id)
    }

    fn find_cards(&self, query: &str) -> Result<Vec<Id>, StoreError> {
        let modified = col_mod(&self.conn)?;
        if let Some(cache) = self.search_cache.borrow().as_ref()
            && cache.modified == modified
            && cache.query == query
        {
            return Ok(cache.ids.clone());
        }
        let search = self.search_query_timed(query)?;
        let source = self.card_source(&search)?;
        let sql = format!(
            "SELECT c.id FROM {source} WHERE {} ORDER BY c.id",
            search.clause
        );
        let mut statement = self.conn.prepare_cached(&sql).map_err(backend)?;
        let rows = statement
            .query_map(params_from_iter(search.params), |row| {
                row.get::<_, Id>(0)
            })
            .map_err(backend)?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(row.map_err(backend)?);
        }
        if search.clock_at.is_none() {
            *self.search_cache.borrow_mut() = Some(crate::SearchCache {
                modified,
                query: query.to_owned(),
                ids: ids.clone(),
            });
        }
        Ok(ids)
    }

    fn browse_cards(
        &self,
        query: &str,
    ) -> Result<Vec<ranki_model::BrowseCard>, StoreError> {
        let search =
            self.search_query_timed_with(query, PlainMatch::Everywhere)?;
        let sql = format!(
            "SELECT c.id, c.did, n.sfld, c.due, c.ivl, c.reps, CASE WHEN c.queue = 2 THEN (SELECT crt FROM col WHERE id = 1) + c.due * 86400 ELSE c.due END FROM cards c JOIN notes n ON n.id = c.nid \
             WHERE {} ORDER BY c.id",
            search.clause
        );
        let mut statement = self.conn.prepare_cached(&sql).map_err(backend)?;
        let rows = statement
            .query_map(params_from_iter(search.params), |row| {
                Ok(ranki_model::BrowseCard {
                    // sfld has integer affinity, so a numeric-looking sort field comes back as a number, not text.
                    card_id: row.get(0)?,
                    deck_id: row.get(1)?,
                    sort_field: records::text(row.get::<_, SqlValue>(2)?),
                    due: row.get(3)?,
                    due_key: row.get(6)?,
                    interval: row.get(4)?,
                    reps: row.get(5)?,
                })
            })
            .map_err(backend)?;
        let mut cards = Vec::new();
        for row in rows {
            cards.push(row.map_err(backend)?);
        }
        Ok(cards)
    }

    fn due_cards(
        &self,
        query: DueCardsQuery,
        now_secs: i64,
    ) -> Result<Vec<Card>, StoreError> {
        if let Some(id) = query.deck_id
            && self
                .effective_decks()?
                .iter()
                .any(|deck| deck.id == id && deck.kind == DeckKind::Filtered)
        {
            return self.filtered_due_cards(query, now_secs);
        }
        let (modified, collection_usn): (i64, i64) = self
            .conn
            .query_row("SELECT mod, usn FROM col WHERE id = 1", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .map_err(backend)?;
        let timing = self.timing_full_at(now_secs, modified)?.0;
        let real_today = self
            .timing_full_at(anki::now_secs()?, modified)?
            .0
            .days_elapsed;
        if let Some(cache) = self.due_cache.borrow().as_ref()
            && cache.modified == modified
            && cache.collection_usn == collection_usn
            && cache.deck_id == query.deck_id
            && cache.limit == query.limit
            && cache.now_secs == now_secs
            && cache.real_today == real_today
        {
            return Ok(cache.cards.clone());
        }
        let (mut decks, presets) = self.queue_options()?;
        let plans = self.exam_plans()?;
        if !plans.is_empty() {
            let today = anki::local_day(now_secs)?;
            let stats = self.uncapped_deck_stats(now_secs)?;
            let limits = exam::ExamLimits {
                presets: &presets,
                plans: &plans,
                stats: &stats,
                today,
                collection_day: i64::from(timing.days_elapsed),
            };
            limits.apply(&mut decks);
        }
        let lookup = queue::DeckLookup::new(&decks, &presets);
        let request = queue::QueueRequest {
            deck_id: query.deck_id,
            limit: query.limit,
            now_secs,
            timing,
            real_today,
        };
        let cards = queue::gather_due_cards(&self.conn, &request, &lookup)?;
        let unchanged = self
            .conn
            .query_row("SELECT mod, usn FROM col WHERE id = 1", [], |row| {
                Ok(row.get::<_, i64>(0)? == modified
                    && row.get::<_, i64>(1)? == collection_usn)
            })
            .map_err(backend)?;
        if unchanged {
            *self.due_cache.borrow_mut() = Some(crate::DueCache {
                modified,
                collection_usn,
                deck_id: query.deck_id,
                limit: query.limit,
                now_secs,
                real_today,
                cards: cards.clone(),
            });
        }
        Ok(cards)
    }

    fn deck_cards(&self, deck_id: Id) -> Result<Vec<Card>, StoreError> {
        let decks = self.deck_subtree(deck_id)?;
        if decks.is_empty() {
            return Ok(Vec::new());
        }
        let list = placeholders(1, decks.len());
        let sql = format!(
            "SELECT {} FROM cards WHERE did IN ({list})",
            records::CARD_COLUMNS
        );
        let mut statement = self.conn.prepare(&sql).map_err(backend)?;
        let rows = statement
            .query_map(
                params_from_iter(sql_params(&decks)),
                records::card_from_row,
            )
            .map_err(backend)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(backend)
    }

    fn card(&self, id: Id) -> Result<Option<Card>, StoreError> {
        let sql = format!(
            "SELECT {} FROM cards WHERE id = ?1",
            records::CARD_COLUMNS
        );
        let mut statement = self.conn.prepare_cached(&sql).map_err(backend)?;
        statement
            .query_row([id], records::card_from_row)
            .optional()
            .map_err(backend)
    }

    fn note(&self, id: Id) -> Result<Option<ranki_model::Note>, StoreError> {
        self.conn
            .query_row(
                "SELECT id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data FROM notes \
                 WHERE id = ?1",
                [id],
                records::note_from_row,
            )
            .optional()
            .map_err(backend)
    }

    fn cards_with_notes(
        // One bound parameter per id stays under SQLite's variable limit when an unpaged search matches a whole collection.
        &self,
        ids: &[Id],
    ) -> Result<Vec<CardWithNote>, StoreError> {
        const CHUNK: usize = 1_000;
        let unique_ids: Vec<Id> = ids
            .iter()
            .copied()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if unique_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut cards = HashMap::with_capacity(unique_ids.len());
        for chunk in unique_ids.chunks(CHUNK) {
            fill_cards_chunk(&self.conn, chunk, &mut cards)?;
        }
        if cards.is_empty() {
            return Ok(Vec::new());
        }
        let note_ids: Vec<Id> = cards
            .values()
            .map(|card| card.note_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let mut notes = HashMap::with_capacity(note_ids.len());
        for chunk in note_ids.chunks(CHUNK) {
            fill_notes_chunk(&self.conn, chunk, &mut notes)?;
        }
        let loaded = ids
            .iter()
            .filter_map(|id| card_with_note(&cards, &notes, *id))
            .collect();
        Ok(loaded)
    }

    fn add_note(&mut self, note: &NewNote) -> Result<Vec<Id>, StoreError> {
        self.add_note_with_options(note, &AddNoteOptions::default())
    }

    fn add_note_with_options(
        &mut self,
        note: &NewNote,
        options: &AddNoteOptions,
    ) -> Result<Vec<Id>, StoreError> {
        let model = self.validate_new_note(note)?;
        let normalize_text = normalize_note_text(&self.conn)?;
        let prepared = prepare_new_note(note, normalize_text)?;
        let transaction = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(backend)?;
        if !options.allow_duplicate
            && prepared
                .duplicate_check(&options.duplicate_scope)
                .exists(&transaction)?
        {
            return Err(invalid("duplicate"));
        }
        let PreparedNote {
            fields, checksum, ..
        } = prepared;
        let id = fresh_id(&transaction, "notes")?;
        let guid = anki::guid(id)?;
        let modified = anki::now_secs()?;
        let sort_field = anki::sort_field_with(
            &fields,
            usize::from(model.sort_field_index),
            normalize_text,
        );
        let usn = update_col(&transaction, false)?;
        let tags = tags::canonify(&note.tags, &transaction, usn)?;
        let next_position = next_position(&transaction)?;
        let random_insert = random_insert_enabled(&transaction, note.deck_id);
        transaction
            .execute(
                "INSERT INTO notes (id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, '')",
                params![
                    id,
                    guid,
                    note.model_id,
                    modified,
                    usn,
                    anki::encode_tags(&tags),
                    anki::encode_fields(&fields),
                    sort_field,
                    anki::csum_value(checksum),
                ],
            )
            .map_err(backend)?;
        let ordinals = model.card_ordinals(&fields);
        let mut cards: Vec<Id> = Vec::with_capacity(ordinals.len());
        for (offset, ordinal) in ordinals.into_iter().enumerate() {
            let card_id = fresh_id(&transaction, "cards")?;
            let due = queue::new_card_position(
                next_position,
                i64::try_from(offset).unwrap_or_default(),
                random_insert,
            );
            records::NewCardRow {
                card_id,
                note_id: id,
                deck_id: note.deck_id,
                ordinal: i64::from(ordinal),
                modified,
                usn,
                due,
            }
            .insert(&transaction)?;
            cards.push(card_id);
        }
        set_next_position(
            &transaction,
            next_position
                .saturating_add(i64::try_from(cards.len()).unwrap_or_default()),
        )?;
        transaction.commit().map_err(backend)?;
        Ok(cards)
    }

    fn update_note(
        &mut self,
        note: &Note,
        deck_id: Id,
    ) -> Result<(), StoreError> {
        self.write_note(crate::notes::NoteUpdate::new(
            note,
            Some(deck_id),
            None,
        ))
        .map(drop)
    }

    fn update_note_type(&mut self, note: &Note) -> Result<Vec<Id>, StoreError> {
        self.write_note(crate::notes::NoteUpdate::in_place(note))
    }

    fn edit_note_tags(
        &mut self,
        note_ids: &[Id],
        edit: &TagEdit,
    ) -> Result<usize, StoreError> {
        tags::edit_note_tags(&self.conn, note_ids, edit)
    }

    fn bury_cards(&mut self, ids: &[Id]) -> Result<usize, StoreError> {
        self.with_transaction(|transaction| bury_cards(transaction, ids))
    }

    fn unbury_cards(&mut self, ids: &[Id]) -> Result<usize, StoreError> {
        self.with_transaction(|transaction| unbury_cards(transaction, ids))
    }

    fn forget_cards(
        &mut self,
        ids: &[Id],
        reset_counts: bool,
    ) -> Result<usize, StoreError> {
        self.with_transaction(|transaction| {
            forget_cards(transaction, ids, reset_counts)
        })
    }

    fn reschedule_cards(
        &mut self,
        ids: &[Id],
        interval_days: i32,
    ) -> Result<usize, StoreError> {
        let timing = self.timing(anki::now_secs()?)?;
        let wanted = i64::from(timing.days_elapsed)
            .saturating_add(i64::from(interval_days));
        if wanted > i64::from(i32::MAX) {
            return Err(invalid("reschedule due day is out of range"));
        }
        let due_day = timing.due_from_days(interval_days);
        self.with_transaction(|transaction| {
            reschedule_cards(
                transaction,
                ids,
                &ReschedulePlan {
                    interval_days,
                    due_day,
                },
            )
        })
    }

    fn set_due_cards(
        &mut self,
        ids: &[Id],
        due_day: i64,
    ) -> Result<usize, StoreError> {
        if due_day < 0 {
            return Err(invalid("due day is before the collection start"));
        }
        let timing = self.timing(anki::now_secs()?)?;
        let today = i64::from(timing.days_elapsed);
        self.with_transaction(|transaction| {
            set_due_cards(transaction, ids, &DuePlan { due_day, today })
        })
    }

    fn card_history(
        &self,
        card_id: Id,
        limit: usize,
    ) -> Result<Vec<RevLog>, StoreError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT id, cid, usn, ease, ivl, lastIvl, factor, time, type \
                 FROM revlog WHERE cid = ?1 ORDER BY id DESC LIMIT ?2",
            )
            .map_err(backend)?;
        let rows = statement
            .query_map(
                params![card_id, i64::try_from(limit).unwrap_or(i64::MAX)],
                records::revlog_from_row,
            )
            .map_err(backend)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(backend)
    }

    fn last_reviews(&self, ids: &[Id]) -> Result<HashMap<Id, i64>, StoreError> {
        let mut reviews: HashMap<Id, i64> = HashMap::new();
        if ids.is_empty() {
            return Ok(reviews);
        }
        let placeholders = placeholders(1, ids.len());
        let sql = format!(
            "SELECT cid, MAX(id) FROM revlog WHERE cid IN ({placeholders}) \
             AND ease BETWEEN 1 AND 4 AND (type != 3 OR factor != 0) GROUP BY cid"
        );
        let mut statement = self.conn.prepare(&sql).map_err(backend)?;
        let rows = statement
            .query_map(params_from_iter(ids.iter()), |row| {
                Ok((row.get::<_, Id>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(backend)?;
        for row in rows {
            let (card_id, millis) = row.map_err(backend)?;
            let _ = reviews.insert(card_id, millis.div_euclid(1_000));
        }
        Ok(reviews)
    }

    fn remove_card(&mut self, id: Id) -> Result<(), StoreError> {
        let Some(card) = self.card(id)? else {
            return Err(StoreError::NotFound(format!("card {id}")));
        };
        let transaction = self.conn.transaction().map_err(backend)?;
        delete_cards(&transaction, &[id])?;
        let deleted_notes = delete_orphan_notes(&transaction, &[card.note_id])?;
        let col = records::read_col(&transaction)?;
        let stamp = col_stamp(&col)?;
        write_modification(&transaction, &stamp)?;
        write_graves(
            &transaction,
            &stamp,
            &Graves {
                cards: vec![id],
                notes: deleted_notes,
                decks: Vec::new(),
            },
        )?;
        transaction.commit().map_err(backend)
    }

    fn remove_cards(&mut self, ids: &[Id]) -> Result<RemovedCards, StoreError> {
        if ids.is_empty() {
            return Ok(RemovedCards::default());
        }
        let unique = dedup_card_ids(ids);
        let list = placeholders(1, unique.len());
        let sql = format!(
            "SELECT {} FROM cards WHERE id IN ({list})",
            records::CARD_COLUMNS
        );
        let mut statement = self.conn.prepare(&sql).map_err(backend)?;
        let rows = statement
            .query_map(
                params_from_iter(sql_params(&unique)),
                records::card_from_row,
            )
            .map_err(backend)?;
        let mut found = HashMap::with_capacity(unique.len());
        for row in rows {
            let card: Card = row.map_err(backend)?;
            let _ = found.insert(card.id, card);
        }
        drop(statement);
        let cards = take_found_cards(&unique, &mut found)?;
        let transaction = self.conn.transaction().map_err(backend)?;
        let removed = restore::take_removed(&transaction, &cards)?;
        let col = records::read_col(&transaction)?;
        let stamp = col_stamp(&col)?;
        write_modification(&transaction, &stamp)?;
        write_graves(
            &transaction,
            &stamp,
            &Graves {
                cards: removed.cards.iter().map(|card| card.id).collect(),
                notes: removed.notes.iter().map(|note| note.id).collect(),
                decks: Vec::new(),
            },
        )?;
        transaction.commit().map_err(backend)?;
        Ok(removed)
    }

    fn restore_removed(
        &mut self,
        removed: &RemovedCards,
    ) -> Result<(), StoreError> {
        self.with_transaction(|transaction| {
            restore::restore_removed(transaction, removed)
        })
    }

    fn apply_review(
        &mut self,
        decision: &ReviewDecision,
    ) -> Result<Id, StoreError> {
        self.apply_review_with_leech(decision, false)
            .map(|applied| applied.log_id)
    }

    fn update_card(
        &mut self,
        card: &Card,
        now_secs: i64,
    ) -> Result<(), StoreError> {
        self.with_transaction(|transaction| {
            write_card(transaction, card, now_secs)
        })
    }

    fn suspend_card(&mut self, card: &Card) -> Result<(), StoreError> {
        let now = anki::now_secs()?;
        self.with_transaction(|transaction| {
            suspend_card(transaction, card, now)
        })
    }

    fn bury_card(&mut self, card: &Card) -> Result<(), StoreError> {
        let now = anki::now_secs()?;
        self.with_transaction(|transaction| bury_card(transaction, card, now))
    }

    fn undo_review(
        &mut self,
        before: &Card,
        revlog_id: Id,
    ) -> Result<bool, StoreError> {
        self.undo_review_impl(crate::UndoReview {
            before,
            revlog_id,
            answer_day: None,
            leech_tag_added: false,
        })
    }

    fn stats(
        &self,
        deck_id: Option<Id>,
        now_secs: i64,
    ) -> Result<DeckStats, StoreError> {
        let modified = col_mod(&self.conn)?;
        if let Some(cache) = self.stats_cache.borrow().as_ref()
            && cache.modified == modified
            && cache.deck_id == deck_id
            && cache.now_secs == now_secs
        {
            return Ok(cache.stats);
        }
        let filter = self.deck_filter(deck_id)?;
        if filter.missing {
            return Ok(DeckStats::default());
        }
        let (timing, config) = self.timing_full_at(now_secs, modified)?;
        let today = i64::from(timing.days_elapsed);
        let learn_cutoff = now_secs.saturating_add(config.learn_ahead);
        let (deck_and, deck_where) = if filter.params.is_empty() {
            (String::new(), String::new())
        } else {
            let list = placeholders(3, filter.params.len());
            (
                format!("AND c.did IN ({list})"),
                format!("WHERE c.did IN ({list})"),
            )
        };
        let sql = stats_sql(&deck_and, &deck_where);
        let mut parameters =
            vec![SqlValue::Integer(learn_cutoff), SqlValue::Integer(today)];
        parameters.extend(filter.params);
        let mut statement = self.conn.prepare_cached(&sql).map_err(backend)?;
        let counts: (i64, i64, i64, i64) = statement
            .query_row(params_from_iter(parameters), |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .map_err(backend)?;
        let stats = stats_from_counts((
            Some(counts.0),
            Some(counts.1),
            Some(counts.2),
            counts.3,
        ));
        *self.stats_cache.borrow_mut() = Some(crate::StatsCache {
            modified,
            deck_id,
            now_secs,
            stats,
        });
        Ok(stats)
    }

    fn due_forecast(
        &self,
        days: usize,
        now_secs: i64,
    ) -> Result<DueForecast, StoreError> {
        let mut counts = vec![0_usize; days];
        if days == 0 {
            return Ok(DueForecast {
                counts,
                done_today: 0,
            });
        }
        let timing = self.timing(now_secs)?;
        let today = i64::from(timing.days_elapsed);
        let last = i64::try_from(days)
            .map_err(|_| invalid("forecast too long"))?
            .saturating_sub(1);
        let horizon = today
            .checked_add(last)
            .ok_or_else(|| invalid("forecast overflow"))?;
        let learn_cutoff = now_secs.saturating_add(self.learn_ahead_secs()?);
        let sql = due_forecast_sql();
        let mut statement = self.conn.prepare_cached(&sql).map_err(backend)?;
        let rows = statement
            .query_map(params![today, learn_cutoff, horizon], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(backend)?;
        for row in rows {
            let (day, count) = row.map_err(backend)?;
            let offset = usize::try_from(day.saturating_sub(today))
                .unwrap_or(usize::MAX);
            record_forecast_count(&mut counts, offset, count);
        }
        // Today shows what is left under today's daily limits, the same
        // capped count the deck stats report as due. New cards have no
        // scheduled day, so they only appear here. Later days keep their
        // scheduled counts.
        let capped = self.capped_stats(None, now_secs)?;
        let due_today = capped
            .new_cards
            .saturating_add(capped.learning_cards)
            .saturating_add(capped.review_cards);
        if let Some(slot) = counts.first_mut() {
            *slot = due_today;
        }
        let day_start_ms = timing
            .next_day_at
            .saturating_sub(86_400)
            .saturating_mul(1_000);
        let done_count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(DISTINCT cid) FROM revlog \
             WHERE id > ?1 AND type NOT IN (4, 5)",
                [day_start_ms],
                |row| row.get(0),
            )
            .map_err(backend)?;
        let done_today = usize::try_from(done_count).unwrap_or(usize::MAX);
        Ok(DueForecast { counts, done_today })
    }

    fn deck_stats(&self, now_secs: i64) -> Result<DeckTotals, StoreError> {
        let timing = self.timing(now_secs)?;
        let today = i64::from(timing.days_elapsed);
        let learn_cutoff = now_secs.saturating_add(self.learn_ahead_secs()?);
        let own = deck_card_counts(&self.conn, today, learn_cutoff)?;
        let (decks, presets) = self.queue_options()?;
        let lookup = queue::DeckLookup::new(&decks, &presets);
        let totals =
            queue::QueueTotals::new(&self.conn, &lookup, timing.days_elapsed)
                .capped(&own);
        Ok(decks
            .iter()
            .map(|deck| {
                (deck.id, totals.get(&deck.id).copied().unwrap_or_default())
            })
            .collect())
    }
    fn review_history(&self) -> Result<Vec<RevLog>, StoreError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT id, cid, usn, ease, ivl, lastIvl, factor, time, type \
                 FROM revlog ORDER BY cid, id",
            )
            .map_err(backend)?;
        let rows = statement
            .query_map([], records::revlog_from_row)
            .map_err(backend)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(backend)
    }

    fn review_count_since(&self, cutoff_ms: i64) -> Result<u32, StoreError> {
        let count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM revlog WHERE id > ?1",
                [cutoff_ms],
                |row| row.get(0),
            )
            .map_err(backend)?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    fn deck_steps(&self, deck_id: Id) -> Result<DeckSteps, StoreError> {
        read_deck_steps(&self.conn, deck_id)
    }

    fn preset_for_deck(
        &self,
        deck_id: Id,
    ) -> Result<Option<DeckPreset>, StoreError> {
        let decks = self.effective_decks()?;
        let Some(preset_id) = decks
            .iter()
            .find(|deck| deck.id == deck_id)
            .map(|deck| deck.preset_id)
        else {
            return Ok(None);
        };
        self.preset(preset_id)
    }
    fn max_taken_secs(&self, deck_id: Id) -> Result<u32, StoreError> {
        let decks = self.effective_decks()?;
        let Some(preset_id) = decks
            .iter()
            .find(|deck| deck.id == deck_id)
            .map(|deck| deck.preset_id)
        else {
            return Ok(60);
        };
        Ok(self
            .preset(preset_id)?
            .map_or(60, |preset| preset.max_taken_secs))
    }

    fn desired_retention(
        &self,
        deck_id: Id,
    ) -> Result<Option<f32>, StoreError> {
        let decks = self.effective_decks()?;
        let Some(deck) = decks.iter().find(|deck| deck.id == deck_id) else {
            return Ok(None);
        };
        let preset = self.preset(deck.preset_id)?;
        let retention = deck
            .overrides
            .desired_retention
            .or_else(|| preset.as_ref().map(|item| item.desired_retention))
            .unwrap_or(0.9);
        Ok(Some(clamped_retention(retention)))
    }

    fn initial_ease(&self, deck_id: Id) -> Result<Option<u32>, StoreError> {
        let decks = self.effective_decks()?;
        let Some(preset_id) = decks
            .iter()
            .find(|deck| deck.id == deck_id)
            .map(|deck| deck.preset_id)
        else {
            return Ok(None);
        };
        Ok(self
            .preset(preset_id)?
            .map(|preset| u32::from(f32_to_ease(preset.initial_ease))))
    }

    fn load_balance(
        &self,
        card: &Card,
        timing: &Timing,
    ) -> Result<Option<LoadBalance>, StoreError> {
        self.load_balance_window(card, timing)
    }

    fn load_balancer_enabled(&self) -> Result<bool, StoreError> {
        Self::load_balancer_enabled(self)
    }

    fn fsrs_enabled(&self) -> Result<bool, StoreError> {
        Self::fsrs_enabled(self)
    }

    fn collection_warnings(&self) -> Result<Vec<String>, StoreError> {
        Self::collection_warnings(self)
    }

    fn deck_settings(
        &self,
        deck_id: Id,
    ) -> Result<Option<DeckSettings>, StoreError> {
        let decks = self.effective_decks()?;
        let Some(deck) = decks.iter().find(|deck| deck.id == deck_id) else {
            return Ok(None);
        };
        let Some(preset) = self.preset(deck.preset_id)? else {
            return Ok(None);
        };
        Ok(Some(DeckSettings {
            new_per_day: deck.overrides.new_limit.unwrap_or(preset.new_per_day),
            reviews_per_day: deck
                .overrides
                .review_limit
                .unwrap_or(preset.reviews_per_day),
            learning_steps: preset.learning_steps.clone(),
            relearning_steps: preset.relearning_steps.clone(),
            desired_retention: clamped_retention(
                deck.overrides
                    .desired_retention
                    .unwrap_or(preset.desired_retention),
            ),
        }))
    }

    fn write_deck_settings(
        &mut self,
        deck_id: Id,
        settings: &DeckSettings,
    ) -> Result<(), StoreError> {
        if !valid_retention(settings.desired_retention)
            || settings.learning_steps.is_empty()
            || settings.relearning_steps.is_empty()
            || !valid_steps(&settings.learning_steps)
            || !valid_steps(&settings.relearning_steps)
            || settings.new_per_day > 9999
            || settings.reviews_per_day > 9999
        {
            return Err(invalid("invalid deck settings"));
        }
        let decks = self.effective_decks()?;
        let Some(mut deck) = decks.into_iter().find(|deck| deck.id == deck_id)
        else {
            return Err(StoreError::NotFound(format!("deck {deck_id}")));
        };
        self.ensure_private_preset(&mut deck)?;
        let Some(mut preset) = self.preset(deck.preset_id)? else {
            return Err(StoreError::NotFound(format!(
                "preset {}",
                deck.preset_id
            )));
        };
        preset.new_per_day = settings.new_per_day;
        preset.reviews_per_day = settings.reviews_per_day;
        preset.learning_steps.clone_from(&settings.learning_steps);
        preset
            .relearning_steps
            .clone_from(&settings.relearning_steps);
        preset.desired_retention = settings.desired_retention;
        deck.overrides.new_limit = Some(settings.new_per_day);
        deck.overrides.review_limit = Some(settings.reviews_per_day);
        deck.overrides.desired_retention = Some(settings.desired_retention);
        self.write_preset(&preset)?;
        self.write_deck(&deck)?;
        Ok(())
    }

    fn reschedule_deck(
        &mut self,
        deck_id: Id,
        settings: &ranki_model::Settings,
    ) -> Result<usize, StoreError> {
        self.reschedule_deck_cards(deck_id, settings)
    }

    fn last_review_secs(&self, card_id: Id) -> Result<Option<i64>, StoreError> {
        self.conn
            .query_row(
                "SELECT MAX(id) FROM revlog WHERE cid = ?1 AND ease BETWEEN 1 AND 4 \
                 AND (type != 3 OR factor != 0)",
                [card_id],
                |row| row.get::<_, Option<i64>>(0),
            )
            .map(|stamp| stamp.map(|millis| millis.div_euclid(1_000)))
            .map_err(backend)
    }

    fn collection_created(&self) -> Result<i64, StoreError> {
        Self::collection_created(self)
    }

    fn timing(&self, now_secs: i64) -> Result<Timing, StoreError> {
        Self::timing(self, now_secs)
    }

    fn learn_ahead_secs(&self) -> Result<i64, StoreError> {
        Self::learn_ahead_secs(self)
    }

    fn local_utc_offset(&self, now_secs: i64) -> Result<i32, StoreError> {
        Self::local_utc_offset(self, now_secs)
    }

    fn collection_modified(&self) -> Result<i64, StoreError> {
        Ok(read_stamps(&self.conn)?.modified)
    }
}

impl Collection {
    pub fn create(path: &Path) -> Result<Self, StoreError> {
        if path.exists() {
            return Err(StoreError::InvalidData(format!(
                "collection already exists: {}",
                path.display()
            )));
        }
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .map_err(backend)?;
        register_collations(&conn)?;
        register_functions(&conn)?;
        configure_connection(&conn)?;
        let transaction = conn.transaction().map_err(backend)?;
        for statement in schema::CREATE_STATEMENTS {
            transaction.execute(statement, []).map_err(backend)?;
        }
        let now_secs = anki::now_secs()?;
        let creation_offset = anki::local_minutes_west(now_secs)?;
        let col = schema::default_col(
            now_secs,
            anki::now_ms()?,
            Some(creation_offset),
        );
        let text = |key: &str| -> Result<String, StoreError> {
            let value =
                col.get(key).ok_or_else(|| invalid("missing col field"))?;
            serde_json::to_string(value)
                .map_err(|error| invalid(error.to_string()))
        };
        transaction
            .execute(
                "INSERT INTO col (id, crt, mod, scm, ver, dty, usn, ls, conf, models, decks, dconf, \
                 tags) VALUES (1, ?1, ?2, ?3, ?4, 0, 0, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    col.get("crt").and_then(Json::as_i64).unwrap_or(now_secs),
                    col.get("mod").and_then(Json::as_i64).unwrap_or_default(),
                    col.get("scm").and_then(Json::as_i64).unwrap_or_default(),
                    // A fresh Anki collection carries every stock type, so an imported type never takes a stock name.
                    col.get("ver").and_then(Json::as_i64).unwrap_or_default(),
                    col.get("ls").and_then(Json::as_i64).unwrap_or_default(),
                    text("conf")?,
                    text("models")?,
                    text("decks")?,
                    text("dconf")?,
                    text("tags")?,
                ],
            )
            .map_err(backend)?;
        transaction.commit().map_err(backend)?;
        let mut collection = Self::open(path)?;
        for kind in StockModelKind::ALL {
            let _ = collection.install_model(kind)?;
        }
        Ok(collection)
    }

    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE,
        )
        .map_err(backend)?;
        register_collations(&conn)?;
        register_functions(&conn)?;
        configure_connection(&conn)?;
        if !records::table_exists(&conn, "col")? {
            return Err(invalid("not an Anki collection"));
        }
        let _ = upgrade_scheduler_v2(&mut conn)?;
        ensure_due_indexes(&conn)?;
        Ok(Self {
            conn,
            scratch: None,
            path: path.to_path_buf(),
            read_only: false,
            created: OnceCell::new(),
            timing_config: RefCell::new(None),
            timing_now: Cell::new([None, None]),
            options_cache: RefCell::new(None),
            preset_cache: RefCell::new(None),
            tags_cache: RefCell::new(None),
            deck_cache: RefCell::new(None),
            model_cache: RefCell::new(None),
            search_cache: RefCell::new(None),
            stats_cache: RefCell::new(None),
            due_cache: RefCell::new(None),
            exam_empty_at: Cell::new(None),
            layout_normalized: Cell::new(None),
        })
    }

    pub fn open_or_create(path: &Path) -> Result<Self, StoreError> {
        if path.exists() {
            Self::open(path)
        } else {
            Self::create(path)
        }
    }

    pub fn open_read_only(path: &Path) -> Result<Self, StoreError> {
        if !path.exists() {
            return Err(StoreError::NotFound(format!(
                "collection does not exist: {}",
                path.display()
            )));
        }
        // Fast path: with no WAL content to recover and no legacy
        // scheduler to migrate, the file reads in place and every
        // read-only command skips copying the whole collection. Any
        // doubt falls through to the copy path below.
        if wal_absent_or_empty(path)
            && let Ok(collection) = Self::open_in_place_read_only(path)
        {
            return Ok(collection);
        }
        let name = path.file_name().ok_or_else(|| {
            invalid(format!("invalid collection path: {}", path.display()))
        })?;
        let scratch = scratch_dir().map_err(|error| {
            backend(format!("cannot create scratch directory: {error}"))
        })?;
        let scratch_path = copy_collection_into(path, name, scratch.path())?;
        let mut conn = Connection::open_with_flags(
            &scratch_path,
            OpenFlags::SQLITE_OPEN_READ_WRITE,
        )
        .map_err(|error| {
            backend(format!(
                "cannot open collection at {}: {error}",
                path.display()
            ))
        })?;
        let _ = upgrade_scheduler_v2(&mut conn)?;
        conn.set_prepared_statement_cache_capacity(64);
        conn.execute_batch("PRAGMA query_only = ON;")
            .map_err(backend)?;
        register_collations(&conn)?;
        register_functions(&conn)?;
        if !records::table_exists(&conn, "col")? {
            return Err(invalid(format!(
                "not an Anki collection: {}",
                path.display()
            )));
        }
        Ok(Self {
            conn,
            scratch: Some(scratch),
            path: path.to_path_buf(),
            read_only: true,
            created: OnceCell::new(),
            timing_config: RefCell::new(None),
            timing_now: Cell::new([None, None]),
            options_cache: RefCell::new(None),
            preset_cache: RefCell::new(None),
            tags_cache: RefCell::new(None),
            deck_cache: RefCell::new(None),
            model_cache: RefCell::new(None),
            search_cache: RefCell::new(None),
            stats_cache: RefCell::new(None),
            due_cache: RefCell::new(None),
            exam_empty_at: Cell::new(None),
            layout_normalized: Cell::new(None),
        })
    }

    /// Opens the collection in place, read-only. Only called when no
    /// WAL content waits to be recovered and the scheduler needs no
    /// migration, because both of those the copy path handles instead.
    fn open_in_place_read_only(path: &Path) -> Result<Self, StoreError> {
        // immutable=1: SQLite never creates -wal/-shm sidecars in the
        // collection directory, which keeps the read-only guarantee
        // that the original directory stays untouched. The caller
        // only reaches here when no WAL content waits, so nothing is
        // hidden behind the immutable flag.
        let conn = Connection::open_with_flags(
            format!("file:{}?immutable=1", sqlite_uri_path(path)),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(backend)?;
        conn.set_prepared_statement_cache_capacity(64);
        conn.execute_batch("PRAGMA query_only = ON;")
            .map_err(backend)?;
        register_collations(&conn)?;
        register_functions(&conn)?;
        if !records::table_exists(&conn, "col")? {
            return Err(invalid(format!(
                "not an Anki collection: {}",
                path.display()
            )));
        }
        if legacy_scheduler_v1(&conn)? {
            return Err(invalid("legacy scheduler needs the copy path"));
        }
        Ok(Self {
            conn,
            scratch: None,
            path: path.to_path_buf(),
            read_only: true,
            created: OnceCell::new(),
            timing_config: RefCell::new(None),
            timing_now: Cell::new([None, None]),
            options_cache: RefCell::new(None),
            preset_cache: RefCell::new(None),
            tags_cache: RefCell::new(None),
            deck_cache: RefCell::new(None),
            model_cache: RefCell::new(None),
            search_cache: RefCell::new(None),
            stats_cache: RefCell::new(None),
            due_cache: RefCell::new(None),
            exam_empty_at: Cell::new(None),
            layout_normalized: Cell::new(None),
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub const fn is_read_only(&self) -> bool {
        self.read_only
    }

    fn install_model(
        &mut self,
        kind: StockModelKind,
    ) -> Result<NoteModel, StoreError> {
        let transaction = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(backend)?;
        let col = records::read_col(&transaction)?;
        let existing = if models_in_tables(&transaction, &col)? {
            records::models_from_tables(&transaction)?
        } else {
            records::models_from_json(&col.models)?
        };
        if let Some(model) = existing
            .iter()
            .find(|model| StockModelKind::of(model) == Some(kind))
        {
            return Ok(model.clone());
        }
        let mut model = kind.definition();
        model.id = fresh_model_id(&transaction, &existing)?;
        let stamp = col_stamp(&col)?;
        let tables = models_in_tables(&transaction, &col)?;
        let models = if tables {
            None
        } else {
            Some(models_json_installing(&col.models, &model, &stamp)?)
        };
        if let Some(json) = models.as_deref() {
            transaction
                .execute(
"UPDATE col SET mod = ?1, scm = ?2, models = ?3 WHERE id = 1",
params![stamp.modified, stamp.scm, json],
                )
                .map_err(backend)?;
        } else {
            transaction
                .execute(
                    "UPDATE col SET mod = ?1, scm = ?2 WHERE id = 1",
                    params![stamp.modified, stamp.scm],
                )
                .map_err(backend)?;
            insert_model_tables(&transaction, &model, &stamp)?;
        }
        transaction.commit().map_err(backend)?;
        Ok(model)
    }

    pub fn collection_created(&self) -> Result<i64, StoreError> {
        if let Some(created) = self.created.get() {
            return Ok(*created);
        }
        let created = self
            .conn
            .query_row("SELECT crt FROM col WHERE id = 1", [], |row| row.get(0))
            .map_err(backend)?;
        let _ = self.created.set(created);
        Ok(created)
    }

    pub(crate) fn model_list(&self) -> Result<Vec<NoteModel>, StoreError> {
        let modified = col_mod(&self.conn)?;
        if let Some(cache) = self.model_cache.borrow().as_ref()
            && cache.modified == modified
        {
            return Ok(cache.models.clone());
        }
        let (version, stored_models): (i64, String) = self
            .conn
            .query_row("SELECT ver, models FROM col WHERE id = 1", [], |row| {
                Ok((row.get(0)?, records::text(row.get::<_, SqlValue>(1)?)))
            })
            .map_err(backend)?;
        let models = if version >= 18
            && records::table_exists(&self.conn, "notetypes")?
        {
            records::models_from_tables(&self.conn)?
        } else {
            records::models_from_json(&stored_models)?
        };
        *self.model_cache.borrow_mut() = Some(crate::ModelListCache {
            modified,
            models: models.clone(),
        });
        Ok(models)
    }

    pub fn checkpoint(&self) -> Result<(), StoreError> {
        if self.read_only {
            return Ok(());
        }
        let mode: String = self
            .conn
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .map_err(backend)?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Ok(());
        }
        let busy: i64 = self
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
            .map_err(backend)?;
        if busy != 0 {
            return Err(invalid("checkpoint blocked by another writer"));
        }
        Ok(())
    }

    pub fn close(self) -> Result<(), StoreError> {
        self.checkpoint()?;
        let Self { conn, scratch, .. } = self;
        let result = conn.close().map_err(|(_, error)| backend(error));
        drop(scratch);
        result
    }
}

/// Percent-encodes a path for use as a SQLite `file:` URI. Lossy
/// non-UTF-8 paths decode with replacement characters and simply
/// fail to open, which sends the caller down the copy path.
fn sqlite_uri_path(path: &Path) -> String {
    let mut encoded = String::with_capacity(path.as_os_str().len());
    for byte in path.to_string_lossy().bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'/'
            | b'.'
            | b'_'
            | b'-' => {
                encoded.push(char::from(byte));
            }
            _ => {
                use std::fmt::Write as _;
                let _ = write!(encoded, "%{byte:02X}");
            }
        }
    }
    encoded
}
/// True when no WAL sidecar carries uncheckpointed content, so a
/// read-only open sees the whole database.
fn wal_absent_or_empty(path: &Path) -> bool {
    let Some(name) = path.file_name() else {
        return true;
    };
    let mut wal_name = OsString::from(name);
    wal_name.push("-wal");
    let wal_path = path.with_file_name(wal_name);
    !wal_path.exists()
        || fs::metadata(&wal_path).is_ok_and(|meta| meta.len() == 0)
}
#[cfg(unix)]
pub fn scratch_dir() -> io::Result<tempfile::TempDir> {
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt;

    tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()
}

#[cfg(not(unix))]
pub fn scratch_dir() -> io::Result<tempfile::TempDir> {
    tempfile::Builder::new().tempdir()
}

pub fn stats_sql(deck_and: &str, deck_where: &str) -> String {
    format!(
        "SELECT \
         (SELECT COUNT(*) FROM cards c WHERE c.queue = 0 {deck_and}), \
         (SELECT COUNT(*) FROM cards c WHERE ((c.queue IN (1, 4) AND c.due <= ?1) OR \
          (c.queue = 3 AND c.due <= ?2)) {deck_and}), \
         (SELECT COUNT(*) FROM cards c WHERE c.queue = 2 AND c.due <= ?2 {deck_and}), \
         (SELECT COUNT(*) FROM cards c {deck_where})"
    )
}

pub fn due_forecast_sql() -> String {
    String::from(
        "SELECT CASE WHEN c.queue IN (1, 4) OR c.due < ?1 THEN ?1 ELSE c.due END AS due_day, \
         COUNT(*) FROM cards c WHERE (c.queue IN (1, 4) AND c.due <= ?2) \
         OR (c.queue IN (2, 3) AND c.due <= ?3) GROUP BY due_day",
    )
}
