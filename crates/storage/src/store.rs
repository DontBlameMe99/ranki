use crate::Collection;
use crate::anki;
use crate::col::{
    col_stamp, ensure_due_indexes, legacy_scheduler_v1, upgrade_scheduler_v2,
};
use crate::conn::{
    backend, configure_connection, invalid, register_collations,
    register_functions,
};
use crate::ids::{
    ColStamp, fresh_model_id, insert_model_tables, models_in_tables,
    models_json_installing, placeholders,
};
use crate::ops::decks::add_deck_stats;
use crate::ops::notes::DuplicateCheck;
use crate::ops::queue::queue_config;
use crate::options;
use crate::records;
use crate::schema;
use ranki_core::Store as _;
use ranki_model::{
    Card, Deck, DeckKind, DeckPreset, DeckStats, EffectiveDeck, Id, NewNote,
    Note, NoteModel, StockModelKind, StoreError,
};
use rusqlite::{
    Connection, OpenFlags, Transaction, TransactionBehavior, params,
    params_from_iter,
};
use serde_json::{Value as Json, json};
use std::cell::{Cell, OnceCell, RefCell};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

pub struct PreparedNote {
    pub model_id: Id,
    pub normalize_text: bool,
    pub fields: Vec<String>,
    pub checksum: i32,
    pub legacy_sum: i32,
    pub stripped_first: String,
    pub legacy_first: String,
}

impl PreparedNote {
    pub fn duplicate_check<'a>(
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

pub fn prepare_new_note(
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

pub fn random_insert_enabled(transaction: &Connection, deck_id: Id) -> bool {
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

fn deck_parent(deck: &Deck, ids_by_name: &HashMap<&str, Id>) -> Option<Id> {
    deck.name
        .match_indices("::")
        .filter_map(|(index, _)| ids_by_name.get(&deck.name[..index]).copied())
        .last()
}

struct ForecastLimits<'a> {
    configs: HashMap<Id, &'a EffectiveDeck>,
    presets: HashMap<Id, &'a DeckPreset>,
    default: DeckPreset,
}

impl<'a> ForecastLimits<'a> {
    fn new(decks: &'a [EffectiveDeck], presets: &'a [DeckPreset]) -> Self {
        Self {
            configs: decks.iter().map(|deck| (deck.id, deck)).collect(),
            presets: presets.iter().map(|preset| (preset.id, preset)).collect(),
            default: DeckPreset::default(),
        }
    }

    fn limits(&self, deck_id: Id) -> (usize, usize) {
        let Some(config) = self.configs.get(&deck_id) else {
            return (
                usize::try_from(self.default.new_per_day).unwrap_or(usize::MAX),
                usize::try_from(self.default.reviews_per_day)
                    .unwrap_or(usize::MAX),
            );
        };
        let preset = self
            .presets
            .get(&config.preset_id)
            .copied()
            .unwrap_or(&self.default);
        let new_limit =
            config.overrides.new_limit.unwrap_or(preset.new_per_day);
        let review_limit = config
            .overrides
            .review_limit
            .unwrap_or(preset.reviews_per_day);
        (
            usize::try_from(new_limit).unwrap_or(usize::MAX),
            usize::try_from(review_limit).unwrap_or(usize::MAX),
        )
    }
}

struct ForecastNode {
    id: Id,
    parent: Option<usize>,
    children: Vec<usize>,
    depth: usize,
    supply: usize,
    new_limit: usize,
    review_limit: usize,
    scheduled: Vec<usize>,
}

struct ForecastTree {
    nodes: Vec<ForecastNode>,
    roots: Vec<usize>,
    ignores_review: bool,
    remaining_new: usize,
}

struct ForecastBuild<'a> {
    decks: &'a [Deck],
    ids_by_name: &'a HashMap<&'a str, Id>,
    limits: &'a ForecastLimits<'a>,
    own_new: HashMap<Id, usize>,
    scheduled_by_deck: &'a HashMap<Id, Vec<usize>>,
    days: usize,
    ignores_review: bool,
}

#[derive(Clone, Copy)]
struct TakeRequest {
    day: usize,
    room: usize,
}

#[derive(Clone, Copy)]
pub struct ForecastContext<'a> {
    pub days: usize,
    pub scheduled_by_deck: &'a HashMap<Id, Vec<usize>>,
}

pub type ForecastNew = (usize, Vec<usize>);

fn aggregate_scheduled(nodes: &mut [ForecastNode]) {
    let mut order: Vec<usize> = (0..nodes.len()).collect();
    order.sort_unstable_by_key(|index| {
        Reverse(nodes.get(*index).map_or(0, |node| node.depth))
    });
    for index in order {
        let Some(parent) = nodes.get(index).and_then(|node| node.parent) else {
            continue;
        };
        let Some(scheduled) =
            nodes.get(index).map(|node| node.scheduled.clone())
        else {
            continue;
        };
        let Some(parent_node) = nodes.get_mut(parent) else {
            continue;
        };
        for (slot, count) in parent_node.scheduled.iter_mut().zip(scheduled) {
            *slot = slot.saturating_add(count);
        }
    }
}

fn build_forecast_tree(build: &ForecastBuild<'_>) -> ForecastTree {
    let by_id: HashMap<Id, usize> = build
        .decks
        .iter()
        .enumerate()
        .map(|(index, deck)| (deck.id, index))
        .collect();
    let mut nodes = Vec::with_capacity(build.decks.len());
    for deck in build.decks {
        let parent = deck_parent(deck, build.ids_by_name)
            .and_then(|id| by_id.get(&id).copied());
        let (new_limit, review_limit) = build.limits.limits(deck.id);
        let scheduled = build
            .scheduled_by_deck
            .get(&deck.id)
            .cloned()
            .unwrap_or_else(|| vec![0_usize; build.days]);
        let supply = build.own_new.get(&deck.id).copied().unwrap_or_default();
        nodes.push(ForecastNode {
            id: deck.id,
            parent,
            children: Vec::new(),
            depth: deck.name.matches("::").count(),
            supply,
            new_limit,
            review_limit,
            scheduled,
        });
    }
    let remaining_new = nodes
        .iter()
        .map(|node| node.supply)
        .fold(0_usize, usize::saturating_add);
    let parents: Vec<Option<usize>> =
        nodes.iter().map(|node| node.parent).collect();
    let mut roots = Vec::new();
    for (index, parent_index) in parents.into_iter().enumerate() {
        let Some(parent_slot) = parent_index else {
            roots.push(index);
            continue;
        };
        let Some(parent_node) = nodes.get_mut(parent_slot) else {
            continue;
        };
        parent_node.children.push(index);
    }
    aggregate_scheduled(&mut nodes);
    ForecastTree {
        nodes,
        roots,
        ignores_review: build.ignores_review,
        remaining_new,
    }
}

fn take_supply(tree: &mut ForecastTree, node: usize, room: usize) -> usize {
    if room == 0 {
        return 0;
    }
    let Some(entry) = tree.nodes.get(node) else {
        return 0;
    };
    let own = entry.supply.min(room);
    let children = entry.children.clone();
    if let Some(entry) = tree.nodes.get_mut(node) {
        entry.supply = entry.supply.saturating_sub(own);
    }
    tree.remaining_new = tree.remaining_new.saturating_sub(own);
    let mut taken = own;
    for child in children {
        let remaining = room.saturating_sub(taken);
        if remaining == 0 {
            break;
        }
        taken = taken.saturating_add(take_supply(tree, child, remaining));
    }
    taken
}

fn consume_today(tree: &mut ForecastTree, today_new: &HashMap<Id, usize>) {
    let roots = tree.roots.clone();
    for root in roots {
        let Some(id) = tree.nodes.get(root).map(|node| node.id) else {
            continue;
        };
        let amount = today_new.get(&id).copied().unwrap_or_default();
        let taken = take_new(
            tree,
            root,
            TakeRequest {
                day: 0,
                room: amount,
            },
        );
        let _ = take_supply(tree, root, amount.saturating_sub(taken));
    }
}

fn take_new(
    tree: &mut ForecastTree,
    node: usize,
    request: TakeRequest,
) -> usize {
    let Some(entry) = tree.nodes.get(node) else {
        return 0;
    };
    let mut cap = entry.new_limit.min(request.room);
    if !tree.ignores_review {
        let due = entry
            .scheduled
            .get(request.day)
            .copied()
            .unwrap_or_default();
        cap = cap.min(entry.review_limit.saturating_sub(due));
    }
    if cap == 0 {
        return 0;
    }
    let own = entry.supply.min(cap);
    let children = entry.children.clone();
    if let Some(entry) = tree.nodes.get_mut(node) {
        entry.supply = entry.supply.saturating_sub(own);
    }
    tree.remaining_new = tree.remaining_new.saturating_sub(own);
    let mut taken = own;
    for child in children {
        let room = cap.saturating_sub(taken);
        if room == 0 {
            break;
        }
        taken = taken.saturating_add(take_new(
            tree,
            child,
            TakeRequest {
                day: request.day,
                room,
            },
        ));
    }
    taken
}

fn forecast_new_additions(
    mut tree: ForecastTree,
    today_new: &HashMap<Id, usize>,
    days: usize,
) -> Vec<usize> {
    consume_today(&mut tree, today_new);
    let mut additions = vec![0_usize; days];
    let roots = tree.roots.clone();
    for day in 1..days {
        if tree.remaining_new == 0 {
            break;
        }
        let mut added = 0_usize;
        for &root in &roots {
            added = added.saturating_add(take_new(
                &mut tree,
                root,
                TakeRequest {
                    day,
                    room: usize::MAX,
                },
            ));
        }
        if let Some(slot) = additions.get_mut(day) {
            *slot = added;
        }
    }
    additions
}

pub fn deck_json_document(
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

pub fn decks_json_text(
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

pub type DeckEntry = (Id, String);

pub struct DeckCreation<'a> {
    pub transaction: &'a Connection,
    pub stamp: &'a ColStamp,
    pub modern: bool,
    pub json_decks: Option<Json>,
    pub next_id: Id,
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

pub fn create_deck_entries(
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

pub fn fill_cards_chunk(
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

pub fn fill_notes_chunk(
    conn: &Connection,
    chunk: &[Id],
    notes: &mut HashMap<Id, Note>,
) -> Result<(), StoreError> {
    for note in load_notes_chunk(conn, chunk)? {
        let _ = notes.insert(note.id, note);
    }
    Ok(())
}

pub fn card_with_note(
    cards: &HashMap<Id, Card>,
    notes: &HashMap<Id, Note>,
    id: Id,
) -> Option<(Card, Note)> {
    let card = cards.get(&id)?;
    let note = notes.get(&card.note_id)?;
    Some((card.clone(), note.clone()))
}

pub fn dedup_card_ids(ids: &[Id]) -> Vec<Id> {
    let mut unique = Vec::with_capacity(ids.len());
    let mut seen = HashSet::with_capacity(ids.len());
    for id in ids {
        if seen.insert(*id) {
            unique.push(*id);
        }
    }
    unique
}

pub fn take_found_cards(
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

pub fn valid_retention(value: f32) -> bool {
    (0.7..=0.99).contains(&value)
}

pub fn valid_steps(steps: &[f32]) -> bool {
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
    pub fn validate_new_note(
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
    pub fn with_transaction<T>(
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

    pub(crate) fn forecast_due_and_new(
        &self,
        now_secs: i64,
        context: ForecastContext<'_>,
    ) -> Result<ForecastNew, StoreError> {
        let totals: HashMap<Id, DeckStats> =
            self.deck_stats(now_secs)?.into_iter().collect();
        let decks = self.deck_list()?;
        if decks.is_empty() {
            let stats = self.stats(None, now_secs)?;
            let due = stats
                .new_cards
                .saturating_add(stats.learning_cards)
                .saturating_add(stats.review_cards);
            return Ok((due, vec![0_usize; context.days]));
        }
        let ids_by_name: HashMap<&str, Id> = decks
            .iter()
            .map(|deck| (deck.name.as_str(), deck.id))
            .collect();
        let names: HashSet<&str> = ids_by_name.keys().copied().collect();
        let own_new = self.new_cards_by_deck()?;
        let (configs, presets) = self.queue_options()?;
        let limits = ForecastLimits::new(&configs, &presets);
        let mut total = DeckStats::default();
        let today_new: HashMap<Id, usize> = decks
            .iter()
            .filter(|deck| !deck_is_nested(&deck.name, &names))
            .map(|deck| {
                let stats = totals.get(&deck.id).copied().unwrap_or_default();
                add_deck_stats(&mut total, stats);
                (deck.id, stats.new_cards)
            })
            .collect();
        let tree = build_forecast_tree(&ForecastBuild {
            decks: &decks,
            ids_by_name: &ids_by_name,
            limits: &limits,
            own_new,
            scheduled_by_deck: context.scheduled_by_deck,
            days: context.days,
            ignores_review: queue_config(&self.conn).new_ignores_review,
        });
        let additions = forecast_new_additions(tree, &today_new, context.days);
        let due = total
            .new_cards
            .saturating_add(total.learning_cards)
            .saturating_add(total.review_cards);
        Ok((due, additions))
    }

    fn new_cards_by_deck(&self) -> Result<HashMap<Id, usize>, StoreError> {
        let mut statement = self
            .conn
            .prepare_cached(
                "SELECT did, COUNT(*) FROM cards WHERE queue = 0 GROUP BY did",
            )
            .map_err(backend)?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, Id>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(backend)?;
        let mut counts = HashMap::new();
        for row in rows {
            let (deck_id, raw_count) = row.map_err(backend)?;
            let count = usize::try_from(raw_count).unwrap_or(usize::MAX);
            let _ = counts.insert(deck_id, count);
        }
        Ok(counts)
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

    pub fn install_model(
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
         c.did, COUNT(*) FROM cards c WHERE (c.queue IN (1, 4) AND c.due <= ?2) \
         OR (c.queue IN (2, 3) AND c.due <= ?3) GROUP BY due_day, c.did",
    )
}
