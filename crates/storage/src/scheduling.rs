#![expect(
    clippy::redundant_pub_crate,
    reason = "the timing config is crate visible for the facade and store"
)]
//! Deck steps, retention, timing, rollover, reviews and position
//! helpers.

use crate::Collection;
use crate::anki;
use crate::answers::adjust_deck_counts;
use crate::answers::card_revision;
use crate::answers::write_card_row;
use crate::answers::write_review;
use crate::col::col_mod;
use crate::col::conf_text;
use crate::col::next_stamp;
use crate::col::parse_conf;
use crate::col::parse_position;
use crate::col::read_stamps;
use crate::col::update_col;
use crate::conn::backend;
use crate::conn::invalid;
use crate::decks::OptionsCache;
use crate::home_deck;
use crate::options;
use crate::options::effective_decks;
use crate::queue;
use crate::records;
use crate::tags;
use ranki_model::AppliedReview;
use ranki_model::Card;
use ranki_model::CardQueue;
use ranki_model::CardType;
use ranki_model::DeckSteps;
use ranki_model::Id;
use ranki_model::RevLog;
use ranki_model::ReviewDecision;
use ranki_model::StoreError;
use ranki_model::Timing;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::Transaction;
use rusqlite::params;
use rusqlite::types::Value as SqlValue;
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

#[expect(
    clippy::excessive_nesting,
    clippy::shadow_reuse,
    reason = "deck lookup keeps Anki's metadata fallbacks together"
)]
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
    let Some((decks, dconf)) = raw else {
        return Ok(None);
    };
    let decks: Json = serde_json::from_str(&decks)
        .map_err(|error| invalid(error.to_string()))?;
    let dconf: Json = serde_json::from_str(&dconf)
        .map_err(|error| invalid(error.to_string()))?;
    let Some(deck) = decks.get(deck_id.to_string()).or_else(|| {
        decks.as_object().and_then(|entries| {
            entries.values().find(|entry| {
                entry.get("id").and_then(Json::as_i64) == Some(deck_id)
            })
        })
    }) else {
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

#[expect(
    clippy::shadow_reuse,
    reason = "decoded blobs replace their optional query results"
)]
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
    let kind: Option<Vec<u8>> = conn
        .query_row("SELECT kind FROM decks WHERE id = ?1", [deck_id], |row| {
            row.get(0)
        })
        .optional()
        .map_err(backend)?;
    let Some(kind) = kind else {
        return Ok(None);
    };
    let Some(config_id) = anki::deck_kind_config_id(&kind) else {
        return Ok(None);
    };
    let config: Option<Vec<u8>> = conn
        .query_row(
            "SELECT config FROM deck_config WHERE id = ?1",
            [config_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(backend)?;
    let Some(config) = config else {
        return Ok(None);
    };
    Ok(Some(DeckSteps {
        learning: steps_from_float_minutes(&anki::protobuf_floats(&config, 1)),
        relearning: steps_from_float_minutes(&anki::protobuf_floats(
            &config, 2,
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
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "seconds are checked against the u32 range"
    )]
    let value = seconds as u32;
    Some(value)
}

/// The position a missing or corrupt `nextPos` falls back to: one past the
/// highest new-card position already in use, so positions stay unique.
fn fallback_position(conn: &Connection) -> Result<i64, StoreError> {
    let highest: Option<Option<i64>> = conn
        .query_row("SELECT MAX(due) FROM cards WHERE type = 0", [], |row| {
            row.get::<_, Option<i64>>(0)
        })
        .optional()
        .map_err(backend)?;
    Ok(highest.flatten().map_or(1, |due| due.saturating_add(1)))
}

/// Reads the next new-card position.
///
/// Schema-18 collections keep configuration in the `config` table and leave
/// `col.conf` empty, so both paths are supported.
pub fn next_position(conn: &Connection) -> Result<i64, StoreError> {
    if records::table_exists(conn, "config")? {
        let stored: Option<SqlValue> = conn
            .query_row(
                "SELECT val FROM config WHERE key = 'nextPos'",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)?;
        let position = match stored {
            Some(SqlValue::Blob(bytes)) => parse_position(&bytes),
            Some(SqlValue::Text(text)) => text.parse().ok(),
            Some(SqlValue::Integer(value)) => Some(value),
            _ => None,
        };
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
    if records::table_exists(transaction, "config")? {
        return transaction
            .execute(
                "INSERT INTO config (key, usn, mtime_secs, val) \
                 VALUES ('nextPos', -1, ?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET val = excluded.val, \
                 mtime_secs = excluded.mtime_secs, usn = excluded.usn",
                params![anki::now_secs()?, position.to_string().into_bytes()],
            )
            .map(|_| ())
            .map_err(backend);
    }
    let col = records::read_col(transaction)?;
    let mut config = parse_conf(&col.conf)?;
    let object = config
        .as_object_mut()
        .ok_or_else(|| invalid("conf is not an object"))?;
    object.insert("nextPos".into(), json!(position));
    let config_json = serde_json::to_string(&config)
        .map_err(|error| invalid(error.to_string()))?;
    transaction
        .execute("UPDATE col SET conf = ?1 WHERE id = 1", [config_json])
        .map(|_| ())
        .map_err(backend)
}

#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Anki stores these toggles independently in collection config"
)]
pub(crate) struct TimingConfig {
    creation_offset: Option<i32>,
    pub(crate) rollover: Option<u8>,
    scheduler_v1: bool,
    pub(crate) learn_ahead: i64,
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
    let scheduler_v1 = object
        .get("schedVer")
        .and_then(Json::as_i64)
        .is_none_or(|version| version < 2);
    let learn_ahead = object
        .get("collapseTime")
        .and_then(Json::as_i64)
        .unwrap_or(1200)
        .clamp(0, 86_400);
    let load_balancer_enabled = object
        .get("loadBalancerEnabled")
        .and_then(Json::as_bool)
        .unwrap_or(true);
    let fsrs_enabled =
        object.get("fsrs").and_then(Json::as_bool).unwrap_or(true);
    TimingConfig {
        creation_offset,
        rollover,
        scheduler_v1,
        learn_ahead,
        load_balancer_enabled,
        fsrs_enabled,
    }
}

pub(crate) fn timing_config(
    conn: &Connection,
) -> Result<TimingConfig, StoreError> {
    if records::table_exists(conn, "config")? {
        let value = |key: &str| -> Result<Option<Json>, StoreError> {
            let stored: Option<SqlValue> = conn
                .query_row(
                    "SELECT val FROM config WHERE key = ?1",
                    [key],
                    |row| row.get(0),
                )
                .optional()
                .map_err(backend)?;
            Ok(match stored {
                Some(SqlValue::Blob(bytes)) => {
                    serde_json::from_slice(&bytes).ok()
                }
                Some(SqlValue::Text(text)) => serde_json::from_str(&text).ok(),
                Some(SqlValue::Integer(number)) => Some(Json::from(number)),
                _ => None,
            })
        };
        let learn_ahead = match value("collapseTime")? {
            Some(json) if let Some(secs) = json.as_i64() => {
                secs.clamp(0, 86_400)
            }
            _ => queue::config_number(conn, "collapseTime", 1200)
                .clamp(0, 86_400),
        };
        return Ok(TimingConfig {
            creation_offset: value("creationOffset")?
                .and_then(|json| json.as_i64())
                .and_then(|number| i32::try_from(number).ok()),
            rollover: value("rollover")?
                .and_then(|json| json.as_u64())
                .and_then(|number| u8::try_from(number).ok()),
            scheduler_v1: value("schedVer")?
                .and_then(|json| json.as_i64())
                .is_none_or(|version| version < 2),
            learn_ahead,
            load_balancer_enabled: value("loadBalancerEnabled")?
                .and_then(|json| json.as_bool())
                .unwrap_or(true),
            fsrs_enabled: value("fsrs")?
                .and_then(|json| json.as_bool())
                .unwrap_or(true),
        });
    }
    Ok(timing_config_from_conf(&conf_text(conn)?))
}

/// The Anki day number a calendar date falls on, from the timing of the
/// current Anki day. The current day starts a day before `next_day_at`, so
/// a date picked before the rollover hour still lands on the day the
/// collection calls today, not the calendar one. `local_offset_secs` is
/// the west-of-UTC offset used to build the timing (the offset at now),
/// in seconds: 18000 for EST and 14400 for EDT.
#[must_use]
pub fn due_day_for_date(
    timing: &ranki_model::Timing,
    local_offset_secs: i32,
    target: chrono::NaiveDate,
) -> i64 {
    // The next Anki day starts at `next_day_at`. Converting that instant
    // with the offset the timing was built from, then stepping back one
    // calendar day, names the current Anki day even in the hours around a
    // DST transition, where the offset at `next_day_at` itself differs.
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

impl Collection {
    /// Returns Anki's day boundary for `now_secs`.
    ///
    /// # Errors
    /// Returns an error when the collection metadata cannot be read.
    pub fn timing(&self, now_secs: i64) -> Result<Timing, StoreError> {
        Ok(self.timing_full(now_secs)?.0)
    }

    /// The day boundary for `now_secs` with the config it came from, so
    /// callers that also need `learn_ahead` share one `col.mod` read.
    pub(crate) fn timing_full(
        &self,
        now_secs: i64,
    ) -> Result<(Timing, TimingConfig), StoreError> {
        // Both caches key on col.mod, so another writer changing the
        // rollover or offset invalidates them here instead of never. Two
        // timing slots keep the caller's `now` and the real `now` from
        // evicting each other on every due query.
        let modified = col_mod(&self.conn)?;
        let config = self.timing_config_at(modified)?;
        for entry in self.timing_now.get() {
            if let Some((cached_now, cached)) = entry
                && cached_now == (now_secs, modified)
            {
                return Ok((cached, config));
            }
        }
        let created = self.collection_created()?;
        let timing = if config.scheduler_v1 {
            Timing::v1(now_secs, created)
        } else {
            Timing::new(
                now_secs,
                created,
                config.creation_offset,
                anki::local_minutes_west(now_secs)?,
                config.rollover.or(Some(4)),
            )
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

    /// Returns the local offset from UTC at `now_secs`, in seconds west of UTC.
    ///
    /// # Errors
    /// Returns an error when the local timezone cannot be read.
    pub fn local_utc_offset(&self, now_secs: i64) -> Result<i32, StoreError> {
        Ok(anki::local_minutes_west(now_secs)?.saturating_mul(60))
    }

    /// Sets the local hour when Anki starts a new day.
    ///
    /// # Errors
    /// Returns an error when the collection config cannot be written.
    pub fn write_rollover(&mut self, hour: u8) -> Result<(), StoreError> {
        if timing_config(&self.conn)?.scheduler_v1 {
            return Err(invalid(
                "rollover requires scheduler v2; upgrade the collection first",
            ));
        }
        let clamped = hour.min(23);
        let transaction = self.conn.transaction().map_err(backend)?;
        let _ = update_col(&transaction, false)?;
        if records::table_exists(&transaction, "config")? {
            transaction
                .execute(
                    "INSERT INTO config (key, usn, mtime_secs, val) \
                     VALUES ('rollover', -1, ?1, ?2) \
                     ON CONFLICT(key) DO UPDATE SET val = excluded.val, \
                     mtime_secs = excluded.mtime_secs, usn = excluded.usn",
                    params![
                        anki::now_secs()?,
                        json!(clamped).to_string().into_bytes()
                    ],
                )
                .map_err(backend)?;
        } else {
            let col = records::read_col(&transaction)?;
            let mut config = parse_conf(&col.conf)?;
            let object = config
                .as_object_mut()
                .ok_or_else(|| invalid("conf is not an object"))?;
            let _ = object.insert(String::from("rollover"), json!(clamped));
            let text = serde_json::to_string(&config).map_err(backend)?;
            transaction
                .execute("UPDATE col SET conf = ?1 WHERE id = 1", [text])
                .map_err(backend)?;
        }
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

    /// Returns Anki's learn-ahead window in seconds, from `collapseTime`.
    ///
    /// # Errors
    ///
    /// Returns an error when the collection config cannot be read.
    pub fn learn_ahead_secs(&self) -> Result<i64, StoreError> {
        self.timing_config_cached().map(|config| config.learn_ahead)
    }

    /// Returns whether `loadBalancerEnabled` allows load balancing.
    ///
    /// # Errors
    ///
    /// Returns an error when the collection config cannot be read.
    pub fn load_balancer_enabled(&self) -> Result<bool, StoreError> {
        self.timing_config_cached()
            .map(|config| config.load_balancer_enabled)
    }

    /// Returns whether the collection config enables FSRS.
    ///
    /// # Errors
    ///
    /// Returns an error when the collection config cannot be read.
    pub fn fsrs_enabled(&self) -> Result<bool, StoreError> {
        self.timing_config_cached()
            .map(|config| config.fsrs_enabled)
    }

    /// Scheduling decisions a user should see at startup.
    ///
    /// Ranki has no SM-2 scheduler. A scheduler v1 or FSRS off collection
    /// therefore keeps FSRS scheduling and says so instead of silently
    /// building a scheduler the collection did not ask for.
    ///
    /// # Errors
    ///
    /// Returns an error when the collection config cannot be read.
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
    /// Returns a single review log entry by id.
    ///
    /// # Errors
    ///
    /// Returns an error when the database cannot be read.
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

    /// The schema-18 layout flag, cached on the schema version so a
    /// conversion under this connection recomputes it.
    ///
    /// # Errors
    ///
    /// Returns an error when the collection metadata cannot be read.
    pub(crate) fn layout_normalized(&self) -> Result<bool, StoreError> {
        let schema_version: i64 = self
            .conn
            .pragma_query_value(None, "schema_version", |row| row.get(0))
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

    /// Points the mod-keyed caches at the stamp a review commit wrote.
    /// The write changed deck counters (threaded through `decks`) and
    /// bumps only, so contents stamped at `pre_mod` stay valid. Entries
    /// stamped earlier may predate an external config change the review
    /// never saw, so they are cleared instead of restamped.
    #[expect(
        clippy::too_many_arguments,
        reason = "both stamps and the threaded decks are the inputs"
    )]
    fn rekey_review_caches(
        &self,
        new_mod: i64,
        decks: Vec<ranki_model::EffectiveDeck>,
        pre_mod: i64,
    ) {
        {
            let mut cache = self.preset_cache.borrow_mut();
            match cache.as_mut() {
                Some(entry) if entry.modified == pre_mod => {
                    entry.modified = new_mod;
                }
                _ => *cache = None,
            }
        }
        {
            let mut cache = self.timing_config.borrow_mut();
            match cache.as_mut() {
                Some((cached_mod, _)) if *cached_mod == pre_mod => {
                    *cached_mod = new_mod;
                }
                _ => *cache = None,
            }
        }
        let _ = self.options_cache.borrow_mut().replace(OptionsCache {
            modified: new_mod,
            decks,
        });
        let mut slots = self.timing_now.get();
        for slot in &mut slots {
            match slot {
                Some((key, _)) if key.1 == pre_mod => key.1 = new_mod,
                _ => *slot = None,
            }
        }
        self.timing_now.set(slots);
    }

    /// Persists several scheduled reviews and their log entries in one
    /// transaction.
    ///
    /// # Errors
    ///
    /// Returns an error when any card does not exist or the write fails. A
    /// failed batch writes nothing.
    pub fn apply_reviews(
        &mut self,
        decisions: &[ReviewDecision],
    ) -> Result<(), StoreError> {
        let today = self.timing(anki::now_secs()?)?.days_elapsed;
        let pre_mod = col_mod(&self.conn)?;
        let (cached_decks, _) = self.queue_options()?;
        let cached_presets = self.cached_presets(pre_mod)?;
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
        for decision in decisions {
            write_review(
                &transaction,
                usn,
                decision,
                today,
                true,
                &mut decks,
                &presets,
                normalized,
            )?;
        }
        let new_mod = read_stamps(&transaction)?.modified;
        transaction.commit().map_err(backend)?;
        self.rekey_review_caches(new_mod, decks, snapshot_mod);
        Ok(())
    }

    pub(crate) fn apply_review_with_leech(
        &mut self,
        decision: &ReviewDecision,
        leech_enabled: bool,
    ) -> Result<AppliedReview, StoreError> {
        let today = self.timing(anki::now_secs()?)?.days_elapsed;
        let pre_mod = col_mod(&self.conn)?;
        let (cached_decks, _) = self.queue_options()?;
        let cached_presets = self.cached_presets(pre_mod)?;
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
        let current = card_revision(&transaction, decision.card.id)?;
        if current != Some((decision.expected_modified, decision.expected_usn))
        {
            return Err(invalid("card changed since it was loaded"));
        }
        let usn = update_col(&transaction, false)?;
        let applied = write_review(
            &transaction,
            usn,
            decision,
            today,
            leech_enabled,
            &mut decks,
            &presets,
            normalized,
        )?;
        let new_mod = read_stamps(&transaction)?.modified;
        transaction.commit().map_err(backend)?;
        self.rekey_review_caches(new_mod, decks, snapshot_mod);
        Ok(applied)
    }

    #[expect(
        clippy::too_many_lines,
        clippy::too_many_arguments,
        reason = "undo restores the card, note tag, buried siblings and counters in one transaction"
    )]
    pub(crate) fn undo_review_impl(
        &mut self,
        before: &Card,
        revlog_id: Id,
        answer_day: Option<u32>,
        leech_tag_added: bool,
    ) -> Result<bool, StoreError> {
        let today = self.timing(anki::now_secs()?)?.days_elapsed;
        let answer_millis: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM revlog WHERE id = ?1 AND cid = ?2 AND id = \
                 (SELECT MAX(id) FROM revlog WHERE cid = ?2)",
                params![revlog_id, before.id],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)?;
        let Some(millis) = answer_millis else {
            return Ok(false);
        };
        let charged_day = match answer_day {
            Some(day) => day,
            None => self.timing(millis.div_euclid(1_000))?.days_elapsed,
        };
        let transaction = self.conn.transaction().map_err(backend)?;
        let usn = update_col(&transaction, false)?;
        transaction
            .execute(
                "DELETE FROM revlog WHERE id = ?1 AND cid = ?2",
                params![revlog_id, before.id],
            )
            .map_err(backend)?;
        write_card_row(&transaction, before, before.modified, usn)?;
        let mut statement = transaction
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
            transaction
                .execute(
                    "UPDATE cards SET queue = ?1 WHERE id = ?2",
                    params![queue, id],
                )
                .map_err(backend)?;
        }
        let home = home_deck(before.deck_id, before.original_deck_id);
        let (new_delta, review_delta) = match before.queue {
            CardQueue::New => (-1_i64, 0_i64),
            CardQueue::Review | CardQueue::DayLearning => (0, -1),
            CardQueue::Learning
            | CardQueue::Suspended
            | CardQueue::Buried
            | CardQueue::ManuallyBuried
            | CardQueue::Preview => (0, 0),
        };
        if charged_day == today {
            let mut decks = effective_decks(&transaction)?;
            let normalized = options::normalized(&transaction)?;
            adjust_deck_counts(
                &transaction,
                &mut decks,
                home,
                today,
                new_delta,
                review_delta,
                normalized,
            )?;
        }
        if leech_tag_added {
            let stored: Option<(String, i64)> = transaction
                .query_row(
                    "SELECT tags, mod FROM notes WHERE id = ?1",
                    [before.note_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(backend)?;
            if let Some((stored_tags, stored_modified)) = stored {
                let mut tags = anki::decode_tags(&stored_tags);
                if let Some(position) = tags
                    .iter()
                    .position(|tag| tag.eq_ignore_ascii_case("leech"))
                {
                    let _ = tags.remove(position);
                    let canonified = tags::canonify(&tags, &transaction, usn)?;
                    let modified = next_stamp(stored_modified, anki::now_ms()?);
                    transaction
                        .execute(
                            "UPDATE notes SET tags = ?1, mod = ?2, usn = ?3 WHERE id = ?4",
                            params![
                                anki::encode_tags(&canonified),
                                modified,
                                usn,
                                before.note_id,
                            ],
                        )
                        .map_err(backend)?;
                }
            }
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
    fn timing_config_reads_toggles_from_the_config_table() {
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

    #[test]
    fn spring_forward_rollover_midnight_names_the_right_anki_today() {
        // America/New_York springs forward on 2024-03-10. The next Anki
        // day starts 2024-03-11 00:00 EDT (04:00 UTC, west offset 14400).
        let timing = Timing {
            now: 1_710_072_000,
            days_elapsed: 100,
            next_day_at: 1_710_129_600,
        };
        assert_eq!(due_day_for_date(&timing, 14_400, date(2024, 3, 10)), 100);
        assert_eq!(due_day_for_date(&timing, 14_400, date(2024, 3, 11)), 101);
    }

    #[test]
    fn fall_back_rollover_late_evening_names_the_right_anki_today() {
        // America/New_York falls back on 2024-11-03. With a 23:00 rollover
        // the next Anki day starts 2024-11-03 23:00 EST (west offset 18000).
        let timing = Timing {
            now: 1_730_640_000,
            days_elapsed: 100,
            next_day_at: 1_730_692_800,
        };
        assert_eq!(due_day_for_date(&timing, 18_000, date(2024, 11, 2)), 100);
        assert_eq!(due_day_for_date(&timing, 18_000, date(2024, 11, 3)), 101);
    }

    #[test]
    fn fall_back_before_the_transition_names_the_rolled_over_day() {
        // Rollover 0, 01:30 EDT on 2024-11-03 (05:30 UTC). The timing
        // already rolled to Nov 3 at midnight EDT, and the next rollover
        // is 2024-11-04 00:00 EST built with the EDT offset still in
        // effect at now (west 14400).
        let timing = Timing {
            now: 1_730_611_800,
            days_elapsed: 200,
            next_day_at: 1_730_692_800,
        };
        assert_eq!(due_day_for_date(&timing, 14_400, date(2024, 11, 3)), 200);
        assert_eq!(due_day_for_date(&timing, 14_400, date(2024, 11, 4)), 201);
    }

    #[test]
    fn spring_eve_after_rollover_names_the_timing_day() {
        // Rollover 23, 23:30 EST on 2024-03-09 (04:30 UTC next day). The
        // timing label is Mar 9, and the next rollover instant built with
        // the EST offset in effect at now (west 18000) is 2024-03-11 04:00 UTC.
        let timing = Timing {
            now: 1_710_045_000,
            days_elapsed: 100,
            next_day_at: 1_710_129_600,
        };
        assert_eq!(due_day_for_date(&timing, 18_000, date(2024, 3, 9)), 100);
        assert_eq!(due_day_for_date(&timing, 18_000, date(2024, 3, 10)), 101);
    }
}
