//! Anki's due-queue model: limits, gather order, mixing and sibling burying.

mod config;
mod gather;
mod order;
mod position;

pub use config::*;
pub use gather::*;
pub use position::*;

#[cfg(test)]
mod tests {
    #![expect(
        unsafe_code,
        reason = "SQLite's progress callback is not exposed without a feature flag"
    )]
    use super::gather::DeckLookup;
    use super::gather::Limits;
    use super::gather::gather_due_cards;
    use super::order::intersperse;
    use super::random_position;
    use crate::Collection;
    use ranki_model::Card;
    use ranki_model::Store as _;
    use rusqlite::Connection;
    use rusqlite::ffi;
    use rusqlite::params;
    use std::ffi::c_int;
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;
    use std::time::SystemTime;
    use std::time::UNIX_EPOCH;

    #[test]
    fn random_positions_match_anki() {
        assert_eq!(random_position(5), 180);
        assert_eq!(random_position(500), 13);
        assert_eq!(random_position(5001), 3731);
    }

    #[test]
    fn mixer_spreads_cards_from_both_queues() {
        let card = |id| Card {
            id,
            note_id: id,
            deck_id: 1,
            ordinal: 0,
            modified: 0,
            usn: 0,
            card_type: ranki_model::CardType::New,
            queue: ranki_model::CardQueue::New,
            due: 0,
            interval: 0,
            factor: 0,
            reps: 0,
            lapses: 0,
            left: 0,
            original_due: 0,
            original_deck_id: 0,
            flags: 0,
            data: String::new(),
        };
        let one: Vec<_> = (0..3).map(card).collect();
        let two: Vec<_> = (10..13).map(card).collect();
        let ids: Vec<_> =
            intersperse(one, two).iter().map(|card| card.id).collect();
        assert_eq!(ids, [0, 10, 1, 11, 2, 12]);
    }

    #[test]
    fn intraday_siblings_past_fetched_rows_still_bury_new_cards() {
        use super::{DeckLookup, Gather, Limits};
        use std::collections::HashMap;

        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let store = Collection::create(&path).expect("create");
        let mut preset = store.presets().expect("presets").remove(0);
        preset.bury_new = true;
        store.write_preset(&preset).expect("bury new");
        let now = test_now();
        {
            let conn = Connection::open(&path).expect("write connection");
            for index in 0..5 {
                conn.execute(
                    INSERT_CARD_SQL,
                    params![100 + index, 100 + index, 1, 1, 1, now - 5 + index],
                )
                .expect("fill intraday queue");
            }
            conn.execute(INSERT_CARD_SQL, params![200, 999, 1, 1, 1, now + 10])
                .expect("late intraday sibling");
            conn.execute(INSERT_CARD_SQL, params![201, 999, 1, 0, 0, 0])
                .expect("new sibling");
        }
        let (decks, presets) = store.queue_options().expect("queue options");
        let lookup = DeckLookup::new(&decks, &presets);
        let limits = Limits::build(&lookup, &[1], 0, false);
        let mut gather = Gather {
            conn: &store.conn,
            filter: String::from("1 = 1"),
            params: Vec::new(),
            limits,
            bury_rules: lookup.bury_rules,
            seen_notes: HashMap::new(),
            intraday: Vec::new(),
            day_learning: Vec::new(),
            review: Vec::new(),
            new: Vec::new(),
            deck_order: vec![1],
            root: None,
        };
        gather
            .gather_intraday(now.saturating_add(1_200), 2)
            .expect("intraday");
        assert_eq!(gather.intraday.len(), 2, "only two full rows fetched");
        gather.gather_new(0, 0, 0).expect("new");
        assert!(
            gather.new.is_empty(),
            "the unseen intraday sibling still buries its new card"
        );
    }

    #[test]
    fn many_nested_decks_gather_the_late_deck() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).expect("create");
        store.create_deck("Root").expect("root deck");
        let mut last = 0;
        for index in 0..1_000 {
            last = store
                .create_deck(&format!("Root::Deck {index:04}"))
                .expect("child deck")
                .id;
        }
        {
            let conn = Connection::open(&path).expect("write connection");
            insert_queue_card(&conn, 500, 500, last, 2, 0);
        }
        let now = test_now();
        let ids: Vec<_> = store
            .due_cards(None, 20, now)
            .expect("due")
            .into_iter()
            .map(|card| card.id)
            .collect();
        assert_eq!(ids, [500]);
    }
    #[test]
    fn missing_presets_keep_default_daily_limits() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let store = Collection::create(&path).expect("create");
        let (mut decks, presets) =
            store.queue_options().expect("queue options");
        if let Some(deck) = decks.first_mut() {
            deck.preset_id = 999;
        }
        let lookup = DeckLookup::new(&decks, &presets);
        let limits = Limits::build(&lookup, &[1], 0, false);

        assert!(
            limits
                .remaining
                .get(&1)
                .is_some_and(|entry| { entry.new > 0 && entry.review > 0 })
        );
    }

    const EXHAUSTED_STEP_LIMIT: usize = 20_000;

    const INSERT_CARD_SQL: &str = "INSERT INTO cards \
         (id, nid, did, ord, mod, usn, type, queue, due, ivl, factor, reps, lapses, left, \
         odue, odid, flags, data) VALUES (?1, ?2, ?3, 0, 0, 0, ?4, ?5, ?6, 1, 2500, 0, 0, 0, 0, \
         0, 0, '')";

    fn test_now() -> i64 {
        let elapsed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_secs();
        i64::try_from(elapsed).expect("timestamp")
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the fixture inserts one complete card row"
    )]
    fn insert_queue_card(
        conn: &Connection,
        id: i64,
        note_id: i64,
        deck_id: i64,
        queue: i64,
        due: i64,
    ) {
        let card_type = if queue == 2 { 2 } else { 0 };
        conn.execute(
            INSERT_CARD_SQL,
            params![id, note_id, deck_id, card_type, queue, due],
        )
        .expect("insert card");
    }

    unsafe extern "C" fn count_step(context: *mut c_void) -> c_int {
        // SAFETY: `context` points at the `AtomicUsize` kept alive by the caller.
        let steps = unsafe { &*context.cast::<AtomicUsize>() };
        let _ = steps.fetch_add(1, Ordering::Relaxed);
        0
    }

    fn gather_all_decks(
        store: &mut Collection,
        now: i64,
    ) -> (Vec<Card>, usize) {
        let (decks, presets) = store.queue_options().expect("queue options");
        let timing = store.timing(now).expect("timing");
        let real_today = timing.days_elapsed;
        let steps = Arc::new(AtomicUsize::new(0));
        // SAFETY: `handle` belongs to the live connection and is used only here.
        let handle = unsafe { store.conn.handle() };
        let context = Arc::as_ptr(&steps).cast_mut().cast::<c_void>();
        // SAFETY: `count_step` reads `context` only while `steps` is alive, and the
        // handler is cleared before this function returns.
        unsafe {
            ffi::sqlite3_progress_handler(handle, 1, Some(count_step), context);
        }
        let result = gather_due_cards(
            &store.conn,
            None,
            20,
            now,
            timing,
            real_today,
            &decks,
            &presets,
        );
        // SAFETY: the connection handle is still live and owned by `store`.
        unsafe {
            ffi::sqlite3_progress_handler(handle, 1, None, null_mut());
        }
        (result.expect("gather"), steps.load(Ordering::Relaxed))
    }

    #[test]
    fn new_gather_stops_when_every_deck_limit_is_spent() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).expect("create");
        let first = store.create_deck("First").expect("first deck");
        let second = store.create_deck("Second").expect("second deck");
        let mut preset = store.presets().expect("presets").remove(0);
        preset.new_per_day = 2;
        store.write_preset(&preset).expect("write preset");
        {
            let conn = Connection::open(&path).expect("write connection");
            for id in 10..2_010 {
                insert_queue_card(&conn, id, id, first.id, 0, id);
            }
            for id in 10_000..12_000 {
                insert_queue_card(&conn, id, id, second.id, 0, id);
            }
        }

        let now = test_now();
        let (cards, steps) = gather_all_decks(&mut store, now);
        let ids: Vec<_> = cards.iter().map(|card| card.id).collect();
        assert_eq!(ids, [10, 11, 10_000, 10_001]);
        assert!(steps < EXHAUSTED_STEP_LIMIT, "gather used {steps} VM steps");
    }

    #[test]
    fn review_gather_keeps_each_deck_budget_when_exhausted() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).expect("create");
        let first = store.create_deck("First").expect("first deck");
        let second = store.create_deck("Second").expect("second deck");
        let third = store.create_deck("Third").expect("third deck");
        let mut preset = store.presets().expect("presets").remove(0);
        preset.reviews_per_day = 2;
        store.write_preset(&preset).expect("write preset");
        {
            let conn = Connection::open(&path).expect("write connection");
            for (index, deck) in
                [first.id, second.id, third.id].into_iter().enumerate()
            {
                let offset = i64::try_from(index).expect("offset");
                for id in 1_000..2_000 {
                    insert_queue_card(
                        &conn,
                        (offset + 1) * 10_000 + id,
                        id + offset * 1_000,
                        deck,
                        2,
                        0,
                    );
                }
            }
        }

        let now = test_now();
        let (cards, _steps) = gather_all_decks(&mut store, now);
        assert_eq!(cards.len(), 6);
        for deck in [first.id, second.id, third.id] {
            assert_eq!(
                cards.iter().filter(|card| card.deck_id == deck).count(),
                2,
                "each deck keeps its review budget"
            );
        }
    }
}
