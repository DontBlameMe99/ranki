use crate::TimingNowCache;
use std::cell::RefCell;

use crate::Collection;
use crate::anki;
use crate::answers::CardStamp;
use crate::answers::DeckCountDelta;
use crate::answers::ReviewWrite;
use crate::answers::adjust_deck_counts;
use crate::answers::card_revision_full;
use crate::answers::write_card_row;
use crate::col::ConfigEntry;
use crate::col::col_mod;
use crate::col::conf_text;
use crate::col::config_i64;
use crate::col::config_table_value;
use crate::col::next_stamp;
use crate::col::parse_conf;
use crate::col::read_stamps;
use crate::col::update_col;
use crate::conn::backend;
use crate::conn::invalid;
use crate::decks::OptionsCache;
use crate::decks::PresetCache;
use crate::home_deck;
use crate::options;
use crate::options::effective_decks;
use crate::queue;
use crate::records;
use crate::tags;
use ranki_model::AppliedReview;
use ranki_model::Card;
use ranki_model::num::i64_from_f64_saturating;

use ranki_model::CardType;
use ranki_model::DeckSteps;
use ranki_model::Id;
use ranki_model::RevLog;
use ranki_model::ReviewDecision;
use ranki_model::SchedulerClock;
use ranki_model::StoreError;
use ranki_model::Timing;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::Transaction;
use rusqlite::params;
use serde_json::Value as Json;
use serde_json::json;

pub fn clamped_retention(value: f32) -> f32 {
    if (0.7..=0.99).contains(&value) {
        value
    } else {
        0.9
    }
}

pub fn read_deck_steps(
    conn: &Connection,
    deck_id: Id,
) -> Result<DeckSteps, StoreError> {
    if let Some(steps) = modern_deck_steps(conn, deck_id)? {
        return Ok(steps);
    }
    if let Some(steps) = legacy_deck_steps(conn, deck_id)? {
        return Ok(steps);
    }
    Ok(DeckSteps::default())
}

fn legacy_deck_entry(decks: &Json, deck_id: Id) -> Option<&Json> {
    if let Some(entry) = decks.get(deck_id.to_string()) {
        return Some(entry);
    }
    let entries = decks.as_object()?;
    entries
        .values()
        .find(|entry| entry.get("id").and_then(Json::as_i64) == Some(deck_id))
}

pub fn legacy_deck_steps(
    conn: &Connection,
    deck_id: Id,
) -> Result<Option<DeckSteps>, StoreError> {
    let raw: Option<(String, String)> = conn
        .query_row("SELECT decks, dconf FROM col WHERE id = 1", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()
        .map_err(backend)?;
    let Some((raw_decks, raw_dconf)) = raw else {
        return Ok(None);
    };
    let decks: Json = serde_json::from_str(&raw_decks)
        .map_err(|error| invalid(error.to_string()))?;
    let dconf: Json = serde_json::from_str(&raw_dconf)
        .map_err(|error| invalid(error.to_string()))?;
    let Some(deck) = legacy_deck_entry(&decks, deck_id) else {
        return Ok(None);
    };
    let config_id = deck
        .get("conf")
        .and_then(Json::as_i64)
        .filter(|id| *id > 0)
        .unwrap_or(1);
    let Some(config) = dconf.get(config_id.to_string()) else {
        return Ok(None);
    };
    let learning = config
        .get("new")
        .and_then(|new| new.get("delays"))
        .and_then(Json::as_array);
    let relearning = config
        .get("lapse")
        .and_then(|lapse| lapse.get("delays"))
        .and_then(Json::as_array);
    if learning.is_none() && relearning.is_none() {
        return Ok(None);
    }
    Ok(Some(DeckSteps {
        learning: steps_from_json_minutes(learning.unwrap_or(&Vec::new())),
        relearning: steps_from_json_minutes(relearning.unwrap_or(&Vec::new())),
    }))
}

pub fn modern_deck_steps(
    conn: &Connection,
    deck_id: Id,
) -> Result<Option<DeckSteps>, StoreError> {
    let version: i64 = conn
        .query_row("SELECT ver FROM col WHERE id = 1", [], |row| row.get(0))
        .map_err(backend)?;
    if version < 18
        || !records::table_exists(conn, "decks")?
        || !records::table_exists(conn, "deck_config")?
    {
        return Ok(None);
    }
    let kind_row: Option<Vec<u8>> = conn
        .query_row("SELECT kind FROM decks WHERE id = ?1", [deck_id], |row| {
            row.get(0)
        })
        .optional()
        .map_err(backend)?;
    let Some(kind_blob) = kind_row else {
        return Ok(None);
    };
    let Some(config_id) = anki::deck_kind_config_id(&kind_blob) else {
        return Ok(None);
    };
    let config_row: Option<Vec<u8>> = conn
        .query_row(
            "SELECT config FROM deck_config WHERE id = ?1",
            [config_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(backend)?;
    let Some(config_blob) = config_row else {
        return Ok(None);
    };
    Ok(Some(DeckSteps {
        learning: steps_from_float_minutes(&anki::protobuf_floats(
            &config_blob,
            1,
        )),
        relearning: steps_from_float_minutes(&anki::protobuf_floats(
            &config_blob,
            2,
        )),
    }))
}

pub fn steps_from_json_minutes(values: &[Json]) -> Vec<u32> {
    values
        .iter()
        .filter_map(Json::as_f64)
        .filter_map(minutes_to_seconds)
        .collect()
}

pub fn steps_from_float_minutes(values: &[f32]) -> Vec<u32> {
    values
        .iter()
        .copied()
        .map(f64::from)
        .filter_map(minutes_to_seconds)
        .collect()
}

pub fn minutes_to_seconds(minutes: f64) -> Option<u32> {
    let seconds = (minutes * 60.0).round();
    if !(1.0..=f64::from(u32::MAX)).contains(&seconds) {
        return None;
    }
    let value = u32::try_from(i64_from_f64_saturating(seconds)).ok()?;
    Some(value)
}

fn fallback_position(conn: &Connection) -> Result<i64, StoreError> {
    let highest: Option<Option<i64>> = conn
        .query_row("SELECT MAX(due) FROM cards WHERE type = 0", [], |row| {
            row.get::<_, Option<i64>>(0)
        })
        .optional()
        .map_err(backend)?;
    Ok(highest.flatten().map_or(1, |due| due.saturating_add(1)))
}

pub fn next_position(conn: &Connection) -> Result<i64, StoreError> {
    if records::table_exists(conn, "config")? {
        let position = config_table_value(conn, "nextPos")?
            .and_then(|value| value.as_i64());
        return position.map_or_else(|| fallback_position(conn), Ok);
    }
    let col = records::read_col(conn)?;
    let config = parse_conf(&col.conf)?;
    config
        .get("nextPos")
        .and_then(Json::as_i64)
        .map_or_else(|| fallback_position(conn), Ok)
}

pub fn set_next_position(
    transaction: &Transaction<'_>,
    position: i64,
) -> Result<(), StoreError> {
    ConfigEntry::synced("nextPos", &json!(position)).write(transaction)
}

#[derive(Clone, Copy)]
pub struct TimingConfig {
    creation_offset: Option<i32>,
    pub rollover: Option<u8>,
    scheduler_v1: bool,
    pub learn_ahead: i64,
    load_balancer_enabled: bool,
    fsrs_enabled: bool,
}

fn timing_config_from_conf(conf: &str) -> TimingConfig {
    let object: Json = serde_json::from_str(conf).unwrap_or(Json::Null);
    timing_config_from_json(&object)
}

fn timing_config_from_json(object: &Json) -> TimingConfig {
    let creation_offset = object
        .get("creationOffset")
        .and_then(Json::as_i64)
        .and_then(|value| i32::try_from(value).ok());
    let rollover = object
        .get("rollover")
        .and_then(Json::as_u64)
        .and_then(|value| u8::try_from(value).ok());
    let legacy_v1 = object
        .get("schedVer")
        .and_then(Json::as_i64)
        .is_none_or(|version| version < 2);
    let learn_ahead = object
        .get("collapseTime")
        .and_then(Json::as_i64)
        .unwrap_or(1200)
        .clamp(0, 86_400);
    let load_balancer = object
        .get("loadBalancerEnabled")
        .and_then(Json::as_bool)
        .unwrap_or(true);
    let fsrs = object.get("fsrs").and_then(Json::as_bool).unwrap_or(true);
    TimingConfig {
        creation_offset,
        rollover,
        scheduler_v1: legacy_v1,
        learn_ahead,
        load_balancer_enabled: load_balancer,
        fsrs_enabled: fsrs,
    }
}

pub fn timing_config(conn: &Connection) -> Result<TimingConfig, StoreError> {
    if records::table_exists(conn, "config")? {
        let learn_ahead = match config_table_value(conn, "collapseTime")? {
            Some(json) if let Some(secs) = json.as_i64() => {
                secs.clamp(0, 86_400)
            }
            _ => config_i64(conn, "collapseTime", 1200).clamp(0, 86_400),
        };
        let value = |key: &str| config_table_value(conn, key);
        let legacy_v1 = config_table_value(conn, "schedVer")?
            .and_then(|json| json.as_i64())
            .is_none_or(|version| version < 2);
        let load_balancer = value("loadBalancerEnabled")?
            .and_then(|json| json.as_bool())
            .unwrap_or(true);
        let fsrs = value("fsrs")?
            .and_then(|json| json.as_bool())
            .unwrap_or(true);
        return Ok(TimingConfig {
            creation_offset: config_table_value(conn, "creationOffset")?
                .and_then(|json| json.as_i64())
                .and_then(|number| i32::try_from(number).ok()),
            rollover: config_table_value(conn, "rollover")?
                .and_then(|json| json.as_u64())
                .and_then(|number| u8::try_from(number).ok()),
            scheduler_v1: legacy_v1,
            learn_ahead,
            load_balancer_enabled: load_balancer,
            fsrs_enabled: fsrs,
        });
    }
    Ok(timing_config_from_conf(&conf_text(conn)?))
}

#[must_use]
pub fn due_day_for_date(
    timing: &ranki_model::Timing,
    local_offset_secs: i32,
    target: chrono::NaiveDate,
) -> i64 {
    // Convert next_day_at with the offset timing was built from, then step back one calendar day: at the offset in effect there, DST transitions would name the wrong Anki day.
    let next_local = timing
        .next_day_at
        .saturating_sub(i64::from(local_offset_secs));
    let Some(stamp) = chrono::DateTime::from_timestamp(next_local, 0) else {
        return i64::from(timing.days_elapsed);
    };
    let Some(anki_today) =
        stamp.date_naive().checked_sub_days(chrono::Days::new(1))
    else {
        return i64::from(timing.days_elapsed);
    };
    let offset = target.signed_duration_since(anki_today).num_days();
    i64::from(timing.days_elapsed).saturating_add(offset)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ModTransition {
    pre: i64,
    post: i64,
}

struct ReviewBatch<'a> {
    transaction: &'a Connection,
    usn: i32,
    today: u32,
    normalized: bool,
    decks: &'a mut [ranki_model::EffectiveDeck],
    presets: &'a [ranki_model::DeckPreset],
}

impl ReviewBatch<'_> {
    fn apply(&mut self, decision: &ReviewDecision) -> Result<(), StoreError> {
        let current = card_revision_full(self.transaction, decision.card.id)?;
        let expected = (decision.expected_modified, decision.expected_usn);
        if current.is_none_or(|(modified, usn, ..)| (modified, usn) != expected)
        {
            return Err(invalid("card changed since it was loaded"));
        }
        let known_previous = current.map(|(modified, _, queue, did, odid)| {
            (queue, did, odid, modified)
        });
        ReviewWrite {
            transaction: self.transaction,
            usn: self.usn,
            decision,
            today: self.today,
            leech_enabled: true,
            normalized: self.normalized,
            decks: &mut *self.decks,
            presets: self.presets,
            known_previous,
        }
        .execute()?;
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub struct UndoReview<'a> {
    pub before: &'a Card,
    pub revlog_id: Id,
    pub answer_day: Option<u32>,
    pub leech_tag_added: bool,
}

fn rekey_preset_cache(
    cache: &RefCell<Option<PresetCache>>,
    transition: ModTransition,
) {
    let mut borrowed = cache.borrow_mut();
    match borrowed.as_mut() {
        Some(entry) if entry.modified == transition.pre => {
            entry.modified = transition.post;
        }
        _ => *borrowed = None,
    }
}

fn rekey_timing_cache(
    cache: &RefCell<Option<(i64, TimingConfig)>>,
    transition: ModTransition,
) {
    let mut borrowed = cache.borrow_mut();
    match borrowed.as_mut() {
        Some((cached_mod, _)) if *cached_mod == transition.pre => {
            *cached_mod = transition.post;
        }
        _ => *borrowed = None,
    }
}

fn rekey_timing_slots(
    slots: &mut [Option<TimingNowCache>],
    transition: ModTransition,
) {
    for slot in slots {
        match slot {
            Some((key, _)) if key.1 == transition.pre => {
                key.1 = transition.post;
            }
            _ => *slot = None,
        }
    }
}

fn rekey_caches(
    collection: &Collection,
    decks: Vec<ranki_model::EffectiveDeck>,
    transition: ModTransition,
) {
    rekey_preset_cache(&collection.preset_cache, transition);
    rekey_timing_cache(&collection.timing_config, transition);
    let _ = collection.options_cache.borrow_mut().replace(OptionsCache {
        modified: transition.post,
        decks,
    });
    let mut slots = collection.timing_now.get();
    rekey_timing_slots(&mut slots, transition);
    collection.timing_now.set(slots);
}

fn undo_answer_millis(
    conn: &Connection,
    before: &Card,
    revlog_id: Id,
) -> Result<Option<i64>, StoreError> {
    conn.query_row(
        "SELECT id FROM revlog WHERE id = ?1 AND cid = ?2 AND id = \
         (SELECT MAX(id) FROM revlog WHERE cid = ?2)",
        params![revlog_id, before.id],
        |row| row.get(0),
    )
    .optional()
    .map_err(backend)
}

fn restore_buried_siblings(
    conn: &Connection,
    before: &Card,
    millis: i64,
) -> Result<(), StoreError> {
    let mut statement = conn
        .prepare(
            "SELECT id, type, due FROM cards WHERE nid = ?1 AND queue = -2 AND id != ?2 AND mod = ?3",
        )
        .map_err(backend)?;
    let rows = statement
        .query_map(
            params![before.note_id, before.id, millis.div_euclid(1_000)],
            |row| {
                Ok((
                    row.get::<_, Id>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )
        .map_err(backend)?;
    let mut siblings = Vec::new();
    for row in rows {
        let (id, card_type, due) = row.map_err(backend)?;
        siblings.push((
            id,
            queue::restore_queue(CardType::from_code(card_type), due),
        ));
    }
    drop(statement);
    for (id, queue) in siblings {
        conn.execute(
            "UPDATE cards SET queue = ?1, usn = -1 WHERE id = ?2",
            params![queue, id],
        )
        .map_err(backend)?;
    }
    Ok(())
}

fn remove_leech_tag(
    conn: &Connection,
    before: &Card,
    usn: i32,
) -> Result<(), StoreError> {
    let stored: Option<(String, i64)> = conn
        .query_row(
            "SELECT tags, mod FROM notes WHERE id = ?1",
            [before.note_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(backend)?;
    let Some((stored_tags, stored_modified)) = stored else {
        return Ok(());
    };
    let mut tags = anki::decode_tags(&stored_tags);
    let Some(position) = tags
        .iter()
        .position(|tag| tag.eq_ignore_ascii_case("leech"))
    else {
        return Ok(());
    };
    let _ = tags.remove(position);
    let canonified = tags::canonify(&tags, conn, usn)?;
    let modified = next_stamp(stored_modified, anki::now_ms()?);
    conn.execute(
        "UPDATE notes SET tags = ?1, mod = ?2, usn = ?3 WHERE id = ?4",
        params![
            anki::encode_tags(&canonified),
            modified,
            usn,
            before.note_id,
        ],
    )
    .map_err(backend)?;
    Ok(())
}

impl Collection {
    pub fn timing(&self, now_secs: i64) -> Result<Timing, StoreError> {
        Ok(self.timing_full(now_secs)?.0)
    }

    pub fn timing_full(
        &self,
        now_secs: i64,
    ) -> Result<(Timing, TimingConfig), StoreError> {
        let modified = col_mod(&self.conn)?;
        self.timing_full_at(now_secs, modified)
    }

    pub(crate) fn timing_full_at(
        &self,
        now_secs: i64,
        modified: i64,
    ) -> Result<(Timing, TimingConfig), StoreError> {
        // Both caches key on col.mod, so another writer's rollover or offset change invalidates them here.
        let config = self.timing_config_at(modified)?;
        let cached = self.timing_now.get().into_iter().flatten().find_map(
            |(key, timing)| (key == (now_secs, modified)).then_some(timing),
        );
        if let Some(cached_timing) = cached {
            return Ok((cached_timing, config));
        }
        let created = self.collection_created()?;
        let timing = if config.scheduler_v1 {
            Timing::v1(now_secs, created)
        } else {
            let clock = SchedulerClock::from_offsets(
                config.creation_offset,
                anki::local_minutes_west(now_secs)?,
                config.rollover.or(Some(4)),
            );
            Timing::new(now_secs, created, clock)
        };
        let mut slots = self.timing_now.get();
        let target = slots
            .iter()
            .position(|entry| entry.is_none_or(|(key, _)| key.0 == now_secs))
            .unwrap_or(0);
        if let Some(slot) = slots.get_mut(target) {
            *slot = Some(((now_secs, modified), timing));
        }
        self.timing_now.set(slots);
        Ok((timing, config))
    }

    pub fn local_utc_offset(&self, now_secs: i64) -> Result<i32, StoreError> {
        Ok(anki::local_minutes_west(now_secs)?.saturating_mul(60))
    }

    pub fn write_rollover(&mut self, hour: u8) -> Result<(), StoreError> {
        if timing_config(&self.conn)?.scheduler_v1 {
            return Err(invalid(
                "rollover requires scheduler v2; upgrade the collection first",
            ));
        }
        let clamped = hour.min(23);
        let transaction = self.conn.transaction().map_err(backend)?;
        let _ = update_col(&transaction, false)?;
        ConfigEntry::synced("rollover", &json!(clamped)).write(&transaction)?;
        transaction.commit().map_err(backend)?;
        *self.timing_config.borrow_mut() = None;
        let _ = self.timing_now.take();
        Ok(())
    }

    fn timing_config_cached(&self) -> Result<TimingConfig, StoreError> {
        let modified = col_mod(&self.conn)?;
        self.timing_config_at(modified)
    }

    fn timing_config_at(
        &self,
        modified: i64,
    ) -> Result<TimingConfig, StoreError> {
        if let Some((cached_mod, config)) = self.timing_config.borrow().as_ref()
            && *cached_mod == modified
        {
            return Ok(*config);
        }
        let config = timing_config(&self.conn)?;
        *self.timing_config.borrow_mut() = Some((modified, config));
        Ok(config)
    }

    pub fn learn_ahead_secs(&self) -> Result<i64, StoreError> {
        self.timing_config_cached().map(|config| config.learn_ahead)
    }

    pub fn load_balancer_enabled(&self) -> Result<bool, StoreError> {
        self.timing_config_cached()
            .map(|config| config.load_balancer_enabled)
    }

    pub fn fsrs_enabled(&self) -> Result<bool, StoreError> {
        self.timing_config_cached()
            .map(|config| config.fsrs_enabled)
    }

    pub fn collection_warnings(&self) -> Result<Vec<String>, StoreError> {
        let config = self.timing_config_cached()?;
        let mut warnings = Vec::new();
        if config.scheduler_v1 {
            warnings.push(
                "collection uses scheduler v1 and Ranki has no SM-2 scheduler. \
                 Cards are scheduled with FSRS."
                    .to_owned(),
            );
        }
        if !config.fsrs_enabled {
            warnings.push(
                "collection has FSRS disabled and Ranki has no SM-2 scheduler. \
                 Cards are scheduled with FSRS and auto optimization is skipped."
                    .to_owned(),
            );
        }
        Ok(warnings)
    }
    pub fn revlog(&self, id: Id) -> Result<Option<RevLog>, StoreError> {
        self.conn
            .query_row(
                "SELECT id, cid, usn, ease, ivl, lastIvl, factor, time, type FROM revlog WHERE id = \
                 ?1",
                [id],
                records::revlog_from_row,
            )
            .optional()
            .map_err(backend)
    }

    pub fn layout_normalized(&self) -> Result<bool, StoreError> {
        let schema_version: i64 = self
            .conn
            .prepare_cached("PRAGMA schema_version")
            .map_err(backend)?
            .query_row([], |row| row.get(0))
            .map_err(backend)?;
        if let Some((cached_version, value)) = self.layout_normalized.get()
            && cached_version == schema_version
        {
            return Ok(value);
        }
        let value = options::normalized(&self.conn)?;
        self.layout_normalized.set(Some((schema_version, value)));
        Ok(value)
    }

    fn rekey_review_caches(
        &self,
        decks: Vec<ranki_model::EffectiveDeck>,
        transition: ModTransition,
    ) {
        rekey_caches(self, decks, transition);
    }

    /// Persists several scheduled reviews in one transaction.
    ///
    /// Every decision must still match the card revision it was computed
    /// from. A batch therefore cannot contain a decision for a sibling
    /// card that an earlier decision in the same batch buries, since the
    /// burial stamps that card.
    ///
    /// # Errors
    ///
    /// Returns an error when a card does not exist, when a card changed
    /// since its decision was computed, or when a write fails. A failed
    /// batch writes nothing.
    pub fn apply_reviews(
        &mut self,
        decisions: &[ReviewDecision],
    ) -> Result<(), StoreError> {
        let today = self.timing(anki::now_secs()?)?.days_elapsed;
        let pre_mod = col_mod(&self.conn)?;
        let (cached_decks, cached_presets) =
            self.queue_options_strict_at(pre_mod)?;
        let cached_normalized = self.layout_normalized()?;
        let transaction = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(backend)?;
        let snapshot_mod = col_mod(&transaction)?;
        let (mut decks, presets, normalized): (
            Vec<ranki_model::EffectiveDeck>,
            Vec<ranki_model::DeckPreset>,
            bool,
        ) = if snapshot_mod == pre_mod {
            (cached_decks, cached_presets, cached_normalized)
        } else {
            (
                options::effective_decks(&transaction)?,
                options::presets(&transaction)?,
                options::normalized(&transaction)?,
            )
        };
        let usn = update_col(&transaction, false)?;
        let mut batch = ReviewBatch {
            transaction: &transaction,
            usn,
            today,
            normalized,
            decks: &mut decks,
            presets: &presets,
        };
        for decision in decisions {
            batch.apply(decision)?;
        }
        let new_mod = read_stamps(&transaction)?.modified;
        transaction.commit().map_err(backend)?;
        self.rekey_review_caches(
            decks,
            ModTransition {
                pre: snapshot_mod,
                post: new_mod,
            },
        );
        Ok(())
    }

    pub fn apply_review_with_leech(
        &mut self,
        decision: &ReviewDecision,
        leech_enabled: bool,
    ) -> Result<AppliedReview, StoreError> {
        let today = self.timing(anki::now_secs()?)?.days_elapsed;
        let pre_mod = col_mod(&self.conn)?;
        let (cached_decks, cached_presets) =
            self.queue_options_strict_at(pre_mod)?;
        let cached_normalized = self.layout_normalized()?;
        let transaction = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(backend)?;
        let snapshot_mod = col_mod(&transaction)?;
        let (mut decks, presets, normalized): (
            Vec<ranki_model::EffectiveDeck>,
            Vec<ranki_model::DeckPreset>,
            bool,
        ) = if snapshot_mod == pre_mod {
            (cached_decks, cached_presets, cached_normalized)
        } else {
            (
                options::effective_decks(&transaction)?,
                options::presets(&transaction)?,
                options::normalized(&transaction)?,
            )
        };
        let current = card_revision_full(&transaction, decision.card.id)?;
        let expected = (decision.expected_modified, decision.expected_usn);
        if current.is_none_or(|(modified, usn, ..)| (modified, usn) != expected)
        {
            return Err(invalid("card changed since it was loaded"));
        }
        let known_previous = current.map(|(modified, _, queue, did, odid)| {
            (queue, did, odid, modified)
        });
        let usn = update_col(&transaction, false)?;
        let applied = ReviewWrite {
            transaction: &transaction,
            usn,
            decision,
            today,
            leech_enabled,
            normalized,
            decks: &mut decks,
            presets: &presets,
            known_previous,
        }
        .execute()?;
        let new_mod = read_stamps(&transaction)?.modified;
        transaction.commit().map_err(backend)?;
        self.rekey_review_caches(
            decks,
            ModTransition {
                pre: snapshot_mod,
                post: new_mod,
            },
        );
        Ok(applied)
    }

    pub fn undo_review_impl(
        &mut self,
        undo: UndoReview<'_>,
    ) -> Result<bool, StoreError> {
        let before = undo.before;
        let today = self.timing(anki::now_secs()?)?.days_elapsed;
        let Some(millis) =
            undo_answer_millis(&self.conn, before, undo.revlog_id)?
        else {
            return Ok(false);
        };
        let charged_day = match undo.answer_day {
            Some(day) => day,
            None => self.timing(millis.div_euclid(1_000))?.days_elapsed,
        };
        let transaction = self.conn.transaction().map_err(backend)?;
        let usn = update_col(&transaction, false)?;
        transaction
            .execute(
                "DELETE FROM revlog WHERE id = ?1 AND cid = ?2",
                params![undo.revlog_id, before.id],
            )
            .map_err(backend)?;
        write_card_row(
            &transaction,
            before,
            CardStamp::new(before.modified, usn),
        )?;
        restore_buried_siblings(&transaction, before, millis)?;
        let home = home_deck(before.deck_id, before.original_deck_id);
        if charged_day == today {
            let mut decks = effective_decks(&transaction)?;
            let mut delta = DeckCountDelta::new(
                home,
                today,
                options::normalized(&transaction)?,
            );
            delta.uncount_queue(before.queue);
            adjust_deck_counts(&transaction, &mut decks, &delta)?;
        }
        if undo.leech_tag_added {
            remove_leech_tag(&transaction, before, usn)?;
        }
        transaction.commit().map_err(backend)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::{due_day_for_date, timing_config};
    use crate::conn::backend;
    use chrono::NaiveDate;
    use ranki_model::Timing;
    use rusqlite::Connection;

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    #[test]
    fn dst_rollovers_name_the_right_anki_today() {
        let timing = Timing {
            now: 1_710_072_000,
            days_elapsed: 100,
            next_day_at: 1_710_129_600,
        };
        assert_eq!(due_day_for_date(&timing, 14_400, date(2024, 3, 10)), 100);
        assert_eq!(due_day_for_date(&timing, 14_400, date(2024, 3, 11)), 101);
        let timing = Timing {
            now: 1_730_640_000,
            days_elapsed: 100,
            next_day_at: 1_730_692_800,
        };
        assert_eq!(due_day_for_date(&timing, 18_000, date(2024, 11, 2)), 100);
        assert_eq!(due_day_for_date(&timing, 18_000, date(2024, 11, 3)), 101);
        let timing = Timing {
            now: 1_730_611_800,
            days_elapsed: 200,
            next_day_at: 1_730_692_800,
        };
        assert_eq!(due_day_for_date(&timing, 14_400, date(2024, 11, 3)), 200);
        assert_eq!(due_day_for_date(&timing, 14_400, date(2024, 11, 4)), 201);
        let timing = Timing {
            now: 1_710_045_000,
            days_elapsed: 100,
            next_day_at: 1_710_129_600,
        };
        assert_eq!(due_day_for_date(&timing, 18_000, date(2024, 3, 9)), 100);
        assert_eq!(due_day_for_date(&timing, 18_000, date(2024, 3, 10)), 101);
        let conn = Connection::open_in_memory().expect("connection");
        conn.execute_batch(
            "CREATE TABLE config (key TEXT PRIMARY KEY, val BLOB); \
             INSERT INTO config (key, val) VALUES \
            ('loadBalancerEnabled', x'66616c7365'), \
            ('fsrs', x'66616c7365'), \
            ('schedVer', x'32');",
        )
        .expect("seed config");
        let config = timing_config(&conn).map_err(backend).expect("config");
        assert!(!config.load_balancer_enabled);
        assert!(!config.fsrs_enabled);
        assert!(!config.scheduler_v1);
    }
}
