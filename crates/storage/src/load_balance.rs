//! Anki's load balancer: the review load it spreads cards across.

use chrono::Datelike as _;
use ranki_model::EffectiveDeck;
use ranki_model::Id;
use ranki_model::LoadBalance;
use ranki_model::LoadBalanceDay;
use ranki_model::StoreError;
use ranki_model::Timing;
use rusqlite::Connection;
use rusqlite::params;

use crate::Collection;
use crate::conn::backend;
use crate::conn::invalid;

/// Days Anki reads ahead: its 90-day balancing range plus ten percent, so
/// siblings just past a window still count.
const WINDOW_DAYS: u32 = 99;

impl Collection {
    /// Reads the review load a card's preset is balanced across.
    ///
    /// Returns `None` when the deck or its preset is missing.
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
        if !self.load_balancer_enabled()? {
            return Ok(None);
        }
        let (decks, presets) = self.queue_options()?;
        let Some(deck) = decks.iter().find(|deck| deck.id == deck_id) else {
            return Ok(None);
        };
        let Some(preset) =
            presets.iter().find(|preset| preset.id == deck.preset_id)
        else {
            return Ok(None);
        };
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
