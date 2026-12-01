//! Anki's load balancer: the review load it spreads cards across, and the
//! collection setting that turns it on.

use chrono::Datelike as _;
use ranki_model::EffectiveDeck;
use ranki_model::Id;
use ranki_model::LoadBalance;
use ranki_model::LoadBalanceDay;
use ranki_model::StoreError;
use ranki_model::Timing;
use rusqlite::Connection;
use rusqlite::OptionalExtension as _;
use rusqlite::params;
use rusqlite::types::Value as SqlValue;
use serde_json::Value as Json;
use serde_json::json;

use crate::Collection;
use crate::anki;
use crate::col::parse_conf;
use crate::col::update_col;
use crate::conn::backend;
use crate::conn::invalid;
use crate::records;

/// Days Anki reads ahead: its 90-day balancing range plus ten percent, so
/// siblings just past a window still count.
const WINDOW_DAYS: u32 = 99;

const SETTING: &str = "loadBalancerEnabled";

impl Collection {
    /// Reads the review load a card's preset is balanced across.
    ///
    /// Returns `None` when the collection has load balancing off, which leaves
    /// scheduling to plain fuzz.
    ///
    /// # Errors
    /// Returns an error when the collection or its cards cannot be read.
    #[expect(
        clippy::too_many_arguments,
        reason = "a window needs the deck, the note and the day boundaries"
    )]
    pub(crate) fn load_balance_window(
        &self,
        deck_id: Id,
        note_id: Id,
        timing: &Timing,
    ) -> Result<Option<LoadBalance>, StoreError> {
        let (decks, presets) = self.queue_options()?;
        let Some(deck) = decks.iter().find(|deck| deck.id == deck_id) else {
            return Ok(None);
        };
        let Some(preset) =
            presets.iter().find(|preset| preset.id == deck.preset_id)
        else {
            return Ok(None);
        };
        if !preset.load_balancer_enabled {
            return Ok(None);
        }
        let request = Window {
            decks: &decks,
            preset_id: preset.id,
            siblings: preset.bury_reviews.then_some(note_id),
        };
        let days = window(&self.conn, &request, timing)?;
        Ok(Some(LoadBalance {
            days,
            easy_days: preset.easy_days_percentages.clone(),
        }))
    }

    /// Turns the collection's load balancer on or off, as Anki's preferences
    /// do.
    ///
    /// # Errors
    /// Returns an error when the collection config cannot be written.
    pub(crate) fn write_load_balancer(
        &mut self,
        enabled: bool,
    ) -> Result<(), StoreError> {
        let transaction = self.conn.transaction().map_err(backend)?;
        let _ = update_col(&transaction, false)?;
        if records::table_exists(&transaction, "config")? {
            transaction
                .execute(
                    "INSERT INTO config (key, usn, mtime_secs, val) \
                     VALUES (?1, -1, ?2, ?3) \
                     ON CONFLICT(key) DO UPDATE SET val = excluded.val, \
                     mtime_secs = excluded.mtime_secs, usn = excluded.usn",
                    params![
                        SETTING,
                        anki::now_secs()?,
                        json!(enabled).to_string().into_bytes()
                    ],
                )
                .map_err(backend)?;
        } else {
            let col = records::read_col(&transaction)?;
            let mut config = parse_conf(&col.conf)?;
            let object = config
                .as_object_mut()
                .ok_or_else(|| invalid("conf is not an object"))?;
            let _ = object.insert(SETTING.to_owned(), json!(enabled));
            let text = serde_json::to_string(&config).map_err(backend)?;
            transaction
                .execute("UPDATE col SET conf = ?1 WHERE id = 1", [text])
                .map_err(backend)?;
        }
        transaction.commit().map_err(backend)?;
        Ok(())
    }
}

/// Whether the collection spreads reviews across nearby days.
///
/// Anki keeps the setting in the `config` table once a collection is
/// normalized and in `col.conf` before that.
///
/// # Errors
/// Returns an error when the collection config cannot be read.
pub fn enabled(conn: &Connection) -> Result<bool, StoreError> {
    if records::table_exists(conn, "config")? {
        let stored: Option<SqlValue> = conn
            .query_row(
                "SELECT val FROM config WHERE key = ?1",
                [SETTING],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)?;
        let parsed = match stored {
            Some(SqlValue::Blob(bytes)) => serde_json::from_slice(&bytes).ok(),
            Some(SqlValue::Text(text)) => serde_json::from_str(&text).ok(),
            Some(SqlValue::Integer(number)) => Some(Json::Bool(number != 0)),
            _ => None,
        };
        return Ok(parsed.as_ref().and_then(Json::as_bool).unwrap_or(true));
    }
    let stored_conf: Option<SqlValue> = conn
        .query_row("SELECT conf FROM col WHERE id = 1", [], |row| row.get(0))
        .optional()
        .map_err(backend)?;
    let parsed: Option<Json> = match stored_conf {
        Some(SqlValue::Text(text)) => serde_json::from_str(&text).ok(),
        Some(SqlValue::Blob(bytes)) => serde_json::from_slice(&bytes).ok(),
        _ => None,
    };
    Ok(parsed
        .as_ref()
        .and_then(|conf| conf.get(SETTING))
        .and_then(Json::as_bool)
        .unwrap_or(true))
}

/// What one preset's window is built from.
struct Window<'a> {
    decks: &'a [EffectiveDeck],
    preset_id: Id,
    siblings: Option<Id>,
}

/// Counts the cards due on each day of the window, and marks the days where
/// another card of the same note is due.
fn window(
    conn: &Connection,
    request: &Window<'_>,
    timing: &Timing,
) -> Result<Vec<LoadBalanceDay>, StoreError> {
    let mut days =
        Vec::with_capacity(usize::try_from(WINDOW_DAYS).unwrap_or_default());
    for index in 0..WINDOW_DAYS {
        days.push(LoadBalanceDay {
            cards: 0,
            weekday: weekday(timing, index)?,
            sibling: false,
        });
    }
    let today = i64::from(timing.days_elapsed);
    let end = today.saturating_add(i64::from(WINDOW_DAYS));
    let mut statement = conn
        .prepare("SELECT due, nid, did FROM cards WHERE due >= ?1 AND due < ?2")
        .map_err(backend)?;
    let rows = statement
        .query_map(params![today, end], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Id>(1)?,
                row.get::<_, Id>(2)?,
            ))
        })
        .map_err(backend)?;
    for row in rows {
        let (due, note, deck_id) = row.map_err(backend)?;
        let Ok(index) = usize::try_from(due.saturating_sub(today)) else {
            continue;
        };
        let Some(day) = days.get_mut(index) else {
            continue;
        };
        let same_preset = request.decks.iter().any(|deck| {
            deck.id == deck_id && deck.preset_id == request.preset_id
        });
        if same_preset {
            day.cards = day.cards.saturating_add(1);
        }
        if Some(note) == request.siblings {
            day.sibling = true;
        }
    }
    Ok(days)
}

/// The weekday of the day `index` days from today, Monday is 0.
fn weekday(timing: &Timing, index: u32) -> Result<u8, StoreError> {
    let offset = i64::from(index).saturating_sub(1).saturating_mul(86_400);
    let stamp = timing.next_day_at.saturating_add(offset);
    let local = chrono::DateTime::from_timestamp(stamp, 0)
        .ok_or_else(|| invalid("invalid load balance day"))?
        .with_timezone(&chrono::Local);
    Ok(
        u8::try_from(local.weekday().num_days_from_monday())
            .unwrap_or_default(),
    )
}
