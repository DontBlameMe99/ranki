use ranki_model::{Card, CardQueue, CardType, DeckSteps, Rating, RevLogKind};

use super::{
    ANKI_DEFAULT_PARAMS, CardMemory, DEFAULT_DECAY, FsrsParams, FsrsPreset,
    FsrsScheduler, MAX_DESIRED_RETENTION, MIN_DESIRED_RETENTION, card_memories,
    clamp_desired_retention, estimated_reviews,
};

use crate::fsrs::RATINGS;
use crate::fsrs::{
    interval_days_for_stability, raw_interval_days_for_stability,
};
use crate::shared::FuzzInput;
use crate::shared::INITIAL_CARD_FACTOR;
use crate::shared::as_f32;
use crate::shared::fuzz_interval;
use crate::shared::fuzz_seed;
use crate::shared::fuzzed_learning_delay;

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
fn fsrs_again_gives_shorter_interval_than_good() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let card = fsrs_card();
    let again = scheduler.schedule(&card, Rating::Again, NOW, COLLECTION_START);
    let good = scheduler.schedule(&card, Rating::Good, NOW, COLLECTION_START);
    assert!(again.card.interval < good.card.interval);
    assert_eq!(again.card.card_type, CardType::Relearning);
}

#[test]
fn fsrs_learning_steps_and_graduation() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let first =
        scheduler.schedule(&new_card(), Rating::Good, NOW, COLLECTION_START);
    assert_eq!(first.card.card_type, CardType::Learning);
    assert_eq!(first.card.queue, CardQueue::Learning);
    assert_eq!(first.card.left, 1);
    assert_eq!(first.card.due, NOW.saturating_add(600));
    assert_eq!(first.revlog.kind, RevLogKind::Learn);
    let second = scheduler.schedule(
        &first.card,
        Rating::Good,
        NOW.saturating_add(600),
        COLLECTION_START,
    );
    assert_eq!(second.card.card_type, CardType::Review);
    assert_eq!(second.card.queue, CardQueue::Review);
    assert_eq!(second.card.left, 0);
    assert!(second.card.interval >= 1);
}

#[test]
fn imported_deck_steps_drive_previews_and_answers() {
    let scheduler =
        FsrsScheduler::new(fsrs_preset(false, 0.9)).with_steps(&DeckSteps {
            learning: vec![300, 1_200],
            relearning: vec![180],
        });
    let card = new_card();
    assert_eq!(scheduler.preview_all(&card, NOW, COLLECTION_START)[0], -300);
    let first = scheduler.schedule(&card, Rating::Good, NOW, COLLECTION_START);
    assert_eq!(first.card.due, NOW + 1_200);
    let again = scheduler.schedule(
        &first.card,
        Rating::Again,
        NOW + 1_200,
        COLLECTION_START,
    );
    assert_eq!(again.card.due, NOW + 1_500);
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
fn fsrs_fuzz_is_deterministic_and_bounded() {
    let scheduler = FsrsScheduler::new(fsrs_preset(true, 0.9));
    let card = fsrs_card();
    let first = scheduler.schedule(&card, Rating::Good, NOW, COLLECTION_START);
    let second = scheduler.schedule(&card, Rating::Good, NOW, COLLECTION_START);
    assert_eq!(first.card.interval, second.card.interval);
    assert!((2..=36_500).contains(&first.card.interval));
}

#[test]
fn fsrs_same_day_uses_short_term_scaling() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let card = fsrs_card();
    let same_day =
        scheduler.schedule(&card, Rating::Good, NOW, COLLECTION_START);
    let later = scheduler.schedule(
        &card,
        Rating::Good,
        NOW.saturating_add(86_400),
        COLLECTION_START,
    );
    let same_stability = stored_stability(&same_day.card.data);
    let later_stability = stored_stability(&later.card.data);
    assert!(same_stability > 0.0);
    assert!(later_stability > 0.0);
    assert!((same_stability - later_stability).abs() > 0.001);
}

#[test]
fn suspended_and_buried_cards_are_unchanged() {
    let fsrs = FsrsScheduler::default();
    for queue in [CardQueue::Suspended, CardQueue::Buried] {
        let card = Card {
            queue,
            ..fsrs_card()
        };
        let fsrs_decision =
            fsrs.schedule(&card, Rating::Good, NOW, COLLECTION_START);
        assert_eq!(fsrs_decision.card, card);
        assert_eq!(fsrs_decision.revlog.kind, RevLogKind::Manual);
    }
}

#[test]
fn extreme_inputs_do_not_panic() {
    let presets = [
        fsrs_preset(true, 0.9),
        FsrsPreset {
            maximum_interval: i32::MIN,
            learning_steps_seconds: vec![u32::MAX, 0],
            relearning_steps_seconds: vec![u32::MAX],
            ..fsrs_preset(true, f32::NAN)
        },
    ];
    let schedulers: Vec<FsrsScheduler> =
        presets.into_iter().map(FsrsScheduler::new).collect();
    let extreme = Card {
        id: i64::MIN,
        modified: i64::MIN,
        interval: i32::MAX,
        factor: u32::MAX,
        reps: u32::MAX,
        lapses: u32::MAX,
        left: u32::MAX,
        card_type: CardType::Learning,
        queue: CardQueue::Learning,
        data: String::from("not json"),
        ..base_card()
    };
    let cases = [i64::MIN, 0, i64::MAX.saturating_div(2)]
        .into_iter()
        .flat_map(|now| {
            [fsrs_card(), extreme.clone()]
                .into_iter()
                .flat_map(move |card| {
                    [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy]
                        .into_iter()
                        .map(move |rating| (now, card.clone(), rating))
                })
        });
    for (now, card, rating) in cases {
        for scheduler in &schedulers {
            let decision =
                scheduler.schedule(&card, rating, now, COLLECTION_START);
            assert_ne!(decision.revlog.id, 0);
            assert!(
                decision.card.interval >= 0
                    || decision.card.queue == CardQueue::Learning
            );
        }
    }
}

#[test]
fn revlog_matches_contract() {
    let scheduler = FsrsScheduler::default();
    let card = reviewed_fsrs_card();
    let decision =
        scheduler.schedule(&card, Rating::Good, NOW, COLLECTION_START);
    assert_ne!(decision.revlog.id, 0);
    assert_eq!(decision.revlog.card_id, card.id);
    assert_eq!(decision.revlog.usn, -1);
    assert_eq!(decision.revlog.time_ms, 0);
    assert_eq!(decision.revlog.ease, 3);
    assert_eq!(decision.revlog.kind, RevLogKind::Review);
}

#[test]
fn fsrs_maximum_interval_is_respected() {
    let scheduler = FsrsScheduler::new(FsrsPreset {
        maximum_interval: 7,
        ..fsrs_preset(false, 0.9)
    });
    let card = Card {
        data: String::from(r#"{"s":1000.0,"d":3.0}"#),
        ..base_card()
    };
    let decision =
        scheduler.schedule(&card, Rating::Easy, NOW, COLLECTION_START);
    assert_eq!(decision.card.interval, 7);
}

#[test]
fn revlog_ids_are_unique_within_one_second() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let first =
        scheduler.schedule(&fsrs_card(), Rating::Good, NOW, COLLECTION_START);
    let second =
        scheduler.schedule(&fsrs_card(), Rating::Good, NOW, COLLECTION_START);
    assert_ne!(first.revlog.id, second.revlog.id);
}

#[test]
fn scheduler_is_built_from_settings() {
    let card = fsrs_card();
    let standard = ranki_model::Settings::default();
    let easy = ranki_model::Settings {
        desired_retention: 0.8,
        ..standard.clone()
    };
    let standard_interval = super::from_settings(&standard).preview(
        &card,
        Rating::Good,
        NOW,
        COLLECTION_START,
    );
    let easy_interval = super::from_settings(&easy).preview(
        &card,
        Rating::Good,
        NOW,
        COLLECTION_START,
    );
    assert_ne!(standard_interval, easy_interval);

    let tuned = ranki_model::Settings {
        fsrs_params: LEGACY_FSRS5_WEIGHTS.to_vec(),
        fsrs_decay: 0.42,
        ..ranki_model::Settings::default()
    };
    let scheduler = super::from_settings(&tuned);
    assert_eq!(scheduler.params().decay(), 0.42);
    assert_eq!(scheduler.params().weights().last(), Some(&0.42));
}

const LEGACY_FSRS5_WEIGHTS: [f32; 19] = [
    0.40255, 1.18385, 3.173, 15.69105, 7.1949, 0.5345, 1.4604, 0.0046, 1.54575,
    0.1192, 1.01925, 1.9395, 0.11, 0.29605, 2.2698, 0.2315, 2.9898, 0.51655,
    0.6621,
];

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
fn interval_is_bounded_and_handles_extreme_inputs() {
    assert_eq!(interval_days_for_stability(1e6, 0.7, 0.1542, 7), 7);
    assert_eq!(interval_days_for_stability(10.0, 0.9, 0.1542, i32::MIN), 1);
    assert_eq!(
        interval_days_for_stability(f32::NAN, 0.9, 0.1542, 36_500),
        1
    );
    assert_eq!(interval_days_for_stability(10.0, 0.9, f32::NAN, 36_500), 10);
    // A decay outside Anki's range falls back to FSRS-5's 0.5.
    let fallback = raw_interval_days_for_stability(10.0, 0.8, 0.0);
    assert!((f64::from(fallback) - 23.9803).abs() < 0.001);
    // A decay above Anki's range clamps to 0.8 instead of being dropped.
    assert_eq!(
        raw_interval_days_for_stability(10.0, 0.95, 5.0),
        raw_interval_days_for_stability(10.0, 0.95, 0.8)
    );
}

#[test]
fn fsrs_params_from_fsrs45_matches_fsrs_rs_conversion() {
    let weights = [
        0.4, 0.6, 2.4, 5.8, 4.93, 0.94, 0.86, 0.01, 1.49, 0.14, 0.94, 2.18,
        0.05, 0.34, 1.26, 0.29, 2.61,
    ];
    let expected = [
        0.4,
        0.6,
        2.4,
        5.8,
        6.81,
        0.446_750_13,
        1.36,
        0.01,
        1.49,
        0.14,
        0.94,
        2.18,
        0.05,
        0.34,
        1.26,
        0.29,
        2.61,
        0.0,
        0.0,
        0.0,
        0.5,
    ];
    let params = FsrsParams::from_fsrs45(&weights).unwrap_or_default();
    for (index, expected_weight) in expected.iter().enumerate() {
        assert!(
            (params.weights()[index] - expected_weight).abs() < 1e-5,
            "weight {index} differs"
        );
    }
    assert_eq!(params.decay(), 0.5);
}

#[test]
fn fsrs_params_from_fsrs5_appends_short_term_and_decay() {
    let params =
        FsrsParams::from_fsrs5(&LEGACY_FSRS5_WEIGHTS).unwrap_or_default();
    assert_eq!(&params.weights()[..19], &LEGACY_FSRS5_WEIGHTS);
    assert_eq!(params.weights()[19], 0.0);
    assert_eq!(params.decay(), 0.5);
}

#[test]
fn fsrs_params_from_fsrs6_uses_weights_directly() {
    let params =
        FsrsParams::from_slice(&ANKI_DEFAULT_PARAMS).expect("default weights");
    assert_eq!(params, FsrsParams::default());
    assert_eq!(params.decay(), ANKI_DEFAULT_PARAMS[20]);
}

#[test]
fn fsrs_params_rejects_invalid_weights() {
    assert_eq!(FsrsParams::from_slice(&[]), Some(FsrsParams::default()));
    assert!(FsrsParams::from_slice(&[1.0]).is_none());
    let mut zero_decay = ANKI_DEFAULT_PARAMS;
    zero_decay[20] = 0.0;
    assert!(FsrsParams::from_fsrs6(&zero_decay).is_none());
    let mut non_finite = ANKI_DEFAULT_PARAMS;
    non_finite[3] = f32::NAN;
    assert!(FsrsParams::from_fsrs6(&non_finite).is_none());
}

#[test]
fn desired_retention_is_clamped_to_anki_range() {
    assert_eq!(clamp_desired_retention(0.5), MIN_DESIRED_RETENTION);
    assert_eq!(clamp_desired_retention(0.999), MAX_DESIRED_RETENTION);
    assert_eq!(clamp_desired_retention(f32::NAN), 0.9);
    assert_eq!(clamp_desired_retention(0.85), 0.85);
    let low = FsrsScheduler::new(fsrs_preset(false, 0.1));
    assert_eq!(low.preset().desired_retention, MIN_DESIRED_RETENTION);
    let high = FsrsScheduler::new(fsrs_preset(false, 10.0));
    assert_eq!(high.preset().desired_retention, MAX_DESIRED_RETENTION);
}

fn memory(stability: f32, elapsed_days: u32) -> CardMemory {
    CardMemory {
        stability,
        difficulty: 5.0,
        elapsed_days,
    }
}

fn review_days(counts: &[usize]) -> Vec<usize> {
    counts
        .iter()
        .enumerate()
        .filter(|(_, count)| **count > 0)
        .map(|(day, _)| day)
        .collect()
}

#[test]
fn estimate_lands_each_card_on_its_due_day() {
    let counts = estimated_reviews(
        &[memory(10.0, 0)],
        0.9,
        &FsrsParams::default(),
        36_500,
        30,
    );
    assert_eq!(counts.get(10).copied(), Some(1));
    assert_eq!(counts.iter().sum::<usize>(), 1);
}

#[test]
fn estimate_counts_overdue_cards_today() {
    let counts = estimated_reviews(
        &[memory(10.0, 14)],
        0.9,
        &FsrsParams::default(),
        36_500,
        30,
    );
    assert_eq!(counts.first().copied(), Some(1));
    assert_eq!(counts.iter().sum::<usize>(), 1);
}

#[test]
fn estimate_grows_overdue_cards_from_their_real_elapsed_days() {
    let counts = estimated_reviews(
        &[memory(10.0, 14)],
        0.9,
        &FsrsParams::default(),
        36_500,
        60,
    );
    assert_eq!(review_days(&counts), [0, 38]);
}

#[test]
fn estimate_ignores_cards_past_the_horizon() {
    let counts = estimated_reviews(
        &[memory(400.0, 0)],
        0.9,
        &FsrsParams::default(),
        36_500,
        30,
    );
    assert_eq!(counts.iter().sum::<usize>(), 0);
}

#[test]
fn estimate_reads_only_cards_with_fsrs_memory() {
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    assert_eq!(card_memories(&[new_card()], &timing), Vec::new());
    assert_eq!(
        card_memories(&[reviewed_fsrs_card()], &timing),
        vec![CardMemory {
            stability: 10.0,
            difficulty: 5.0,
            elapsed_days: 20,
        }]
    );
}

#[test]
fn scheduler_applies_parameter_decay_to_intervals() {
    let legacy =
        FsrsParams::from_fsrs5(&LEGACY_FSRS5_WEIGHTS).unwrap_or_default();
    let anki = FsrsScheduler::new(fsrs_preset(false, 0.95));
    let old = anki.clone().with_params(legacy);
    let card = fsrs_card();
    let anki_interval =
        anki.preview(&card, Rating::Good, NOW, COLLECTION_START);
    let old_interval = old.preview(&card, Rating::Good, NOW, COLLECTION_START);
    assert_ne!(anki_interval, old_interval);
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

#[test]
fn learning_again_resets_to_the_first_step() {
    let scheduler = FsrsScheduler::new(FsrsPreset {
        learning_steps_seconds: vec![60, 1_200],
        ..fsrs_preset(false, 0.9)
    });
    let first =
        scheduler.schedule(&new_card(), Rating::Good, NOW, COLLECTION_START);
    assert_eq!(first.revlog.interval, -1_200);

    let again = scheduler.schedule(
        &first.card,
        Rating::Again,
        NOW.saturating_add(1_200),
        COLLECTION_START,
    );
    assert_eq!(again.revlog.interval, -60);
    assert_eq!(again.card.left, 2);

    let good = scheduler.schedule(
        &again.card,
        Rating::Good,
        NOW.saturating_add(1_260),
        COLLECTION_START,
    );
    assert_eq!(good.revlog.interval, -1_200);
    let graduated = scheduler.schedule(
        &good.card,
        Rating::Good,
        NOW.saturating_add(2_460),
        COLLECTION_START,
    );
    assert_eq!(graduated.card.card_type, CardType::Review);
}

#[test]
fn fsrs6_same_day_stability_matches_fsrs_rs_reference() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let card = Card {
        data: String::from(r#"{"s":5.0,"d":5.0}"#),
        ..fsrs_card()
    };
    for (rating, expected) in [
        (Rating::Again, 1.596_818_f64),
        (Rating::Hard, 5.0),
        (Rating::Good, 5.0),
        (Rating::Easy, 8.129_61),
    ] {
        let decision = scheduler.schedule(&card, rating, NOW, COLLECTION_START);
        let stability = stored_stability(&decision.card.data);
        assert!(
            (stability - expected).abs() < 0.001,
            "{rating:?} wrote {stability}, expected {expected}"
        );
    }
}

#[test]
fn review_intervals_keep_anki_button_order() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let card = fsrs_card();
    let interval = |rating| {
        scheduler
            .schedule(&card, rating, NOW, COLLECTION_START)
            .card
            .interval
    };
    let hard = interval(Rating::Hard);
    let good = interval(Rating::Good);
    let easy = interval(Rating::Easy);
    assert!(hard < good, "hard {hard}, good {good}");
    assert!(good < easy, "good {good}, easy {easy}");
}

#[test]
fn revlog_last_interval_uses_the_previous_card_interval() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let reviewed = Card {
        interval: 10,
        ..fsrs_card()
    };
    let again =
        scheduler.schedule(&reviewed, Rating::Again, NOW, COLLECTION_START);
    assert_eq!(again.revlog.last_interval, 10);

    let hard =
        scheduler.schedule(&new_card(), Rating::Hard, NOW, COLLECTION_START);
    let good = scheduler.schedule(
        &hard.card,
        Rating::Good,
        NOW.saturating_add(330),
        COLLECTION_START,
    );
    assert_eq!(good.revlog.last_interval, -60);
}

fn batch_preview_cases() -> [(&'static str, Card); 11] {
    let relearning = Card {
        data: String::from(r#"{"s":10.0,"d":5.0,"lrt":1690000000}"#),
        card_type: CardType::Relearning,
        queue: CardQueue::Learning,
        left: 1,
        ..base_card()
    };
    [
        ("review", fsrs_card()),
        (
            "review with lrt",
            Card {
                data: String::from(r#"{"s":10.0,"d":5.0,"lrt":1690000000}"#),
                ..base_card()
            },
        ),
        (
            "review with extra fields",
            Card {
                data: String::from(r#"{"z":1,"s":10.0,"d":5.0,"custom":"x"}"#),
                ..base_card()
            },
        ),
        (
            "malformed data",
            Card {
                data: String::from("not json"),
                ..base_card()
            },
        ),
        (
            "lrt without memory",
            Card {
                data: String::from(r#"{"lrt":1690000000}"#),
                ..base_card()
            },
        ),
        (
            "invalid memory with lrt",
            Card {
                data: String::from(r#"{"s":"x","d":-1,"lrt":1690000000}"#),
                ..base_card()
            },
        ),
        ("new", new_card()),
        (
            "learning",
            Card {
                card_type: CardType::Learning,
                queue: CardQueue::Learning,
                left: 2,
                ..base_card()
            },
        ),
        ("relearning", relearning),
        (
            "suspended",
            Card {
                queue: CardQueue::Suspended,
                ..fsrs_card()
            },
        ),
        (
            "buried",
            Card {
                queue: CardQueue::Buried,
                ..fsrs_card()
            },
        ),
    ]
}

fn assert_batch_matches_singles(
    card: &Card,
    scheduler: &FsrsScheduler,
    now: i64,
) {
    let batch = scheduler.preview_all(card, now, COLLECTION_START);
    assert_eq!(
        batch,
        scheduler.preview_all(card, now, COLLECTION_START),
        "batch preview is not stable"
    );
    for (rating, preview) in RATINGS.into_iter().zip(batch) {
        assert_eq!(
            preview,
            scheduler.preview(card, rating, now, COLLECTION_START),
            "batch preview differs for {rating:?} card {} type {:?} queue {:?} now {}",
            card.id,
            card.card_type,
            card.queue,
            now
        );
        let decision = scheduler.schedule(card, rating, now, COLLECTION_START);
        assert_eq!(
            decision.revlog.interval, preview,
            "batch preview differs from scheduling for {rating:?} card {} type {:?} queue {:?} now {}",
            card.id, card.card_type, card.queue, now
        );
    }
}

#[test]
fn batch_previews_match_single_previews_and_scheduling() {
    let schedulers = [
        FsrsScheduler::new(fsrs_preset(false, 0.9)),
        FsrsScheduler::new(fsrs_preset(true, 0.9)),
        FsrsScheduler::new(FsrsPreset {
            maximum_interval: 7,
            learning_steps_seconds: vec![],
            relearning_steps_seconds: vec![],
            ..fsrs_preset(true, 0.95)
        }),
    ];
    let nows = [
        i64::MIN,
        NOW.saturating_sub(86_400),
        NOW.saturating_sub(1),
        NOW,
        NOW.saturating_add(1),
        NOW.saturating_add(86_400),
        NOW.saturating_add(86_401),
        i64::MAX,
    ];
    for scheduler in &schedulers {
        let cases = batch_preview_cases().into_iter().flat_map(|(_, card)| {
            nows.into_iter().map(move |now| (card.clone(), now))
        });
        for (card, now) in cases {
            assert_batch_matches_singles(&card, scheduler, now);
        }
    }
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
                r#"{"d":6.413,"decay":0.154,"dr":0.9,"lrt":1700000000,"s":0.212}"#,
                r#"{"s":0.212,"d":6.413,"dr":0.9,"decay":0.154,"lrt":1700000000}"#,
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
fn fsrs_elapsed_days_uses_the_next_day_boundary() {
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let last = timing.next_day_at - 3 * 86_400;
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let stored = Card {
        data: format!(r#"{{"s":10.0,"d":5.0,"lrt":{last}}}"#),
        ..base_card()
    };
    let fallback = fsrs_card();
    assert_eq!(
        scheduler.preview_timed(&stored, Rating::Good, &timing, None),
        scheduler.preview_timed(&fallback, Rating::Good, &timing, Some(last))
    );
    assert_ne!(
        scheduler.preview_timed(&stored, Rating::Good, &timing, None),
        scheduler.preview_timed(&fallback, Rating::Good, &timing, None)
    );
}

#[test]
fn learning_delay_crossing_rollover_uses_the_day_queue() {
    let scheduler = FsrsScheduler::new(FsrsPreset {
        learning_steps_seconds: vec![600],
        ..fsrs_preset(false, 0.9)
    });
    let timing = ranki_model::Timing {
        now: NOW,
        days_elapsed: 5,
        next_day_at: NOW + 10,
    };
    let card = Card {
        card_type: CardType::Learning,
        queue: CardQueue::Learning,
        due: NOW,
        left: 1,
        ..base_card()
    };
    let decision = scheduler
        .schedule_timed(&card, Rating::Again, &timing, None, 0)
        .unwrap();
    assert_eq!(decision.card.queue, CardQueue::DayLearning);
    assert_eq!(decision.card.due, 6);
    assert_eq!(decision.card.interval, 0);
    assert_eq!(decision.revlog.interval, 1);
    assert_eq!(decision.revlog.last_interval, -600);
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

#[test]
fn lapse_preserves_the_pending_ease_and_graduates_from_the_model() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let card = reviewed_fsrs_card();
    let lapse = scheduler
        .schedule_timed(&card, Rating::Again, &timing, None, 0)
        .unwrap();
    assert_eq!(lapse.card.card_type, CardType::Relearning);
    assert_eq!(lapse.card.lapses, 1);
    assert_eq!(lapse.revlog.kind, RevLogKind::Review);
    assert_eq!(lapse.revlog.ease, 1);
    assert!(lapse.card.interval > 0);
    assert_eq!(lapse.card.factor, 2_300);
    let graduation = scheduler
        .schedule_timed(&lapse.card, Rating::Good, &timing, None, 0)
        .unwrap();
    assert_eq!(graduation.card.card_type, CardType::Review);
    assert_eq!(
        graduation.card.interval, 2,
        "a relearning card graduates with the model interval"
    );
    assert_eq!(graduation.card.factor, lapse.card.factor);
    assert_eq!(graduation.revlog.kind, RevLogKind::Relearn);
}

#[test]
fn a_relearning_card_graduates_from_the_model_like_a_learning_card() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let data = String::from(r#"{"s":5.0,"d":7.0,"lrt":1698272000}"#);
    let relearning = Card {
        card_type: CardType::Relearning,
        queue: CardQueue::Learning,
        interval: 10,
        left: 1,
        data: data.clone(),
        ..base_card()
    };
    let learning = Card {
        card_type: CardType::Learning,
        queue: CardQueue::Learning,
        interval: -600,
        left: 1,
        data,
        ..base_card()
    };
    let batched = scheduler.preview_all(&relearning, NOW, COLLECTION_START);
    for rating in [Rating::Good, Rating::Easy] {
        let graduated = scheduler
            .schedule(&relearning, rating, NOW, COLLECTION_START)
            .card
            .interval;
        let index = RATINGS.iter().position(|item| *item == rating).unwrap();
        assert_eq!(
            graduated, batched[index],
            "{rating:?} batched preview differs"
        );
        let expected =
            scheduler.preview(&learning, rating, NOW, COLLECTION_START);
        assert_eq!(graduated, expected, "{rating:?} graduation differs");
        assert_ne!(
            graduated, relearning.interval,
            "{rating:?} kept the old interval"
        );
    }
}

#[test]
fn answer_writes_the_ease_to_the_card_and_the_difficulty_to_the_log() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let decision = scheduler
        .schedule_timed(&fsrs_card(), Rating::Good, &timing, None, 0)
        .unwrap();
    assert_eq!(decision.card.factor, 2_500);
    assert_eq!(decision.revlog.factor, 543);
}

#[test]
fn a_new_card_keeps_its_empty_ease_until_it_graduates() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let card = Card {
        factor: 0,
        ..new_card()
    };
    let learning = scheduler
        .schedule_timed(&card, Rating::Again, &timing, None, 0)
        .unwrap();
    assert_eq!(learning.card.card_type, CardType::Learning);
    assert_eq!(learning.card.factor, 0);
    assert!(learning.revlog.factor > 0);

    let easy = scheduler
        .schedule_timed(&new_card(), Rating::Easy, &timing, None, 0)
        .unwrap();
    assert_eq!(easy.card.card_type, CardType::Review);
    assert_eq!(easy.card.factor, INITIAL_CARD_FACTOR);
    assert_ne!(easy.revlog.factor, easy.card.factor);
}

#[test]
fn a_graduating_card_takes_the_preset_starting_ease() {
    let scheduler = FsrsScheduler::new(FsrsPreset {
        initial_ease: 2_650,
        ..fsrs_preset(false, 0.9)
    });
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let easy = scheduler
        .schedule_timed(&new_card(), Rating::Easy, &timing, None, 0)
        .unwrap();
    assert_eq!(easy.card.card_type, CardType::Review);
    assert_eq!(easy.card.factor, 2_650);
}

#[test]
fn a_new_card_records_its_queue_position() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let card = Card {
        due: 7,
        ..new_card()
    };
    let decision = scheduler
        .schedule_timed(&card, Rating::Again, &timing, None, 0)
        .unwrap();
    let data: serde_json::Value =
        serde_json::from_str(&decision.card.data).unwrap();
    assert_eq!(data["pos"], 7);
}

#[test]
fn a_new_card_in_a_filtered_deck_records_its_original_position() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9))
        .with_preview(Some(ranki_model::FilteredDeck::default()));
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let card = Card {
        due: -99_999,
        original_due: 27_891,
        original_deck_id: 4,
        ..new_card()
    };
    let decision = scheduler
        .schedule_timed(&card, Rating::Again, &timing, None, 0)
        .unwrap();
    let data: serde_json::Value =
        serde_json::from_str(&decision.card.data).unwrap();
    assert_eq!(data["pos"], 27_891);
}

fn filtered_deck(reschedule: bool) -> ranki_model::FilteredDeck {
    ranki_model::FilteredDeck {
        reschedule,
        ..ranki_model::FilteredDeck::default()
    }
}

#[test]
fn a_learning_answer_in_a_filtered_deck_logs_learning() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9))
        .with_preview(Some(filtered_deck(true)));
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let card = Card {
        card_type: CardType::Learning,
        queue: CardQueue::Learning,
        due: NOW.saturating_add(300),
        left: 1,
        original_due: NOW.saturating_add(300),
        original_deck_id: 4,
        ..new_card()
    };
    let decision = scheduler
        .schedule_timed(&card, Rating::Good, &timing, None, 0)
        .unwrap();
    assert_eq!(decision.card.card_type, CardType::Review);
    assert_eq!(decision.revlog.kind, RevLogKind::Learn);
}

#[test]
fn an_early_review_in_a_filtered_deck_logs_filtered() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9))
        .with_preview(Some(filtered_deck(true)));
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let home_due = i64::from(timing.days_elapsed).saturating_add(5);
    let card = Card {
        due: 3,
        interval: 10,
        original_due: home_due,
        original_deck_id: 4,
        ..fsrs_card()
    };
    let early = scheduler
        .schedule_timed(&card, Rating::Good, &timing, None, 0)
        .unwrap();
    assert_eq!(early.revlog.kind, RevLogKind::Filtered);

    let overdue = Card {
        original_due: i64::from(timing.days_elapsed).saturating_sub(1),
        ..card
    };
    let late = scheduler
        .schedule_timed(&overdue, Rating::Good, &timing, None, 0)
        .unwrap();
    assert_eq!(late.revlog.kind, RevLogKind::Review);
}

#[test]
fn a_preview_answer_keeps_the_memory_state_and_writes_decay() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9))
        .with_preview(Some(filtered_deck(false)));
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let new = Card {
        queue: CardQueue::Review,
        original_due: 5,
        original_deck_id: 4,
        data: String::new(),
        ..new_card()
    };
    let decision = scheduler
        .schedule_timed(&new, Rating::Good, &timing, None, 0)
        .unwrap();
    let data: serde_json::Value =
        serde_json::from_str(&decision.card.data).unwrap();
    assert_eq!(data["decay"], serde_json::json!(0.154));
    assert!(data.get("s").is_none());
    assert!(data.get("d").is_none());

    let reviewed = Card {
        data: String::from(r#"{"s":10.0,"d":5.0}"#),
        ..new
    };
    let kept = scheduler
        .schedule_timed(&reviewed, Rating::Good, &timing, None, 0)
        .unwrap();
    let data: serde_json::Value =
        serde_json::from_str(&kept.card.data).unwrap();
    assert_eq!(data["s"], serde_json::json!(10.0));
    assert_eq!(data["d"], serde_json::json!(5.0));
    assert_eq!(data["decay"], serde_json::json!(0.154));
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
fn a_preview_answer_logs_no_ease_factor() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9))
        .with_preview(Some(filtered_deck(false)));
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let card = Card {
        queue: CardQueue::Review,
        factor: 2_300,
        original_due: 5,
        original_deck_id: 4,
        ..new_card()
    };
    let again = scheduler
        .schedule_timed(&card, Rating::Again, &timing, None, 0)
        .unwrap();
    assert_eq!(again.revlog.factor, 0);
    assert_eq!(again.card.factor, 2_300);
}

#[test]
fn a_preview_answer_fuzzes_the_delay_into_the_due_stamp() {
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
    let delay = fuzzed_learning_delay(fuzz_seed(card.id, card.reps), 60);
    assert!(delay > 60, "card {} must fuzz its 60 second delay", card.id);
    assert_eq!(again.card.due, NOW.saturating_add(i64::from(delay)));
}

#[test]
fn an_existing_queue_position_survives_an_answer() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let card = Card {
        data: String::from(r#"{"d":5.0,"pos":3,"s":10.0}"#),
        ..new_card()
    };
    let decision = scheduler
        .schedule_timed(&card, Rating::Easy, &timing, None, 0)
        .unwrap();
    let data: serde_json::Value =
        serde_json::from_str(&decision.card.data).unwrap();
    assert_eq!(data["pos"], 3);
}

#[test]
fn a_card_that_left_the_new_queue_gains_no_position() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let decision = scheduler
        .schedule_timed(&fsrs_card(), Rating::Good, &timing, None, 0)
        .unwrap();
    let data: serde_json::Value =
        serde_json::from_str(&decision.card.data).unwrap();
    assert!(data.get("pos").is_none());
}

#[test]
fn learning_graduation_fuzzes_the_rounded_interval() {
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    for retention in [0.8_f32, 0.85, 0.9] {
        let fuzzed = FsrsScheduler::new(fsrs_preset(true, retention));
        let plain = FsrsScheduler::new(fsrs_preset(false, retention));
        for id in 1..=4 {
            let card = Card { id, ..new_card() };
            let rounded = plain
                .schedule_timed(&card, Rating::Easy, &timing, None, 0)
                .unwrap()
                .card
                .interval;
            let answer = fuzzed
                .schedule_timed(&card, Rating::Easy, &timing, None, 0)
                .unwrap()
                .card
                .interval;
            let good = fuzzed.preview_all(&card, NOW, COLLECTION_START)[2];
            let minimum = u32::try_from(good).unwrap_or(1).saturating_add(1);
            let expected = fuzz_interval(FuzzInput {
                interval: as_f32(rounded),
                minimum,
                maximum: 36_500,
                card_id: id,
                reps: 0,
                enabled: true,
            });
            assert_eq!(answer, expected, "dr {retention}, card {id}");
        }
    }
}

#[test]
fn answer_time_is_capped_by_the_effective_preset() {
    let scheduler = FsrsScheduler::new(FsrsPreset {
        max_taken_secs: 5,
        ..fsrs_preset(false, 0.9)
    });
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    let decision = scheduler
        .schedule_timed(&base_card(), Rating::Good, &timing, None, 60_000)
        .unwrap();
    assert_eq!(decision.revlog.time_ms, 5_000);
}

#[test]
fn unschedulable_cards_produce_no_decision() {
    let scheduler = FsrsScheduler::new(fsrs_preset(false, 0.9));
    let timing = ranki_model::Timing::v1(NOW, COLLECTION_START);
    for queue in [CardQueue::Suspended, CardQueue::Buried] {
        let card = Card {
            queue,
            ..base_card()
        };
        assert!(
            scheduler
                .schedule_timed(&card, Rating::Good, &timing, None, 0)
                .is_none()
        );
    }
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
    let clipped = FsrsParams::from_fsrs6(&high).unwrap_or_default();
    assert_eq!(clipped.weights()[0], 100.0);
}

#[test]
fn deck_desired_retention_overrides_the_base_scheduler() {
    let base = FsrsScheduler::new(fsrs_preset(false, 0.9));
    assert_eq!(
        base.clone()
            .with_desired_retention(0.95)
            .preset()
            .desired_retention,
        0.95
    );
    assert_eq!(
        base.clone()
            .with_desired_retention(0.7)
            .preset()
            .desired_retention,
        0.7
    );
    assert_eq!(
        base.with_desired_retention(f32::NAN)
            .preset()
            .desired_retention,
        0.9
    );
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

// Property tests over the scheduling rules the fix history pinned by
// example: button order and fuzz (88ab6bd8), relearning graduation
// (d2bdd4e0), preview delay fuzz (d5349b4e), interval bounds (e21a5f94).

use proptest::prelude::*;

use crate::fsrs::retrievability;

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
    fn clamped_retention_stays_in_the_preset_range(value in any::<f32>()) {
        let clamped = clamp_desired_retention(value);
        prop_assert!(clamped.is_finite(), "{value} -> {clamped}");
        prop_assert!(
            (MIN_DESIRED_RETENTION..=MAX_DESIRED_RETENTION).contains(&clamped),
            "{value} -> {clamped}"
        );
    }

    #[test]
    fn interval_days_are_bounded_and_grow_with_stability(
        base in 1u32..1_000_000,
        extra in 0u32..1_000_000,
        retention_index in 0u32..5,
        decay_pick in 1u32..21,
        maximum in 1i32..36_501,
    ) {
        let retention = retention_pick(retention_index);
        let decay = milli(decay_pick.saturating_mul(10));
        let low = interval_days_for_stability(milli(base), retention, decay, maximum);
        let high =
            interval_days_for_stability(milli(base.saturating_add(extra)), retention, decay, maximum);
        prop_assert!((1..=maximum).contains(&low), "{low}");
        prop_assert!((1..=maximum).contains(&high), "{high}");
        prop_assert!(high >= low, "{high} < {low}");
        // Anchor so a constant interval cannot pass: at the same stability,
        // a lower desired retention earns a longer interval (pinned values
        // in `desired_retention_changes_intervals_in_both_directions`).
        let loose = interval_days_for_stability(30.0, 0.7, 0.1542, 36_500);
        let strict = interval_days_for_stability(30.0, 0.99, 0.1542, 36_500);
        prop_assert!(loose > strict, "{loose} <= {strict}");
    }

    #[test]
    fn retrievability_stays_a_probability_and_only_fades(
        raw_stability in 10u32..100_000,
        first in 0u32..1_000,
        span in 0u32..1_000,
    ) {
        let params = FsrsParams::default();
        let stability = milli(raw_stability);
        let early = retrievability(&params, stability, first);
        let late = retrievability(
            &params,
            stability,
            first.saturating_add(span),
        );
        prop_assert!((0.0..=1.0).contains(&early), "{early}");
        prop_assert!((0.0..=1.0).contains(&late), "{late}");
        prop_assert!(late <= early + 0.000_1, "{late} > {early}");
        // Anchor so a constant probability cannot pass: a fresh memory is
        // near certain and a year-old one is not.
        let fresh = retrievability(&params, stability, 0);
        let stale = retrievability(&params, stability, 365);
        prop_assert!(fresh > stale + 0.001, "{fresh} vs {stale}");
    }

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
        let batched = scheduler.preview_all(&card, NOW, COLLECTION_START);
        for (index, rating) in RATINGS.iter().enumerate() {
            let single = scheduler.preview(&card, *rating, NOW, COLLECTION_START);
            prop_assert_eq!(Some(batched[index]), Some(single), "{}", rating.code());
        }
        prop_assert!(
            batched[1] <= batched[2] && batched[2] <= batched[3],
            "order {:?}",
            batched
        );
    }

    /// d2bdd4e0: a relearning card graduates with the model interval, the
    /// same one an identical learning card previews.
    #[test]
    fn relearning_graduates_like_its_learning_twin(
        stability in 10u32..100_000,
        difficulty in 100u32..1_000,
        carried in 1i32..1_001,
        left in 1u32..2,
        retention in 0u32..5,
    ) {
        let scheduler =
            FsrsScheduler::new(fsrs_preset(false, retention_pick(retention)));
        let data = format!(
            r#"{{"s":{},"d":{},"lrt":1698272000}}"#,
            milli(stability),
            milli(difficulty)
        );
        let relearning = Card {
            card_type: CardType::Relearning,
            queue: CardQueue::Learning,
            interval: carried,
            left,
            data: data.clone(),
            ..base_card()
        };
        let learning = Card {
            card_type: CardType::Learning,
            queue: CardQueue::Learning,
            interval: -600,
            left,
            data,
            ..base_card()
        };
        let batched = scheduler.preview_all(&relearning, NOW, COLLECTION_START);
        for rating in [Rating::Good, Rating::Easy] {
            let graduated = scheduler
                .schedule(&relearning, rating, NOW, COLLECTION_START)
                .card
                .interval;
            let index = RATINGS
                .iter()
                .position(|item| *item == rating)
                .unwrap_or_default();
            let expected = scheduler.preview(&learning, rating, NOW, COLLECTION_START);
            prop_assert_eq!(graduated, expected, "{:?}", rating);
            prop_assert_eq!(Some(graduated), batched.get(index).copied(), "{:?}", rating);
        }
    }


    /// 88ab6bd8: fuzz picks inside the day window Anki announces.
    #[test]
    fn fuzzed_intervals_stay_inside_their_window(
        raw in 0u32..10_000_000,
        minimum in 1u32..100,
        span in 0u32..36_500,
        card_id in 1i64..100_000,
        reps in 0u32..1_000,
    ) {
        let interval = milli(raw);
        let maximum = minimum.saturating_add(span);
        let (lower, upper) = oracle_fuzz_bounds(interval, minimum, maximum);
        let picked = fuzz_interval(FuzzInput {
            interval,
            minimum,
            maximum,
            card_id,
            reps,
            enabled: true,
        });
        let picked_days = u32::try_from(picked).unwrap_or_default();
        prop_assert!(
            (lower..=upper).contains(&picked_days),
            "{picked_days} outside {lower}..={upper}"
        );
    }

    /// d5349b4e: intraday fuzz adds at most 25 percent, capped at five
    /// minutes, and never subtracts.
    #[test]
    fn preview_delay_fuzz_stays_within_its_cap(
        seed in any::<u64>(),
        delay in 0u32..86_400,
    ) {
        let fuzzed = fuzzed_learning_delay(seed, delay);
        let cap = delay.div_euclid(4).min(300);
        prop_assert!(fuzzed >= delay, "{fuzzed} < {delay}");
        if cap == 0 {
            prop_assert_eq!(fuzzed, delay);
        } else {
            prop_assert!(
                fuzzed < delay.saturating_add(cap),
                "{fuzzed} reaches the cap bound for {delay}"
            );
        }
    }
}
// The fuzz window Anki announces, recomputed here from its tier
// boundaries so a wrong delta in shared code cannot move both sides.
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "day counts are small non-negative values, rounded like Anki"
)]
fn oracle_fuzz_bounds(interval: f32, minimum: u32, maximum: u32) -> (u32, u32) {
    let clamped = interval.clamp(minimum as f32, maximum as f32);
    let delta = if clamped < 2.5 {
        0.0
    } else {
        1.0 + 0.15 * (clamped.min(7.0) - 2.5).max(0.0)
            + 0.10 * (clamped.min(20.0) - 7.0).max(0.0)
            + 0.05 * (clamped - 20.0).max(0.0)
    };
    let lower =
        ((clamped - delta).max(0.0).round() as u32).clamp(minimum, maximum);
    let mut upper =
        ((clamped + delta).max(0.0).round() as u32).clamp(minimum, maximum);
    if upper == lower && upper > 2 && upper < maximum {
        upper = upper.saturating_add(1);
    }
    (lower, upper)
}
