use std::collections::BTreeSet;

use std::collections::HashSet;
use std::fmt::Write as _;

use proptest::collection::vec;
use proptest::prelude::*;
use proptest::string::string_regex;
use ranki_model::Id;
use ranki_model::Rating;
use ranki_model::RevLog;
use ranki_model::RevLogKind;
use ranki_model::cloze::MAX_CLOZE_ORDINAL;
use ranki_model::cloze::cloze_markers;
use ranki_model::cloze::cloze_ordinals;
use ranki_model::config::parse as parse_config;
use ranki_model::config::valid_sync_key;
use ranki_model::decode_hex;
use ranki_model::encode_hex;
use ranki_model::format_steps;

use ranki_model::occlusion::contain_rect;
use ranki_model::occlusion::outline_bounds;
use ranki_model::occlusion::parse_ratio;
use ranki_model::occlusion::ratio;
use ranki_model::occlusion::relative_position;
use ranki_model::parse_steps;
use ranki_model::review_streak;

const fn units(count: u32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "generated test values stay small and exact"
    )]
    let value = count as f32;
    value
}

const fn signed_units(value: i32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "generated test values stay small and exact"
    )]
    let scaled = value as f32;
    scaled
}

fn fraction(numerator: u32, denominator: u32) -> f32 {
    units(numerator) / units(denominator)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// Hex keeps raw config blobs readable in schema-11 JSON (the round trip
    /// fixed in 5482c826 and 14717a69).
    #[test]
    fn hex_round_trips_any_bytes(bytes in vec(any::<u8>(), 0..64)) {
        let encoded = encode_hex(&bytes);
        prop_assert_eq!(encoded.len(), bytes.len().saturating_mul(2));
        prop_assert_eq!(decode_hex(&encoded), Some(bytes));
    }

    #[test]
    fn hex_rejects_odd_lengths_and_non_hex(
        text in string_regex("[0-9a-fA-Fxyz ]{0,20}").unwrap()
    ) {
        let valid = text.len() % 2 == 0
            && text.bytes().all(|byte| byte.is_ascii_hexdigit());
        prop_assert_eq!(decode_hex(&text).is_some(), valid);
    }

    /// Cloze numbers map to card ordinals with `c0` ignored and the rest
    /// capped, whatever markers a field carries (5482c826 template alignment).
    #[test]
    fn cloze_ordinals_match_the_generated_numbers(
        fields in vec(
            vec(
                (0u32..1000, "[a-z ]{1,6}"),
                0..4,
            ).prop_map(|markers| {
                let mut text = String::from("pre ");
                let mut numbers = Vec::new();
                for (number, body) in &markers {
                    numbers.push(*number);
                    let _ = write!(text, "{{{{c{number}::{body}}}}} post ");
                }
                (text, numbers)
            }),
            0..4,
        )
    ) {
        let texts: Vec<String> = fields.iter().map(|(text, _)| text.clone()).collect();
        let mut expected = BTreeSet::new();
        for (_, numbers) in &fields {
            for number in numbers {
                if *number > 0 {
                    let capped = number.saturating_sub(1).min(u32::from(MAX_CLOZE_ORDINAL));
                    let _ = expected.insert(u16::try_from(capped).unwrap());
                }
            }
        }
        prop_assert_eq!(cloze_ordinals(&texts), expected);
        for (text, numbers) in &fields {
            let found: Vec<u32> = cloze_markers(text)
                .iter()
                .flat_map(|marker| marker.numbers.iter().copied())
                .collect();
            prop_assert_eq!(found, numbers.clone(), "field {}", text);
        }
    }

    /// Marker offsets always slice the field back out, on any input text.
    #[test]
    fn cloze_marker_slices_are_well_formed(
        text in string_regex("[a-z0-9{}:, ]{0,80}").unwrap()
    ) {
        let mut previous_start = 0usize;
        for marker in cloze_markers(&text) {
            prop_assert!(marker.start >= previous_start);
            previous_start = marker.start;
            let slice = &text[marker.start..marker.end];
            prop_assert!(slice.starts_with("{{c"), "{slice}");
            prop_assert!(slice.ends_with("}}"), "{slice}");
            prop_assert!(slice.contains("::"), "{slice}");
            prop_assert!(slice.contains(marker.body), "{slice}");
            prop_assert!(!marker.numbers.is_empty(), "{slice}");
        }
    }

    /// Step text Anki writes parses back to the same minutes (deck preset
    /// steps used by d7d2e6c3 and 5d6d6a3c scheduling).
    #[test]
    fn steps_round_trip_through_format_and_parse(
        seconds in vec(1u32..=5_184_000, 0..6)
    ) {
        let minutes: Vec<f32> = seconds.iter().map(|s| units(*s) / 60.0).collect();
        let parsed = parse_steps(&format_steps(&minutes));
        prop_assert_eq!(parsed.len(), minutes.len());
        for (got, want) in parsed.iter().zip(&minutes) {
            prop_assert!((got - want).abs() <= 0.001, "{got} != {want}");
        }
    }

    /// Occlusion coordinates round trip at the 4-decimal precision Anki
    /// writes (7f899b97 occlusion editing).
    #[test]
    fn ratio_round_trips_at_written_precision(scaled in 0u32..=10_000) {
        let value = fraction(scaled, 10_000);
        let parsed = parse_ratio(&ratio(value)).unwrap();
        prop_assert!((parsed - value).abs() <= 0.000_11, "{parsed} != {value}");
        prop_assert!((0.0..=1.0).contains(&parsed));
    }

    /// Percent and over-one readings scale the way Anki's reader scales them.
    #[test]
    fn parse_ratio_scales_percents_and_large_values(
        (text, expected) in prop_oneof![
            (0u32..=300).prop_map(|n| {
                (format!("{n}%"), fraction(n.min(100), 100))
            }),
            (0u32..=30_000).prop_map(|n| {
                let value = fraction(n, 100);
                (format!("{value}"), if value > 1.0 { (value / 100.0).min(1.0) } else { value })
            }),
        ]
    ) {
        let parsed = parse_ratio(&text).unwrap();
        prop_assert!((parsed - expected).abs() <= 0.001, "{text}: {parsed} != {expected}");
    }

    /// A contained image stays inside its container at its own aspect ratio
    /// (fcd13c44 occlusion layout).
    #[test]
    fn contain_rect_stays_inside_at_the_image_aspect(
        image_size in (1u32..2000, 1u32..2000),
        container_size in (1u32..2000, 1u32..2000),
    ) {
        let image = (units(image_size.0), units(image_size.1));
        let container = (units(container_size.0), units(container_size.1));
        let rect = contain_rect(image, container);
        for part in [rect.left, rect.top, rect.width, rect.height] {
            prop_assert!((0.0..=1.0).contains(&part), "{part}");
        }
        prop_assert!(rect.left + rect.width <= 1.000_001);
        prop_assert!(rect.top + rect.height <= 1.000_001);
        let drawn = (rect.width * container.0) / (rect.height * container.1);
        let aspect = image.0 / image.1;
        prop_assert!(
            (drawn - aspect).abs() <= aspect * 0.001 + 0.001,
            "{drawn} != {aspect}"
        );
    }

    #[test]
    fn contain_rect_is_full_for_degenerate_sizes(
        (zero_slot, other) in (0u32..4, 1u32..2000)
    ) {
        let positive = units(other);
        let image = (
            if zero_slot == 0 { 0.0 } else { positive },
            if zero_slot == 1 { 0.0 } else { positive },
        );
        let container = (
            if zero_slot == 2 { 0.0 } else { positive },
            if zero_slot == 3 { 0.0 } else { positive },
        );
        let rect = contain_rect(image, container);
        prop_assert!((rect.left - 0.0).abs() <= 0.000_001, "{}", rect.left);
        prop_assert!((rect.top - 0.0).abs() <= 0.000_001, "{}", rect.top);
        prop_assert!((rect.width - 1.0).abs() <= 0.000_001, "{}", rect.width);
        prop_assert!((rect.height - 1.0).abs() <= 0.000_001, "{}", rect.height);
    }

    /// Window positions map into the unit square, and a size-less image
    /// reports the origin (occlusion hit testing, 9d6a79b7).
    #[test]
    fn relative_position_clamps_into_the_unit_square(
        position in (-1000i32..2000, -1000i32..2000),
        raw_size in (-10i32..2000, -10i32..2000),
    ) {
        let point = (signed_units(position.0) / 7.0, signed_units(position.1) / 7.0);
        let size = (signed_units(raw_size.0), signed_units(raw_size.1));
        let (x, y) = relative_position(point, (3.0, 3.0), size);
        prop_assert!((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y));
        if size.0 <= 0.0 {
            prop_assert!((x - 0.0).abs() <= 0.000_001, "{}", x);
        }
        if size.1 <= 0.0 {
            prop_assert!((y - 0.0).abs() <= 0.000_001, "{}", y);
        }
    }

    /// An outline box covers every point it was drawn from, and carries no
    /// box at all when there are no points (7f899b97 mask shapes).
    #[test]
    fn outline_bounds_cover_every_point(
        points in vec(
            (-1000i32..1000, -1000i32..1000).prop_map(|(x, y)| {
                (units(x.unsigned_abs()) / 10.0, units(y.unsigned_abs()) / 10.0)
            }),
            0..20,
        )
    ) {
        match outline_bounds(&points) {
            None => prop_assert!(points.is_empty()),
            Some(rect) => {
                prop_assert!(rect.width >= 0.0 && rect.height >= 0.0);
                for (x, y) in &points {
                    prop_assert!(*x >= rect.left - 0.0001 && *x <= rect.left + rect.width + 0.0001);
                    prop_assert!(*y >= rect.top - 0.0001 && *y <= rect.top + rect.height + 0.0001);
                }
            }
        }
    }

    /// A host key is accepted exactly when it is short printable ASCII
    /// (424972de sign-in, c5913f03 key-file enable).
    #[test]
    fn sync_key_validity_is_the_documented_shape(
        text in string_regex("[ -~]{0,300}").unwrap()
            .prop_union(string_regex("[^ -~\\t]{0,40}").unwrap())
    ) {
        let expected = !text.is_empty()
            && text.len() <= 256
            && text.chars().all(|c| c.is_ascii_graphic());
        prop_assert_eq!(valid_sync_key(&text), expected);
    }
}

const START: i64 = 1_700_000_000;
const SECONDS_PER_DAY: i64 = 86_400;

fn day_of(seconds: i64) -> i64 {
    seconds
        .checked_sub(START)
        .and_then(|elapsed| elapsed.checked_div(SECONDS_PER_DAY))
        .unwrap_or_default()
}

#[expect(
    clippy::too_many_arguments,
    reason = "one generated log needs its id, day, interval, and kind"
)]
fn log_at(card_id: Id, day: i64, interval: i32, kind: RevLogKind) -> RevLog {
    RevLog {
        id: START
            .saturating_add(day.saturating_mul(SECONDS_PER_DAY))
            .saturating_add(1)
            .saturating_mul(1_000),
        card_id,
        usn: 0,
        ease: Rating::Good.code(),
        interval,
        last_interval: 0,
        factor: 2_500,
        time_ms: 100,
        kind,
    }
}

/// Naive reading of the documented streak rules, written from the docs on
/// `review_streak` rather than from its code (a3d992ae streak count,
/// 6a66aa28 idle days).
const fn counted_kind(kind: RevLogKind) -> bool {
    !matches!(kind, RevLogKind::Manual | RevLogKind::Rescheduled)
}

/// Whether `card` sits inside an interval window on `day`. A window runs
/// from a counted review taken at its interval until the next counted
/// review, or until `today` when there is none.
#[expect(
    clippy::too_many_arguments,
    reason = "the window check needs the logs, the card, the day, and today"
)]
fn card_due_on(logs: &[RevLog], card: Id, day: i64, today: i64) -> bool {
    let mut answers: Vec<(i64, i32)> = logs
        .iter()
        .filter(|log| log.card_id == card && counted_kind(log.kind))
        .map(|log| (day_of(log.id.div_euclid(1_000)), log.interval))
        .collect();
    answers.sort_unstable();
    answers
        .iter()
        .enumerate()
        .any(|(index, &(start_day, interval))| {
            let start = start_day.saturating_add(i64::from(interval.max(0)));
            let end = answers
                .get(index.saturating_add(1))
                .map_or(today, |next| next.0);
            start < end && day >= start && day < end
        })
}

fn oracle_streak(logs: &[RevLog], today: i64) -> usize {
    let mut reviewed = HashSet::new();
    for log in logs {
        let day = day_of(log.id.div_euclid(1_000));
        if counted_kind(log.kind) && day <= today {
            let _ = reviewed.insert(day);
        }
    }
    let Some(oldest) = reviewed.iter().copied().min() else {
        return 0;
    };
    let mut cards: Vec<Id> = logs.iter().map(|log| log.card_id).collect();
    cards.sort_unstable();
    cards.dedup();
    let mut streak = 0usize;
    let mut day = today;
    loop {
        if reviewed.contains(&day) {
            streak = streak.saturating_add(1);
        } else if day != today
            && cards
                .iter()
                .any(|card| card_due_on(logs, *card, day, today))
        {
            break;
        }
        if day <= oldest {
            break;
        }
        day = day.saturating_sub(1);
    }
    streak
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn review_streak_matches_the_naive_oracle(
        raw in vec(
            (
                1u32..=4,
                0i64..45,
                -5i32..30,
                0u32..10,
            ),
            0..40,
        ),
        today in 5i64..40,
    ) {
        let mut logs: Vec<RevLog> = Vec::new();
        for (card, day, interval, kind_pick) in &raw {
            let kind = match kind_pick {
                0 => RevLogKind::Manual,
                1 => RevLogKind::Rescheduled,
                2 => RevLogKind::Learn,
                3 => RevLogKind::Relearn,
                _ => RevLogKind::Review,
            };
            logs.push(log_at(Id::from(*card), *day, *interval, kind));
        }
        let got = review_streak(&logs, day_of, today);
        let want = oracle_streak(&logs, today);
        prop_assert_eq!(got, want, "today {}, logs {:?}", today, logs.iter().map(|l| (l.card_id, day_of(l.id.div_euclid(1_000)), l.interval, l.kind)).collect::<Vec<_>>());
    }
}

/// A `[sync]` table enables sync by the documented rule for every mix of
/// declared flags, aliases, wrong types, and credentials (c5913f03).
#[derive(Clone, Copy, Debug)]
enum Tri {
    Absent,
    Bool(bool),
    WrongType,
}

fn tri_text(key: &str, value: Tri) -> String {
    match value {
        Tri::Absent => String::new(),
        Tri::Bool(flag) => format!("{key} = {flag}\n"),
        Tri::WrongType => format!("{key} = 7\n"),
    }
}

const fn tri_bool(value: Tri) -> Option<bool> {
    match value {
        Tri::Bool(flag) => Some(flag),
        Tri::Absent | Tri::WrongType => None,
    }
}

#[derive(Clone, Copy, Debug)]
enum Credential {
    Absent,
    Empty,
    WrongType,
    Present,
}

fn credential_text(key: &str, value: Credential) -> String {
    match value {
        Credential::Absent => String::new(),
        Credential::Empty => format!("{key} = ''\n"),
        Credential::WrongType => format!("{key} = 7\n"),
        Credential::Present => format!("{key} = '/keys/ranki'\n"),
    }
}

const fn credential_present(value: Credential) -> bool {
    matches!(value, Credential::Present)
}

fn tri_strategy() -> impl Strategy<Value = Tri> {
    prop_oneof![
        Just(Tri::Absent),
        any::<bool>().prop_map(Tri::Bool),
        Just(Tri::WrongType),
    ]
}

fn credential_strategy() -> impl Strategy<Value = Credential> {
    prop_oneof![
        Just(Credential::Absent),
        Just(Credential::Empty),
        Just(Credential::WrongType),
        Just(Credential::Present),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn sync_section_follows_the_enable_rule_for_every_mix(
        enabled in tri_strategy(),
        auto in tri_strategy(),
        auto_alias in tri_strategy(),
        key_file in credential_strategy(),
        username in credential_strategy(),
        retries in any::<i64>(),
        backoff in any::<i64>(),
    ) {
        let mut text = String::from("[sync]\n");
        text.push_str(&tri_text("enabled", enabled));
        text.push_str(&tri_text("auto_sync", auto));
        text.push_str(&tri_text("auto", auto_alias));
        text.push_str(&credential_text("key_file", key_file));
        text.push_str(&credential_text("username", username));
        let _ = write!(text, "retries = {retries}\nbackoff_ms = {backoff}\n");
        let config = parse_config(&text);

        // The canonical key wins over its alias, as `section` resolves it.
        let declared_auto = if matches!(auto, Tri::Absent) {
            tri_bool(auto_alias)
        } else {
            tri_bool(auto)
        };
        let credential = credential_present(key_file) || credential_present(username);
        let want_enabled = match enabled {
            Tri::Absent => {
                declared_auto == Some(true)
                    || (declared_auto != Some(false) && credential)
            }
            Tri::Bool(flag) => flag,
            Tri::WrongType => false,
        };
        let want_auto = declared_auto.unwrap_or(true);
        prop_assert_eq!(config.sync.enabled, want_enabled, "{}", text);
        prop_assert_eq!(config.sync.auto_sync, want_auto, "{}", text);
        prop_assert_eq!(
            config.sync.key_file.is_some(),
            credential_present(key_file),
            "{}",
            text
        );
        prop_assert_eq!(
            config.sync.username.is_some(),
            credential_present(username),
            "{}",
            text
        );
        let want_retries = u8::try_from(retries).ok().filter(|v| *v <= 5).unwrap_or(2);
        prop_assert_eq!(config.sync.retries, want_retries, "{}", text);
        let want_backoff = u64::try_from(backoff).ok().filter(|v| *v <= 10_000).unwrap_or(1_000);
        prop_assert_eq!(config.sync.backoff_ms, want_backoff, "{}", text);
    }
}
