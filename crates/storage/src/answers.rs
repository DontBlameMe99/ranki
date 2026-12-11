//! Card row, review log, leech and counter writes for a graded answer.

use crate::anki;
use crate::col::next_stamp;
use crate::col::read_stamps;
use crate::col::update_col;
use crate::conn::backend;
use crate::conn::invalid;
use crate::home_deck;
use crate::ids::fresh_revlog_id;
use crate::options;
use crate::options::f32_to_ease;
use crate::queue::restore_queue;
use crate::records::CARD_COLUMNS;
use crate::records::card_from_row;
use crate::records::table_exists;
use crate::scheduling::next_position;
use crate::scheduling::set_next_position;
use crate::tags;
use ranki_model::AppliedReview;
use ranki_model::Card;
use ranki_model::CardQueue;
use ranki_model::CardType;
use ranki_model::DeckPreset;
use ranki_model::EffectiveDeck;
use ranki_model::Id;
use ranki_model::LeechAction;
use ranki_model::ReviewDecision;
use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::Transaction;
use rusqlite::params;
use std::collections::{HashMap, HashSet};

pub type CardRevision = (i64, i32);

pub fn card_revision(
    conn: &Connection,
    card_id: Id,
) -> Result<Option<CardRevision>, StoreError> {
    let mut statement = conn
        .prepare_cached("SELECT mod, usn FROM cards WHERE id = ?1")
        .map_err(backend)?;
    statement
        .query_row([card_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()
        .map_err(backend)
}

/// Whether a deck id names a deck in the collection's active layout.
///
/// Reading the id sets here keeps a card whose deck was deleted since it
/// was loaded from being written back into a deck that no longer exists.
fn deck_exists(conn: &Connection, deck_id: Id) -> Result<bool, StoreError> {
    let version: i64 = conn
        .query_row("SELECT ver FROM col WHERE id = 1", [], |row| row.get(0))
        .map_err(backend)?;
    if version >= 18 && table_exists(conn, "decks")? {
        let mut statement = conn
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM decks WHERE id = ?1)")
            .map_err(backend)?;
        return statement
            .query_row([deck_id], |row| row.get(0))
            .map_err(backend);
    }
    // One JSON probe instead of moving and parsing the whole decks
    // document to test one key. Presence matches either way: a key
    // stored with a null value still reports a type.
    let path = format!("$.\"{deck_id}\"");
    let mut statement = conn
        .prepare_cached(
            "SELECT json_type(decks, ?1) IS NOT NULL FROM col WHERE id = 1",
        )
        .map_err(backend)?;
    statement
        .query_row([path], |row| row.get(0))
        .map_err(backend)
}

fn check_deck_ids(conn: &Connection, card: &Card) -> Result<(), StoreError> {
    if !deck_exists(conn, card.deck_id)? {
        return Err(invalid("unknown deck id"));
    }
    if card.original_deck_id != 0 && !deck_exists(conn, card.original_deck_id)?
    {
        return Err(invalid("unknown deck id"));
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "a card write needs its connection, card, stamp and sync revision"
)]
pub fn write_card_row(
    conn: &Connection,
    card: &Card,
    modified: i64,
    usn: i32,
) -> Result<(), StoreError> {
    check_deck_ids(conn, card)?;
    let mut statement = conn
        .prepare_cached(
            "UPDATE cards SET did = ?1, mod = ?2, usn = ?3, type = ?4, queue = ?5, due = ?6, \
             ivl = ?7, factor = ?8, reps = ?9, lapses = ?10, left = ?11, odue = ?12, odid = \
             ?13, flags = ?14, data = ?15 WHERE id = ?16",
        )
        .map_err(backend)?;
    let updated = statement
        .execute(params![
            card.deck_id,
            modified,
            usn,
            card.card_type.code(),
            card.queue.code(),
            card.due,
            card.interval,
            card.factor,
            card.reps,
            card.lapses,
            card.left,
            card.original_due,
            card.original_deck_id,
            card.flags,
            card.data,
            card.id,
        ])
        .map_err(backend)?;
    if updated == 0 {
        return Err(StoreError::NotFound(format!("card {}", card.id)));
    }
    Ok(())
}

pub fn write_card(
    conn: &Connection,
    card: &Card,
    now_secs: i64,
) -> Result<(), StoreError> {
    let current = card_revision(conn, card.id)?;
    if current != Some((card.modified, card.usn)) {
        return Err(invalid("card changed since it was loaded"));
    }
    let usn = update_col(conn, false)?;
    // Stamp strictly past the loaded revision. Two writes in one second
    // would otherwise share the (mod, usn) pair the check above compares.
    let modified = now_secs.max(card.modified.saturating_add(1));
    write_card_row(conn, card, modified, usn)?;
    Ok(())
}

/// Marks one card suspended (`queue = -1`) without a review log.
pub fn suspend_card(
    conn: &Connection,
    card: &Card,
    now_secs: i64,
) -> Result<(), StoreError> {
    let mut suspended = card.clone();
    suspended.queue = CardQueue::Suspended;
    write_card(conn, &suspended, now_secs)
}

/// Marks one card manually buried (`queue = -3`) without a review log, so it
/// leaves today's queues and comes back after the day rolls over.
pub fn bury_card(
    conn: &Connection,
    card: &Card,
    now_secs: i64,
) -> Result<(), StoreError> {
    let mut buried = card.clone();
    buried.queue = CardQueue::ManuallyBuried;
    write_card(conn, &buried, now_secs)
}

#[expect(
    clippy::too_many_arguments,
    reason = "counter updates need the deck, day and both signed deltas"
)]
/// Adds a signed delta to a deck's today counters, and to each parent deck.
pub fn adjust_deck_counts(
    conn: &Connection,
    decks: &mut [EffectiveDeck],
    deck_id: Id,
    today: u32,
    new_delta: i64,
    review_delta: i64,
    normalized: bool,
) -> Result<(), StoreError> {
    let schema_modified = read_stamps(conn)?.scm;
    let Some(root) = decks.iter().find(|deck| deck.id == deck_id).cloned()
    else {
        return Ok(());
    };
    let mut affected = vec![root.id];
    let mut parent = root.name.rsplit_once("::").map(|entry| entry.0);
    while let Some(name) = parent {
        let Some(id) = decks
            .iter()
            .find(|deck| deck.name == name)
            .map(|deck| deck.id)
        else {
            break;
        };
        affected.push(id);
        parent = decks
            .iter()
            .find(|deck| deck.id == id)
            .and_then(|deck| deck.name.rsplit_once("::"))
            .map(|entry| entry.0);
    }
    for deck in decks.iter_mut() {
        if !affected.contains(&deck.id) {
            continue;
        }
        if deck.common.last_day_studied != today {
            deck.common.new_studied = 0;
            deck.common.review_studied = 0;
            deck.common.learning_studied = 0;
            deck.common.milliseconds_studied = 0;
            deck.common.last_day_studied = today;
            deck.overrides.new_today.today = 0;
            deck.overrides.review_today.today = 0;
        }
        let new_count = i64::from(deck.common.new_studied)
            .saturating_add(new_delta)
            .clamp(0, i64::from(i32::MAX));
        let review_count = i64::from(deck.common.review_studied)
            .saturating_add(review_delta)
            .clamp(0, i64::from(i32::MAX));
        deck.common.new_studied = i32::try_from(new_count).unwrap_or(i32::MAX);
        deck.common.review_studied =
            i32::try_from(review_count).unwrap_or(i32::MAX);
        deck.overrides.new_today.today = u32::try_from(new_count).unwrap_or(0);
        deck.overrides.review_today.today =
            u32::try_from(review_count).unwrap_or(0);
        options::write_deck_with_layout(conn, deck, normalized)?;
    }
    conn.execute("UPDATE col SET scm = ?1 WHERE id = 1", [schema_modified])
        .map_err(backend)?;
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "burial needs the connection, decision, source queue and stamp"
)]
pub fn bury_siblings_after_answer(
    conn: &Connection,
    decks: &[EffectiveDeck],
    presets: &[DeckPreset],
    decision: &ReviewDecision,
    from_queue: CardQueue,
    usn: i32,
) -> Result<(), StoreError> {
    let home = home_deck(decision.card.deck_id, decision.card.original_deck_id);
    let home_preset = decks
        .iter()
        .find(|deck| deck.id == home)
        .map(|deck| deck.preset_id);
    let Some(preset_id) = home_preset else {
        return Ok(());
    };
    let Some(preset) = presets.iter().find(|preset| preset.id == preset_id)
    else {
        return Ok(());
    };
    let order = match from_queue {
        CardQueue::Learning | CardQueue::Preview => 0,
        CardQueue::DayLearning => 1,
        CardQueue::Review => 2,
        CardQueue::New => 3,
        CardQueue::Suspended
        | CardQueue::Buried
        | CardQueue::ManuallyBuried => {
            return Ok(());
        }
    };
    let mut queues = Vec::new();
    if preset.bury_new {
        queues.push((0_i64, 0_i64));
    }
    if preset.bury_reviews && order <= 2 {
        queues.push((2, 2));
    }
    if preset.bury_interday_learning && order <= 1 {
        queues.push((1, 3));
        queues.push((3, 3));
    }
    for (card_type, queue) in queues {
        conn.execute(
            "UPDATE cards SET queue = -2, mod = ?5, usn = ?6 WHERE nid = ?1 AND id != ?2 AND type = ?3 AND queue = ?4",
            params![
                decision.card.note_id,
                decision.card.id,
                card_type,
                queue,
                decision.card.modified,
                usn
            ],
            )
        .map_err(backend)?;
    }
    Ok(())
}

/// Buries cards for the rest of the day, Anki's manual bury.
///
/// Cards that are not in a live queue keep their row untouched: a suspended
/// card stays suspended and an already buried card keeps its row. So the count
/// is the number of cards the caller parked and the collection stamp is only
/// bumped for a card that changed. Anki draws the same line with `queue >= 0`,
/// so a bury never stands in for an unsuspend.
///
/// # Errors
/// Returns [`StoreError`] if the cards cannot be read or written.
pub fn bury_cards(conn: &Connection, ids: &[Id]) -> Result<usize, StoreError> {
    let modified = anki::now_secs()?;
    let mut usn = None;
    let mut buried: usize = 0;
    for id in ids {
        let stored: Option<i64> = conn
            .query_row("SELECT queue FROM cards WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(backend)?;
        let Some(stored_queue) = stored else {
            continue;
        };
        if !CardQueue::from_code(stored_queue).is_due() {
            continue;
        }
        let stamp = if let Some(value) = usn {
            value
        } else {
            let value = update_col(conn, false)?;
            usn = Some(value);
            value
        };
        buried = buried.saturating_add(
            conn.execute(
                "UPDATE cards SET queue = ?2, mod = ?3, usn = ?4 WHERE id = ?1",
                params![id, CardQueue::ManuallyBuried.code(), modified, stamp],
            )
            .map_err(backend)?,
        );
    }
    Ok(buried)
}

/// Restores buried cards to the queue their type and due date imply.
///
/// The mapping is Anki's day-rollover restore, the same one the queue module
/// applies when the day changes. A card that is not buried is left alone, and
/// the collection stamp is only bumped for a card that changed.
///
/// # Errors
/// Returns [`StoreError`] if the cards cannot be read or written.
pub fn unbury_cards(
    conn: &Connection,
    ids: &[Id],
) -> Result<usize, StoreError> {
    let modified = anki::now_secs()?;
    let mut usn = None;
    let mut restored: usize = 0;
    for id in ids {
        let stored: Option<(i64, i64, i64)> = conn
            .query_row(
                "SELECT queue, type, due FROM cards WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(backend)?;
        let Some((stored_queue, card_type, due)) = stored else {
            continue;
        };
        if !matches!(
            CardQueue::from_code(stored_queue),
            CardQueue::Buried | CardQueue::ManuallyBuried
        ) {
            continue;
        }
        let stamp = if let Some(value) = usn {
            value
        } else {
            let value = update_col(conn, false)?;
            usn = Some(value);
            value
        };
        restored = restored.saturating_add(
            conn.execute(
                "UPDATE cards SET queue = ?2, mod = ?3, usn = ?4 WHERE id = ?1",
                params![
                    id,
                    restore_queue(CardType::from_code(card_type), due),
                    modified,
                    stamp
                ],
            )
            .map_err(backend)?,
        );
    }
    Ok(restored)
}

/// The default ease a card with none starts from, as the stock presets set it.
const DEFAULT_FACTOR: u32 = 2500;

fn initial_ease(eases: &HashMap<Id, u32>, deck_id: Id) -> u32 {
    eases.get(&deck_id).copied().unwrap_or(DEFAULT_FACTOR)
}

/// The card data a forgotten card keeps: scheduling keys Anki resets are
/// removed and the new position is recorded, while keys the scheduler does
/// not own (imported custom data) survive. Data that does not parse starts fresh.
fn forgotten_data(data: &str, position: i64) -> String {
    let parsed = serde_json::from_str::<serde_json::Value>(data)
        .ok()
        .and_then(|value| value.as_object().cloned());
    let Some(mut object) = parsed else {
        return format!("{{\"pos\":{position}}}");
    };
    for key in ["s", "d", "decay", "dr", "lrt"] {
        let _ = object.remove(key);
    }
    let _ = object.insert("pos".to_owned(), serde_json::json!(position));
    serde_json::Value::Object(object).to_string()
}

/// The preset initial ease of each card's home deck, read from the same
/// connection the caller writes through, so the snapshot cannot drift
/// between the preset read and the card reload.
fn preset_eases(
    conn: &Connection,
    cards: &[Card],
) -> Result<HashMap<Id, u32>, StoreError> {
    let decks = options::effective_decks(conn)?;
    let presets = options::presets(conn)?;
    let mut eases = HashMap::new();
    for card in cards {
        let home = home_deck(card.deck_id, card.original_deck_id);
        if eases.contains_key(&home) {
            continue;
        }
        let ease = decks
            .iter()
            .find(|deck| deck.id == home)
            .and_then(|deck| {
                presets.iter().find(|preset| preset.id == deck.preset_id)
            })
            .map_or(DEFAULT_FACTOR, |preset| {
                u32::from(f32_to_ease(preset.initial_ease))
            });
        let _ = eases.insert(home, ease);
    }
    Ok(eases)
}

/// The revision stamp one manual write advances a card to, so a writer
/// holding the previous revision is rejected instead of overwriting.
fn advanced_stamp(now: i64, card: &Card) -> i64 {
    now.max(card.modified.saturating_add(1))
}

fn load_stored_card(
    conn: &Connection,
    id: Id,
) -> Result<Option<Card>, StoreError> {
    let sql = format!("SELECT {CARD_COLUMNS} FROM cards WHERE id = ?1");
    conn.query_row(&sql, [id], card_from_row)
        .optional()
        .map_err(backend)
}

fn dedup_ids(ids: &[Id]) -> Vec<Id> {
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for id in ids {
        if seen.insert(*id) {
            unique.push(*id);
        }
    }
    unique
}

const fn restore_home_deck(card: &mut Card) {
    if card.original_deck_id != 0 {
        card.deck_id = card.original_deck_id;
        card.original_due = 0;
        card.original_deck_id = 0;
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a manual revlog row needs its card and both intervals"
)]
fn insert_manual_revlog(
    conn: &Connection,
    card_id: Id,
    usn: i32,
    interval: i32,
    last_interval: i32,
    factor: u32,
    kind: ranki_model::RevLogKind,
) -> Result<(), StoreError> {
    let log_id = fresh_revlog_id(conn, anki::now_ms()?)?;
    conn.execute(
        "INSERT INTO revlog (id, cid, usn, ease, ivl, lastIvl, factor, time, type) VALUES \
         (?1, ?2, ?3, 0, ?4, ?5, ?6, 0, ?7)",
        params![
            log_id,
            card_id,
            usn,
            interval,
            last_interval,
            factor,
            kind.code()
        ],
    )
    .map_err(backend)?;
    Ok(())
}

/// Returns cards to the new queue at fresh positions, writing a manual
/// revlog row for each. Runs inside the caller's transaction scope through
/// `conn`, which may be that transaction.
pub fn forget_cards(
    transaction: &Transaction<'_>,
    ids: &[Id],
    reset_counts: bool,
) -> Result<usize, StoreError> {
    let conn = transaction as &Connection;
    let unique = dedup_ids(ids);
    let mut cards = Vec::new();
    for id in &unique {
        if let Some(card) = load_stored_card(conn, *id)? {
            cards.push(card);
        }
    }
    if cards.is_empty() {
        return Ok(0);
    }
    let modified = anki::now_secs()?;
    let usn = update_col(conn, false)?;
    let mut position = next_position(conn)?;
    for card in &mut cards {
        let last_interval = card.interval;
        restore_home_deck(card);
        card.card_type = CardType::New;
        card.queue = CardQueue::New;
        card.due = position;
        card.data = forgotten_data(&card.data, position);
        position = position.saturating_add(1);
        card.interval = 0;
        card.factor = 0;
        card.left = 0;
        if reset_counts {
            card.reps = 0;
            card.lapses = 0;
        }
        write_card_row(conn, card, advanced_stamp(modified, card), usn)?;
        insert_manual_revlog(
            conn,
            card.id,
            usn,
            0,
            last_interval,
            0,
            ranki_model::RevLogKind::Manual,
        )?;
    }
    set_next_position(transaction, position)?;
    Ok(cards.len())
}

/// Reschedules cards to an interval in days, writing a rescheduled revlog
/// row for each. `due_day` is the Anki day number the cards come due on.
#[expect(
    clippy::too_many_arguments,
    reason = "a reschedule needs its connection, cards, interval, and due day"
)]
pub fn reschedule_cards(
    transaction: &Transaction<'_>,
    ids: &[Id],
    interval_days: i32,
    due_day: i64,
) -> Result<usize, StoreError> {
    let conn = transaction as &Connection;
    if interval_days < 1 {
        return Err(invalid("reschedule interval must be at least 1 day"));
    }
    let unique = dedup_ids(ids);
    let mut cards = Vec::new();
    for id in &unique {
        if let Some(card) = load_stored_card(conn, *id)? {
            cards.push(card);
        }
    }
    if cards.is_empty() {
        return Ok(0);
    }
    let modified = anki::now_secs()?;
    let eases = preset_eases(conn, &cards)?;
    let usn = update_col(conn, false)?;
    for card in &mut cards {
        let last_interval = card.interval;
        restore_home_deck(card);
        card.card_type = CardType::Review;
        card.queue = CardQueue::Review;
        card.left = 0;
        if card.factor == 0 {
            card.factor = initial_ease(&eases, card.deck_id);
        }
        card.interval = interval_days;
        card.due = due_day;
        write_card_row(conn, card, advanced_stamp(modified, card), usn)?;
        insert_manual_revlog(
            conn,
            card.id,
            usn,
            interval_days,
            last_interval,
            card.factor,
            ranki_model::RevLogKind::Rescheduled,
        )?;
    }
    Ok(cards.len())
}

/// Turns cards into review cards due on `due_day`, writing a manual revlog
/// row for each. Cards that were already review cards keep their interval.
#[expect(
    clippy::too_many_arguments,
    reason = "a due date write needs its connection, cards, due day, and today"
)]
pub fn set_due_cards(
    transaction: &Transaction<'_>,
    ids: &[Id],
    due_day: i64,
    today: i64,
) -> Result<usize, StoreError> {
    let conn = transaction as &Connection;
    let unique = dedup_ids(ids);
    let mut cards = Vec::new();
    for id in &unique {
        if let Some(card) = load_stored_card(conn, *id)? {
            cards.push(card);
        }
    }
    if cards.is_empty() {
        return Ok(0);
    }
    let modified = anki::now_secs()?;
    let eases = preset_eases(conn, &cards)?;
    let usn = update_col(conn, false)?;
    for card in &mut cards {
        let last_interval = card.interval;
        let was_review =
            matches!(card.card_type, CardType::Review | CardType::Relearning);
        restore_home_deck(card);
        card.card_type = CardType::Review;
        card.queue = CardQueue::Review;
        card.left = 0;
        if !(was_review && card.interval > 0) {
            let days = due_day.saturating_sub(today).max(1);
            card.interval = i32::try_from(days).unwrap_or(i32::MAX);
        }
        if card.factor == 0 {
            card.factor = initial_ease(&eases, card.deck_id);
        }
        card.due = due_day;
        write_card_row(conn, card, advanced_stamp(modified, card), usn)?;
        insert_manual_revlog(
            conn,
            card.id,
            usn,
            card.interval,
            last_interval,
            card.factor,
            ranki_model::RevLogKind::Manual,
        )?;
    }
    Ok(cards.len())
}

#[expect(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "a review write needs the transaction, stamp, decision, day and note effects"
)]
/// Writes one scheduled card and its review log entry inside `transaction`.
pub fn write_review(
    transaction: &Transaction<'_>,
    usn: i32,
    decision: &ReviewDecision,
    today: u32,
    leech_enabled: bool,
    decks: &mut [EffectiveDeck],
    presets: &[DeckPreset],
    normalized: bool,
) -> Result<AppliedReview, StoreError> {
    let card = &decision.card;
    let previous: Option<(i64, i64, i64)> = {
        let mut statement = transaction
            .prepare_cached("SELECT queue, did, odid FROM cards WHERE id = ?1")
            .map_err(backend)?;
        statement
            .query_row([card.id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()
            .map_err(backend)?
    };
    let (from_queue, home) = previous.map_or(
        (CardQueue::New, card.deck_id),
        |(queue, did, odid)| {
            (CardQueue::from_code(queue), home_deck(did, odid))
        },
    );
    write_card_row(transaction, card, card.modified, usn)?;
    let log = &decision.revlog;
    let log_id = fresh_revlog_id(transaction, log.id)?;
    let mut statement = transaction
        .prepare_cached(
            "INSERT INTO revlog (id, cid, usn, ease, ivl, lastIvl, factor, time, type) VALUES \
             (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )
        .map_err(backend)?;
    statement
        .execute(params![
            log_id,
            card.id,
            usn,
            log.ease,
            log.interval,
            log.last_interval,
            log.factor,
            log.time_ms,
            log.kind.code(),
        ])
        .map_err(backend)?;
    let (new_delta, review_delta) = match from_queue {
        CardQueue::New => (1_i64, 0_i64),
        CardQueue::Review | CardQueue::DayLearning => (0, 1),
        CardQueue::Learning
        | CardQueue::Suspended
        | CardQueue::Buried
        | CardQueue::ManuallyBuried
        | CardQueue::Preview => (0, 0),
    };
    adjust_deck_counts(
        transaction,
        decks,
        home,
        today,
        new_delta,
        review_delta,
        normalized,
    )?;
    bury_siblings_after_answer(
        transaction,
        decks,
        presets,
        decision,
        from_queue,
        usn,
    )?;
    let leech_tag_added = mark_leech(
        transaction,
        decks,
        presets,
        decision,
        from_queue,
        home,
        usn,
        leech_enabled,
    )?;
    Ok(AppliedReview {
        log_id,
        leech_tag_added,
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "leech marking needs the review and deck context"
)]
pub fn mark_leech(
    conn: &Connection,
    decks: &[EffectiveDeck],
    presets: &[DeckPreset],
    decision: &ReviewDecision,
    from_queue: CardQueue,
    home: Id,
    usn: i32,
    leech_enabled: bool,
) -> Result<bool, StoreError> {
    if !leech_enabled
        || decision.revlog.ease != 1
        || from_queue != CardQueue::Review
    {
        return Ok(false);
    }
    let home_preset_id = decks
        .iter()
        .find(|deck| deck.id == home)
        .map(|deck| deck.preset_id);
    let Some(preset_id) = home_preset_id else {
        return Ok(false);
    };
    let Some(preset) = presets.iter().find(|preset| preset.id == preset_id)
    else {
        return Ok(false);
    };
    let threshold = preset.leech_threshold;
    if threshold == 0 {
        return Ok(false);
    }
    let half = threshold.div_ceil(2).max(1);
    let lapses = decision.card.lapses;
    let extra = lapses.saturating_sub(threshold);
    if lapses < threshold || !extra.is_multiple_of(half) {
        return Ok(false);
    }
    let stored: Option<(String, i64)> = conn
        .query_row(
            "SELECT tags, mod FROM notes WHERE id = ?1",
            [decision.card.note_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(backend)?;
    let mut tags = stored
        .as_ref()
        .map_or_else(Vec::new, |(tags, _)| anki::decode_tags(tags));
    let stored_modified = stored.map_or(0, |(_, modified)| modified);
    let added = if tags.iter().any(|tag| tag.eq_ignore_ascii_case("leech")) {
        false
    } else {
        tags.push(String::from("leech"));
        true
    };
    if added {
        let canonified = tags::canonify(&tags, conn, usn)?;
        conn.execute(
            "UPDATE notes SET tags = ?1, mod = ?2, usn = ?3 WHERE id = ?4",
            params![
                anki::encode_tags(&canonified),
                next_stamp(stored_modified, anki::now_ms()?),
                usn,
                decision.card.note_id
            ],
        )
        .map_err(backend)?;
    }
    if preset.leech_action == LeechAction::Suspend {
        conn.execute(
            "UPDATE cards SET queue = -1, usn = -1 WHERE id = ?1",
            [decision.card.id],
        )
        .map_err(backend)?;
    }
    Ok(added)
}
