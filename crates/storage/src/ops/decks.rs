use crate::Collection;
use crate::anki;
use crate::col::col_mod;
use crate::conn::Query;
use crate::conn::backend;
use crate::conn::invalid;
use crate::ids::ColStamp;
use crate::ids::placeholders;
use crate::options;
use crate::records;
use ranki_model::Deck;
use ranki_model::DeckPreset;
use ranki_model::DeckStats;
use ranki_model::EffectiveDeck;
use ranki_model::Id;
use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::params;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;
use serde_json::Value as Json;
use serde_json::json;
use std::collections::HashMap;
use std::collections::HashSet;
use std::str;

pub type Counts = (Option<i64>, Option<i64>, Option<i64>, i64);

pub type DeckRenames = Vec<(Id, String)>;

pub type CardsAndNotes = (Vec<Id>, Vec<Id>);

pub fn deck_list_from(conn: &Connection) -> Result<Vec<Deck>, StoreError> {
    let (ver, decks): (i64, String) = conn
        .query_row("SELECT ver, decks FROM col WHERE id = 1", [], |row| {
            Ok((row.get(0)?, records::text(row.get::<_, SqlValue>(1)?)))
        })
        .map_err(crate::backend)?;
    if ver >= 18 && records::table_exists(conn, "decks")? {
        return records::decks_from_tables(conn);
    }
    records::decks_from_json(&decks)
}

#[derive(Clone, Copy, Default)]
pub struct RawCounts {
    pub stats: DeckStats,
    pub day_learning: usize,
}

pub fn deck_card_counts(
    conn: &Connection,
    today: i64,
    learn_cutoff: i64,
) -> Result<HashMap<Id, RawCounts>, StoreError> {
    let mut statement = conn
        .prepare(
            "SELECT c.did, SUM(CASE WHEN c.queue = 0 THEN 1 ELSE 0 END), \
             SUM(CASE WHEN (c.queue IN (1, 4) AND c.due <= ?1) OR (c.queue = 3 AND c.due <= ?2) THEN 1 ELSE 0 END), \
             SUM(CASE WHEN c.queue = 2 AND c.due <= ?2 THEN 1 ELSE 0 END), \
             SUM(CASE WHEN c.queue = 3 AND c.due <= ?2 THEN 1 ELSE 0 END), COUNT(*) FROM cards c GROUP BY \
             c.did",
        )
        .map_err(backend)?;
    let rows = statement
        .query_map(params![learn_cutoff, today], |row| {
            Ok((
                row.get::<_, Id>(0)?,
                (row.get(1)?, row.get(2)?, row.get(3)?),
                row.get::<_, i64>(4)?,
                row.get(5)?,
            ))
        })
        .map_err(backend)?;
    let mut counts = HashMap::new();
    for row in rows {
        let (id, tally, day_learning, total) = row.map_err(backend)?;
        let stats = stats_from_counts((
            Some(tally.0),
            Some(tally.1),
            Some(tally.2),
            total,
        ));
        let raw = RawCounts {
            stats,
            day_learning: usize::try_from(day_learning).unwrap_or_default(),
        };
        let _ = counts.insert(id, raw);
    }
    Ok(counts)
}

fn add_deck_totals(
    totals: &mut HashMap<Id, DeckStats>,
    ids: &[Id],
    subdeck: DeckStats,
) {
    for id in ids {
        add_deck_stats(totals.entry(*id).or_default(), subdeck);
    }
}

fn deck_and_ancestor_ids(
    deck: &Deck,
    ids_by_name: &HashMap<&str, Id>,
) -> Vec<Id> {
    let mut ids = vec![deck.id];
    for (index, _) in deck.name.char_indices() {
        if !deck
            .name
            .get(index..)
            .is_some_and(|tail| tail.starts_with("::"))
        {
            continue;
        }
        let Some(&ancestor) = ids_by_name.get(&deck.name[..index]) else {
            continue;
        };
        ids.push(ancestor);
    }
    ids
}

pub const fn add_deck_stats(total: &mut DeckStats, counts: DeckStats) {
    total.new_cards = total.new_cards.saturating_add(counts.new_cards);
    total.learning_cards =
        total.learning_cards.saturating_add(counts.learning_cards);
    total.review_cards = total.review_cards.saturating_add(counts.review_cards);
    total.total_cards = total.total_cards.saturating_add(counts.total_cards);
}

pub fn record_forecast_count(counts: &mut [usize], offset: usize, count: i64) {
    if let Some(slot) = counts.get_mut(offset) {
        *slot =
            slot.saturating_add(usize::try_from(count).unwrap_or(usize::MAX));
    }
}

pub fn add_forecast_new(counts: &mut [usize], additions: &[usize]) {
    for (slot, added) in counts.iter_mut().zip(additions) {
        *slot = slot.saturating_add(*added);
    }
}

pub type ForecastSchedule = HashMap<Id, Vec<usize>>;

pub struct ForecastDays {
    counts: Vec<usize>,
    by_deck: ForecastSchedule,
    days: usize,
}

impl ForecastDays {
    pub fn new(days: usize) -> Self {
        Self {
            counts: vec![0_usize; days],
            by_deck: HashMap::new(),
            days,
        }
    }

    pub fn into_parts(self) -> (Vec<usize>, ForecastSchedule) {
        (self.counts, self.by_deck)
    }

    pub fn record(&mut self, today: i64, row: (i64, Id, i64)) {
        let (day, deck_id, count) = row;
        let offset =
            usize::try_from(day.saturating_sub(today)).unwrap_or(usize::MAX);
        record_forecast_count(&mut self.counts, offset, count);
        let deck_counts = self
            .by_deck
            .entry(deck_id)
            .or_insert_with(|| vec![0_usize; self.days]);
        if let Some(slot) = deck_counts.get_mut(offset) {
            *slot = slot
                .saturating_add(usize::try_from(count).unwrap_or(usize::MAX));
        }
    }
}

pub fn stats_from_counts(counts: Counts) -> DeckStats {
    DeckStats {
        new_cards: usize::try_from(counts.0.unwrap_or_default())
            .unwrap_or_default(),
        learning_cards: usize::try_from(counts.1.unwrap_or_default())
            .unwrap_or_default(),
        review_cards: usize::try_from(counts.2.unwrap_or_default())
            .unwrap_or_default(),
        total_cards: usize::try_from(counts.3).unwrap_or_default(),
    }
}

pub fn deck_subtree_ids(decks: &[Deck], root_name: &str) -> Vec<Id> {
    let Some(root) = decks.iter().find(|deck| deck.name == root_name) else {
        return Vec::new();
    };
    let prefix = format!("{}::", root.name);
    decks
        .iter()
        .filter(|deck| deck.id == root.id || deck.name.starts_with(&prefix))
        .map(|deck| deck.id)
        .collect()
}

pub fn deck_creation_plan(
    decks: &[Deck],
    name: &str,
) -> Vec<(String, Option<Id>)> {
    let mut canonical = String::new();
    let mut plan = Vec::new();
    for part in name.split("::") {
        let candidate = if canonical.is_empty() {
            part.to_owned()
        } else {
            format!("{canonical}::{part}")
        };
        if let Some(existing) = decks
            .iter()
            .find(|deck| deck.name.eq_ignore_ascii_case(&candidate))
        {
            canonical.clone_from(&existing.name);
            plan.push((canonical.clone(), Some(existing.id)));
        } else {
            canonical = candidate;
            plan.push((canonical.clone(), None));
        }
    }
    plan
}

// U+001F is the schema 18 hierarchy separator, so a literal one in a name would come back as ::.
pub fn validate_deck_name(name: &str) -> Result<&str, StoreError> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.contains('\u{001f}')
        || trimmed.split("::").any(|part| part.trim().is_empty())
    {
        Err(invalid("invalid deck name"))
    } else {
        Ok(trimmed)
    }
}

pub fn sql_params(ids: &[Id]) -> Vec<SqlValue> {
    ids.iter().copied().map(SqlValue::Integer).collect()
}

/// Ids of cards in `deck_ids`, plus filtered-deck guests whose home deck
/// is in `deck_ids` while they sit in another deck.
pub fn cards_in_decks(
    conn: &Connection,
    deck_ids: &[Id],
) -> Result<CardsAndNotes, StoreError> {
    if deck_ids.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let list = placeholders(1, deck_ids.len());
    let rows = Query::new(&format!(
            "SELECT id, nid FROM cards WHERE did IN ({list}) OR odid IN ({list})"
        ), params_from_iter(sql_params(deck_ids))).fetch_all(conn, |row| Ok((row.get::<_, Id>(0)?, row.get::<_, Id>(1)?)))?;
    let mut cards = Vec::with_capacity(rows.len());
    let mut notes = Vec::new();
    for (card_id, note_id) in rows {
        cards.push(card_id);
        if !notes.contains(&note_id) {
            notes.push(note_id);
        }
    }
    Ok((cards, notes))
}

pub fn delete_cards(
    conn: &Connection,
    card_ids: &[Id],
) -> Result<(), StoreError> {
    if card_ids.is_empty() {
        return Ok(());
    }
    let list = placeholders(1, card_ids.len());
    conn.execute(
        &format!("DELETE FROM revlog WHERE cid IN ({list})"),
        params_from_iter(sql_params(card_ids)),
    )
    .map_err(backend)?;
    conn.execute(
        &format!("DELETE FROM cards WHERE id IN ({list})"),
        params_from_iter(sql_params(card_ids)),
    )
    .map_err(backend)?;
    Ok(())
}

pub fn delete_from_deck_table(
    conn: &Connection,
    deck_ids: &[Id],
) -> Result<(), StoreError> {
    if deck_ids.is_empty() {
        return Ok(());
    }
    let list = placeholders(1, deck_ids.len());
    conn.execute(
        &format!("DELETE FROM decks WHERE id IN ({list})"),
        params_from_iter(sql_params(deck_ids)),
    )
    .map(|_| ())
    .map_err(backend)
}

pub fn decks_json_without(
    json: &str,
    ids: &[Id],
) -> Result<String, StoreError> {
    let mut value: Json = serde_json::from_str(json)
        .map_err(|error| invalid(error.to_string()))?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| invalid("decks is not an object"))?;
    for id in ids {
        object.remove(&id.to_string());
    }
    serde_json::to_string(&value).map_err(|error| invalid(error.to_string()))
}

pub fn renamed_decks_json(
    json: &str,
    changes: &DeckRenames,
    stamp: &ColStamp,
) -> Result<String, StoreError> {
    let mut value: Json = serde_json::from_str(json)
        .map_err(|error| invalid(error.to_string()))?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| invalid("decks is not an object"))?;
    for (deck_id, deck_name) in changes {
        let key = deck_id.to_string();
        let entry = object.get_mut(&key).ok_or_else(|| {
            StoreError::NotFound(format!(
                "deck {deck_id} missing from col.decks"
            ))
        })?;
        let fields = entry
            .as_object_mut()
            .ok_or_else(|| invalid("deck entry is not an object"))?;
        fields.insert("name".into(), json!(deck_name));
        fields.insert("usn".into(), json!(stamp.usn));
        fields.insert("mod".into(), json!(stamp.now_secs));
    }
    serde_json::to_string(&value).map_err(|error| invalid(error.to_string()))
}

pub fn rename_in_deck_table(
    conn: &Connection,
    changes: &DeckRenames,
    stamp: &ColStamp,
) -> Result<(), StoreError> {
    for (deck_id, deck_name) in changes {
        let updated = conn
            .execute(
                "UPDATE decks SET name = ?1, mtime_secs = ?2, usn = ?3 WHERE id = ?4",
                params![
                    anki::encode_deck_name(deck_name),
                    stamp.now_secs,
                    stamp.usn,
                    deck_id,
                ],
            )
            .map_err(backend)?;
        if updated == 0 {
            return Err(StoreError::NotFound(format!("deck {deck_id}")));
        }
    }
    Ok(())
}

pub fn rename_plan(
    decks: &[Deck],
    id: Id,
    new_name: &str,
) -> Result<DeckRenames, StoreError> {
    let root = decks
        .iter()
        .find(|deck| deck.id == id)
        .ok_or_else(|| StoreError::NotFound(format!("deck {id}")))?;
    let prefix = format!("{}::", root.name);
    let mut changes = Vec::with_capacity(decks.len());
    for deck in decks {
        if deck.id == id {
            changes.push((deck.id, new_name.to_owned()));
        } else if let Some(suffix) = deck.name.strip_prefix(&prefix) {
            changes.push((deck.id, format!("{new_name}::{suffix}")));
        }
    }
    let mut seen: HashSet<String> = HashSet::with_capacity(decks.len());
    for deck in decks {
        let name = changes
            .iter()
            .find(|(changed_id, _)| *changed_id == deck.id)
            .map_or(deck.name.as_str(), |(_, name)| name.as_str());
        if !seen.insert(name.to_ascii_lowercase()) {
            return Err(invalid(format!("deck already exists: {name}")));
        }
    }
    Ok(changes)
}

pub struct OptionsCache {
    pub modified: i64,
    pub decks: Vec<EffectiveDeck>,
}

pub struct PresetCache {
    pub modified: i64,
    presets: Vec<DeckPreset>,
}

pub type QueueOptions = (Vec<EffectiveDeck>, Vec<DeckPreset>);

pub struct DeckFilter {
    pub params: Vec<SqlValue>,
    pub missing: bool,
}

impl Collection {
    pub fn uncapped_deck_stats(
        &self,
        now_secs: i64,
    ) -> Result<HashMap<Id, DeckStats>, StoreError> {
        let decks = self.deck_list()?;
        let today = i64::from(self.timing(now_secs)?.days_elapsed);
        let learn_cutoff = now_secs.saturating_add(self.learn_ahead_secs()?);
        let counts = deck_card_counts(&self.conn, today, learn_cutoff)?;
        let ids_by_name = decks
            .iter()
            .map(|deck| (deck.name.as_str(), deck.id))
            .collect::<HashMap<_, _>>();
        let mut totals = HashMap::with_capacity(decks.len());
        for deck in &decks {
            let subdeck = counts.get(&deck.id).map_or_default(|raw| raw.stats);
            let ids = deck_and_ancestor_ids(deck, &ids_by_name);
            add_deck_totals(&mut totals, &ids, subdeck);
        }
        Ok(totals)
    }

    pub fn presets(&self) -> Result<Vec<DeckPreset>, StoreError> {
        self.cached_presets(col_mod(&self.conn)?)
    }

    pub fn preset(&self, id: Id) -> Result<Option<DeckPreset>, StoreError> {
        Ok(self.presets()?.into_iter().find(|preset| preset.id == id))
    }

    pub fn effective_decks(&self) -> Result<Vec<EffectiveDeck>, StoreError> {
        Ok(self.queue_options()?.0)
    }

    pub fn queue_options(&self) -> Result<QueueOptions, StoreError> {
        self.queue_options_at(col_mod(&self.conn)?, false)
    }

    /// Like [`Self::queue_options`] at a known stamp, but a presets
    /// failure propagates instead of reading as no presets: the review
    /// path must not grade against an empty preset set.
    pub fn queue_options_strict_at(
        &self,
        modified: i64,
    ) -> Result<QueueOptions, StoreError> {
        self.queue_options_at(modified, true)
    }

    fn queue_options_at(
        &self,
        modified: i64,
        strict: bool,
    ) -> Result<QueueOptions, StoreError> {
        let cached_decks = match self.options_cache.borrow().as_ref() {
            Some(cache) if cache.modified == modified => {
                Some(cache.decks.clone())
            }
            Some(_) | None => None,
        };
        if let Some(decks) = cached_decks {
            let presets = self.presets_at(modified, strict)?;
            return Ok((decks, presets));
        }
        let decks = options::effective_decks(&self.conn)?;
        let presets = self.presets_at(modified, strict)?;
        let _ = self.options_cache.borrow_mut().replace(OptionsCache {
            modified,
            decks: decks.clone(),
        });
        Ok((decks, presets))
    }
    fn presets_at(
        &self,
        modified: i64,
        strict: bool,
    ) -> Result<Vec<DeckPreset>, StoreError> {
        if strict {
            self.cached_presets(modified)
        } else {
            Ok(self.cached_presets(modified).unwrap_or_default())
        }
    }

    pub fn cached_presets(
        &self,
        modified: i64,
    ) -> Result<Vec<DeckPreset>, StoreError> {
        let cached = match self.preset_cache.borrow().as_ref() {
            Some(cache) if cache.modified == modified => {
                Some(cache.presets.clone())
            }
            Some(_) | None => None,
        };
        if let Some(presets) = cached {
            return Ok(presets);
        }
        let presets = options::presets(&self.conn)?;
        let _ = self.preset_cache.borrow_mut().replace(PresetCache {
            modified,
            presets: presets.clone(),
        });
        Ok(presets)
    }

    pub fn write_preset(&self, preset: &DeckPreset) -> Result<(), StoreError> {
        options::write_preset(&self.conn, preset)
    }

    pub fn write_deck(&self, deck: &EffectiveDeck) -> Result<(), StoreError> {
        options::write_deck(&self.conn, deck)
    }

    pub fn ensure_private_preset(
        &self,
        deck: &mut EffectiveDeck,
    ) -> Result<(), StoreError> {
        let presets = self.presets()?;
        let Some(current) = presets.iter().find(|p| p.id == deck.preset_id)
        else {
            return Err(StoreError::NotFound(format!(
                "preset {}",
                deck.preset_id
            )));
        };
        let shared = self.effective_decks()?.iter().any(|other| {
            other.id != deck.id && other.preset_id == deck.preset_id
        });
        let expected = format!("{} options", deck.name);
        if !shared
            && current.id != 1
            && (current.name == expected || current.name.ends_with(" options"))
        {
            return Ok(());
        }
        let mut copy = current.clone();
        copy.id = ranki_model::next_id(anki::now_ms()?);
        copy.name = expected;
        copy.mtime_secs = anki::now_secs()?;
        copy.usn = -1;
        self.write_preset(&copy)?;
        deck.preset_id = copy.id;
        Ok(())
    }

    pub fn deck_list(&self) -> Result<Vec<Deck>, StoreError> {
        let modified = col_mod(&self.conn)?;
        if let Some(cache) = self.deck_cache.borrow().as_ref()
            && cache.modified == modified
        {
            return Ok(cache.decks.clone());
        }
        let decks = deck_list_from(&self.conn)?;
        *self.deck_cache.borrow_mut() = Some(crate::DeckListCache {
            modified,
            decks: decks.clone(),
        });
        Ok(decks)
    }

    pub fn deck_subtree(&self, deck_id: Id) -> Result<Vec<Id>, StoreError> {
        let decks = self.deck_list()?;
        let Some(deck) = decks.iter().find(|deck| deck.id == deck_id) else {
            return Ok(Vec::new());
        };
        Ok(deck_subtree_ids(&decks, &deck.name))
    }

    pub fn deck_filter(
        &self,
        deck_id: Option<Id>,
    ) -> Result<DeckFilter, StoreError> {
        let Some(id) = deck_id else {
            return Ok(DeckFilter {
                params: Vec::new(),
                missing: false,
            });
        };
        let ids = self.deck_subtree(id)?;
        if ids.is_empty() {
            return Ok(DeckFilter {
                params: Vec::new(),
                missing: true,
            });
        }
        Ok(DeckFilter {
            params: ids.into_iter().map(SqlValue::Integer).collect(),
            missing: false,
        })
    }
}
