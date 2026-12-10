use ranki_model::{Card, CardQueue, CardType, Rating, RevLogKind, Timing};

use super::{
    ANKI_DEFAULT_PARAMS, DEFAULT_DECAY, FsrsParams, FsrsPreset, FsrsScheduler,
};

use crate::fsrs::RATINGS;
use crate::fsrs::{
    interval_days_for_stability, raw_interval_days_for_stability,
};
use crate::shared::INITIAL_CARD_FACTOR;

const NOW: i64 = 1_700_000_000;

const COLLECTION_START: i64 = 1_685_412_000;
fn base_card() -> Card {
    Card {
        id: 7,
        note_id: 3,
        deck_id: 1,
        ordinal: 0,
        modified: NOW,
        usn: -1,
        card_type: CardType::Review,
        queue: CardQueue::Review,
        due: 0,
        interval: 10,
        factor: 2_500,
        reps: 5,
        lapses: 0,
        left: 0,
        original_due: 0,
        original_deck_id: 0,
        flags: 0,
        data: String::new(),
    }
}

fn fsrs_card() -> Card {
    Card {
        data: String::from(r#"{"s":10.0,"d":5.0}"#),
        ..base_card()
    }
}

fn reviewed_fsrs_card() -> Card {
    Card {
        data: String::from(r#"{"s":10.0,"d":5.0,"lrt":1698272000}"#),
        ..base_card()
    }
}

fn fsrs_preset(fuzz: bool, retention: f32) -> FsrsPreset {
    FsrsPreset {
        desired_retention: retention,
        maximum_interval: 36_500,
        learning_steps_seconds: vec![60, 600],
        relearning_steps_seconds: vec![600],
        enable_fuzzing: fuzz,
        max_taken_secs: 60,
        initial_ease: INITIAL_CARD_FACTOR,
    }
}

fn new_card() -> Card {
    Card {
        card_type: CardType::New,
        queue: CardQueue::New,
        due: 0,
        interval: 0,
        left: 0,
        reps: 0,
        ..base_card()
    }
}

fn stored_stability(data: &str) -> f64 {
    serde_json::from_str::<serde_json::Value>(data)
        .ok()
        .and_then(|value| value.get("s").and_then(serde_json::Value::as_f64))
        .unwrap_or(0.0)
}

#[test]
fn fsrs_lapse_enters_relearning() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let decision = scheduler.schedule(
        &reviewed_fsrs_card(),
        Rating::Again,
        NOW,
        COLLECTION_START,
    );
    assert_eq!(decision.card.card_type, CardType::Relearning);
    assert_eq!(decision.card.queue, CardQueue::Learning);
    assert_eq!(decision.card.lapses, 1);
    assert_eq!(decision.revlog.kind, RevLogKind::Review);
}

#[test]
fn interval_matches_anki_fsrs5_reference_vectors() {
    for (retention, expected_raw, expected_days) in
        [(0.9, 10.0, 10), (0.8, 23.9803, 24), (0.95, 4.6056, 5)]
    {
        let raw =
            raw_interval_days_for_stability(10.0, retention, DEFAULT_DECAY);
        assert!((f64::from(raw) - expected_raw).abs() < 0.001);
        assert_eq!(
            interval_days_for_stability(10.0, retention, DEFAULT_DECAY, 36_500),
            expected_days
        );
    }
}

#[test]
fn interval_matches_anki_fsrs6_reference_vectors() {
    let decay = ANKI_DEFAULT_PARAMS[20];
    assert!(
        (raw_interval_days_for_stability(10.0, 0.9, decay) - 10.0).abs()
            < 0.001
    );
    assert!(
        (raw_interval_days_for_stability(10.0, 0.95, decay) - 4.0256).abs()
            < 0.001
    );
    assert_eq!(interval_days_for_stability(10.0, 0.95, decay, 36_500), 4);
}

#[test]
fn interval_matches_fsrs_rs_test_next_interval() {
    let decay = ANKI_DEFAULT_PARAMS[20];
    assert_eq!(interval_days_for_stability(1.0, 0.8, decay, 36_500), 3);
    assert_eq!(interval_days_for_stability(1.0, 0.9, decay, 36_500), 1);
}

#[test]
fn new_card_good_uses_the_next_learning_step() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let first =
        scheduler.schedule(&new_card(), Rating::Good, NOW, COLLECTION_START);
    assert_eq!(first.card.card_type, CardType::Learning);
    assert_eq!(
        first.card.due,
        NOW.saturating_add(600),
        "good on a new card must use the second Anki step (10m)"
    );
    assert_eq!(first.revlog.interval, -600);
    assert_eq!(first.revlog.last_interval, 0);

    let second = scheduler.schedule(
        &first.card,
        Rating::Good,
        NOW.saturating_add(600),
        COLLECTION_START,
    );
    assert_eq!(second.card.card_type, CardType::Review);
    assert_eq!(second.revlog.last_interval, -600);
}

fn expected_persisted_data(
    sorted: &'static str,
    inserted: &'static str,
) -> &'static str {
    let mut object = serde_json::Map::new();
    let _ = object.insert(String::from("b"), serde_json::Value::Null);
    let _ = object.insert(String::from("a"), serde_json::Value::Null);
    if serde_json::to_string(&object)
        .unwrap_or_default()
        .starts_with("{\"b\"")
    {
        inserted
    } else {
        sorted
    }
}

#[test]
fn schedule_keeps_persisted_card_data_bytes() {
    let strict = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let fuzzed = FsrsScheduler::new(fsrs_preset(true, 0.9));
    let cases = [
        (
            &strict,
            fsrs_card(),
            Rating::Good,
            expected_persisted_data(
                r#"{"d":4.99,"decay":0.154,"dr":0.9,"lrt":1700000000,"s":10.0}"#,
                r#"{"s":10.0,"d":4.99,"dr":0.9,"decay":0.154,"lrt":1700000000}"#,
            ),
        ),
        (
            &fuzzed,
            Card {
                data: String::from(r#"{"z":1,"s":10.0,"d":5.0,"custom":"x"}"#),
                ..base_card()
            },
            Rating::Easy,
            expected_persisted_data(
                r#"{"custom":"x","d":3.314,"decay":0.154,"dr":0.9,"lrt":1700000000,"s":15.5343,"z":1}"#,
                r#"{"z":1,"s":15.5343,"d":3.314,"custom":"x","dr":0.9,"decay":0.154,"lrt":1700000000}"#,
            ),
        ),
        (
            &strict,
            Card {
                data: String::from("not json"),
                ..base_card()
            },
            Rating::Again,
            expected_persisted_data(
                r#"{"_rankiRaw":"not json","d":6.413,"decay":0.154,"dr":0.9,"lrt":1700000000,"s":0.212}"#,
                r#"{"_rankiRaw":"not json","s":0.212,"d":6.413,"dr":0.9,"decay":0.154,"lrt":1700000000}"#,
            ),
        ),
        (
            &strict,
            Card {
                data: String::from(r#"{"s":10.0,"d":5.0,"lrt":1690000000}"#),
                ..base_card()
            },
            Rating::Good,
            expected_persisted_data(
                r#"{"d":4.99,"decay":0.154,"dr":0.9,"lrt":1700000000,"s":87.3073}"#,
                r#"{"s":87.3073,"d":4.99,"lrt":1700000000,"dr":0.9,"decay":0.154}"#,
            ),
        ),
        (
            &strict,
            new_card(),
            Rating::Easy,
            expected_persisted_data(
                r#"{"d":1.0,"decay":0.154,"dr":0.9,"lrt":1700000000,"pos":0,"s":8.2956}"#,
                r#"{"pos":0,"s":8.2956,"d":1.0,"dr":0.9,"decay":0.154,"lrt":1700000000}"#,
            ),
        ),
        (
            &strict,
            Card {
                data: String::from(r#"{"s":10.0,"d":5.0,"lrt":"x"}"#),
                ..base_card()
            },
            Rating::Hard,
            expected_persisted_data(
                r#"{"d":6.666,"decay":0.154,"dr":0.9,"lrt":1700000000,"s":10.0}"#,
                r#"{"s":10.0,"d":6.666,"lrt":1700000000,"dr":0.9,"decay":0.154}"#,
            ),
        ),
    ];
    for (scheduler, card, rating, expected) in cases {
        let decision = scheduler.schedule(&card, rating, NOW, COLLECTION_START);
        assert_eq!(decision.card.data, expected);
    }
}

#[test]
fn non_object_card_data_survives_a_grade() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    for (raw, kept) in [
        ("not json", serde_json::json!("not json")),
        (r#"["future",1]"#, serde_json::json!(["future", 1])),
        (r#""future""#, serde_json::json!("future")),
    ] {
        let card = Card {
            data: raw.to_owned(),
            ..base_card()
        };
        let decision =
            scheduler.schedule(&card, Rating::Good, NOW, COLLECTION_START);
        let stored: serde_json::Value =
            serde_json::from_str(&decision.card.data)
                .expect("stored data is JSON");
        assert_eq!(stored["_rankiRaw"], kept, "raw payload for {raw}");
        assert!(stored.get("s").is_some_and(serde_json::Value::is_number));
        // A second grade keeps the wrapped payload rather than wrapping again.
        let again = scheduler.schedule(
            &decision.card,
            Rating::Good,
            NOW,
            COLLECTION_START,
        );
        let restored: serde_json::Value =
            serde_json::from_str(&again.card.data)
                .expect("stored data is JSON");
        assert_eq!(
            restored["_rankiRaw"], kept,
            "payload after second grade for {raw}"
        );
    }
}

#[test]
fn timing_matches_anki_vectors() {
    use chrono::TimeZone as _;

    let v1 = ranki_model::Timing::v1(1_584_491_078, 1_575_226_800);
    assert_eq!(v1.days_elapsed, 107);
    assert_eq!(v1.next_day_at, 1_584_558_000);
    assert_eq!(v1.secs_until_rollover(), 66_922);

    let mdt = chrono::FixedOffset::west_opt(6 * 3_600).unwrap();
    let mst = chrono::FixedOffset::west_opt(7 * 3_600).unwrap();
    let created = mdt
        .with_ymd_and_hms(2018, 8, 6, 0, 0, 0)
        .single()
        .unwrap()
        .timestamp();
    let now = mst
        .with_ymd_and_hms(2019, 12, 26, 20, 0, 0)
        .single()
        .unwrap()
        .timestamp();
    let dst = ranki_model::Timing::new(now, created, Some(360), 420, Some(4));
    assert_eq!(dst.days_elapsed, 507);
    let same_offset =
        ranki_model::Timing::new(now, created, Some(360), 360, Some(4));
    assert_eq!(same_offset.days_elapsed, 507);

    let utc = chrono::FixedOffset::east_opt(0).unwrap();
    let created = utc
        .with_ymd_and_hms(2019, 1, 1, 2, 0, 0)
        .single()
        .unwrap()
        .timestamp();
    let morning = utc
        .with_ymd_and_hms(2019, 1, 3, 2, 0, 0)
        .single()
        .unwrap()
        .timestamp();
    let morning_timing =
        ranki_model::Timing::new(morning, created, Some(0), 0, Some(4));
    assert_eq!(
        morning_timing.next_day_at,
        utc.with_ymd_and_hms(2019, 1, 3, 4, 0, 0)
            .single()
            .unwrap()
            .timestamp()
    );
    let rolled = utc
        .with_ymd_and_hms(2019, 1, 3, 4, 0, 0)
        .single()
        .unwrap()
        .timestamp();
    let rolled_timing =
        ranki_model::Timing::new(rolled, created, Some(0), 0, Some(4));
    assert_eq!(rolled_timing.days_elapsed, 2);
    assert_eq!(
        rolled_timing.next_day_at,
        utc.with_ymd_and_hms(2019, 1, 4, 4, 0, 0)
            .single()
            .unwrap()
            .timestamp()
    );
}

#[test]
fn packed_learning_steps_are_decoded() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let card = |left| Card {
        card_type: CardType::Learning,
        queue: CardQueue::Learning,
        due: NOW,
        left,
        ..base_card()
    };
    let two = scheduler
        .schedule_timed(&card(1_002), Rating::Good, &timing, None, 0)
        .unwrap();
    assert_eq!(two.revlog.interval, -600);
    let one = scheduler
        .schedule_timed(&card(1_001), Rating::Good, &timing, None, 0)
        .unwrap();
    assert_eq!(one.card.card_type, CardType::Review);
    assert!(one.revlog.interval > 0);
}

fn filtered_deck(reschedule: bool) -> ranki_model::FilteredDeck {
    ranki_model::FilteredDeck {
        reschedule,
        ..ranki_model::FilteredDeck::default()
    }
}

#[test]
fn a_preview_answer_logs_the_interval_the_card_carried() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9))
        .with_preview(Some(filtered_deck(false)));
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let card = Card {
        queue: CardQueue::Review,
        original_due: 5,
        original_deck_id: 4,
        ..new_card()
    };
    let again = scheduler
        .schedule_timed(&card, Rating::Again, &timing, None, 0)
        .unwrap();
    assert_eq!(again.revlog.last_interval, -60);
    assert_eq!(again.revlog.interval, -60);

    let good = scheduler
        .schedule_timed(&again.card, Rating::Good, &timing, None, 0)
        .unwrap();
    assert_eq!(good.revlog.last_interval, -60);
    assert_eq!(good.revlog.interval, 0);
}

#[test]
fn fsrs_parameters_are_clipped_like_fsrs_rs() {
    let mut values = [0.0_f32; 21];
    for value in &mut values {
        *value = -100.0;
    }
    values[19] = -0.2;
    values[20] = 0.1542;
    let params = FsrsParams::from_slice(&values).unwrap();
    let weights = params.weights();
    assert_eq!(weights[0], 0.001);
    assert_eq!(weights[4], 1.0);
    assert_eq!(weights[7], 0.001);
    assert_eq!(weights[16], 1.0);
    assert_eq!(weights[17], 0.0);
    assert_eq!(weights[19], 0.0);
    assert_eq!(weights[20], 0.1542);
    assert_eq!(params.clone().with_decay(5.0).decay(), 0.1542);
    // Initial stabilities clip at the crate's 100, not the interval ceiling.
    let mut high = ANKI_DEFAULT_PARAMS;
    high[0] = 1_000.0;
    let clipped = FsrsParams::from_slice(&high).unwrap_or_default();
    assert_eq!(clipped.weights()[0], 100.0);
}

fn stored_difficulty(data: &str) -> f64 {
    serde_json::from_str::<serde_json::Value>(data)
        .ok()
        .and_then(|value| value.get("d").and_then(serde_json::Value::as_f64))
        .unwrap_or(0.0)
}

/// Memory states Anki 26.9.4 writes for a review card with `s=10, d=5`,
/// for a same-day answer and for one eight days later.
#[test]
fn fsrs_answers_match_anki_memory_states() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let vectors = [
        (0, Rating::Again, 3.0512, 8.342),
        (0, Rating::Hard, 10.0, 6.666),
        (0, Rating::Good, 10.0, 4.99),
        (0, Rating::Easy, 15.5343, 3.314),
        (8, Rating::Again, 1.3589, 8.342),
        (8, Rating::Hard, 21.2484, 6.666),
        (8, Rating::Good, 28.7037, 4.99),
        (8, Rating::Easy, 45.0302, 3.314),
    ];
    for (elapsed_days, rating, stability, difficulty) in vectors {
        let last_review = NOW.saturating_sub(elapsed_days * 86_400);
        let card = Card {
            data: format!(r#"{{"s":10.0,"d":5.0,"lrt":{last_review}}}"#),
            ..fsrs_card()
        };
        let decision = scheduler.schedule(&card, rating, NOW, COLLECTION_START);
        assert_eq!(stored_stability(&decision.card.data), stability);
        assert_eq!(stored_difficulty(&decision.card.data), difficulty);
    }
}

#[test]
fn reschedule_recomputes_due_from_the_last_review() {
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let card = reviewed_fsrs_card();
    let at_preset = FsrsScheduler::new(fsrs_preset(false, 0.9))
        .reschedule_timed(&card, &timing, None);
    let decision = FsrsScheduler::new(fsrs_preset(false, 0.99))
        .reschedule_timed(&card, &timing, None)
        .expect("rescheduled decision");
    assert_eq!(decision.card.interval, 1);
    assert_eq!(decision.revlog.kind, RevLogKind::Rescheduled);
    assert_eq!(decision.revlog.interval, 1);
    assert_eq!(decision.revlog.last_interval, 10);
    assert_ne!(at_preset.map_or(0, |item| item.card.due), decision.card.due);
    // The last review day is twenty days before the timing day count.
    let last_day = i64::from(timing.days_elapsed).saturating_sub(20);
    assert_eq!(decision.card.due, last_day.saturating_add(1));
    assert_eq!(stored_stability(&decision.card.data), 10.0);
}

#[test]
fn reschedule_skips_cards_without_memory_state() {
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.99));
    assert!(
        scheduler
            .reschedule_timed(&base_card(), &timing, None)
            .is_none()
    );
    let mut new_card = new_card();
    new_card.data = String::from(r#"{"s":10.0,"d":5.0,"lrt":1698272000}"#);
    assert!(
        scheduler
            .reschedule_timed(&new_card, &timing, None)
            .is_none()
    );
    // A card already stamped with this retention and decay is left alone,
    // so a repeat pass cannot ratchet its interval through the fuzz floor.
    let mut stamped = reviewed_fsrs_card();
    stamped.data = String::from(
        r#"{"s":10.0,"d":5.0,"lrt":1698272000,"dr":0.99,"decay":0.154}"#,
    );
    assert!(
        scheduler
            .reschedule_timed(&stamped, &timing, None)
            .is_none()
    );
}

// Property tests over the scheduling rules the fix history pinned by
// example: button order and fuzz (88ab6bd8), relearning graduation
// (d2bdd4e0), preview delay fuzz (d5349b4e), interval bounds (e21a5f94).

use proptest::prelude::*;

fn milli(n: u32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "generated test values stay small and exact"
    )]
    {
        n as f32 / 100.0
    }
}

fn retention_pick(index: u32) -> f32 {
    [0.7, 0.8, 0.9, 0.95, 0.99]
        .get(usize::try_from(index).unwrap_or_default())
        .copied()
        .unwrap_or(0.9)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]




    #[test]
    fn preview_all_agrees_with_single_previews_and_keeps_button_order(
        card_id in 1i64..100_000,
        reps in 0u32..1_000,
        stability in 10u32..100_000,
        difficulty in 100u32..1_000,
        lapses in 0u32..20,
        retention in 0u32..5,
        fuzz in any::<bool>(),
    ) {
        let scheduler =
            FsrsScheduler::new(fsrs_preset(fuzz, retention_pick(retention)));
        let card = Card {
            id: card_id,
            reps,
            lapses,
            data: format!(
                r#"{{"s":{},"d":{},"lrt":1698272000}}"#,
                milli(stability),
                milli(difficulty)
            ),
            ..fsrs_card()
        };
        let timing = Timing::v1(NOW, COLLECTION_START);
        let batched = scheduler.preview_all_timed(&card, &timing, None);
        for (index, rating) in RATINGS.iter().enumerate() {
            let single = scheduler
                .schedule_timed(&card, *rating, &timing, None, 0)
                .map_or(card.interval, |decision| decision.revlog.interval);
            prop_assert_eq!(Some(batched[index]), Some(single), "{}", rating.code());
        }
        prop_assert!(
            batched[1] <= batched[2] && batched[2] <= batched[3],
            "order {:?}",
            batched
        );
    }

}
