#![expect(clippy::expect_used, reason = "test fixtures panic on failure")]
#![expect(
    clippy::too_many_lines,
    reason = "fixtures mirror the stored Anki shapes"
)]
//! Storage tests for Anki deck presets, effective decks, and parent creation.

use std::fs;
use std::path::Path;
use std::path::PathBuf;

use ranki_model::DeckKind;
use ranki_model::LeechAction;
use ranki_storage::Collection;
use rusqlite::Connection;
use rusqlite::params;
use serde_json::Value;
use serde_json::json;
use tempfile::TempDir;

fn fixture() -> (TempDir, PathBuf) {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("collection.anki2");
    Collection::create(&path).expect("create");
    (directory, path)
}

fn open(path: &Path) -> Connection {
    Connection::open(path).expect("open")
}

fn varint(field: u32, value: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut tag = u64::from(field).saturating_mul(8);
    while tag >= 0x80 {
        bytes.push(u8::try_from(tag & 0x7f).expect("byte") | 0x80);
        tag >>= 7;
    }
    bytes.push(u8::try_from(tag).expect("byte"));
    let mut rest = value;
    while rest >= 0x80 {
        bytes.push(u8::try_from(rest & 0x7f).expect("byte") | 0x80);
        rest >>= 7;
    }
    bytes.push(u8::try_from(rest).expect("byte"));
    bytes
}

fn f32_field(field: u32, value: f32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut tag = u64::from(field).saturating_mul(8).saturating_add(5);
    while tag >= 0x80 {
        bytes.push(u8::try_from(tag & 0x7f).expect("byte") | 0x80);
        tag >>= 7;
    }
    bytes.push(u8::try_from(tag).expect("byte"));
    bytes.extend_from_slice(&value.to_le_bytes());
    bytes
}

fn float_slice(field: u32, values: &[f32]) -> Vec<u8> {
    let mut payload = Vec::new();
    for value in values {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    nested(field, &payload)
}

fn nested(field: u32, bytes: &[u8]) -> Vec<u8> {
    let mut tag = u64::from(field).saturating_mul(8).saturating_add(2);
    let mut out = Vec::new();
    while tag >= 0x80 {
        out.push(u8::try_from(tag & 0x7f).expect("byte") | 0x80);
        tag >>= 7;
    }
    out.push(u8::try_from(tag).expect("byte"));
    let mut length = u64::try_from(bytes.len()).expect("length");
    while length >= 0x80 {
        out.push(u8::try_from(length & 0x7f).expect("byte") | 0x80);
        length >>= 7;
    }
    out.push(u8::try_from(length).expect("byte"));
    out.extend_from_slice(bytes);
    out
}

fn schema18(path: &Path) -> Connection {
    let _ = fs::remove_file(path);
    let conn = open(path);
    conn.execute_batch(
        "CREATE TABLE col (
            id INTEGER PRIMARY KEY, crt INTEGER NOT NULL, mod INTEGER NOT NULL,
            scm INTEGER NOT NULL, ver INTEGER NOT NULL, dty INTEGER NOT NULL,
            usn INTEGER NOT NULL, ls INTEGER NOT NULL, conf TEXT NOT NULL,
            models TEXT NOT NULL, decks TEXT NOT NULL, dconf TEXT NOT NULL,
            tags TEXT NOT NULL
        );
        CREATE TABLE decks (
            id INTEGER PRIMARY KEY, name TEXT NOT NULL, mtime_secs INTEGER NOT NULL,
            usn INTEGER NOT NULL, common BLOB NOT NULL, kind BLOB NOT NULL
        );
        CREATE TABLE deck_config (
            id INTEGER PRIMARY KEY, name TEXT NOT NULL, mtime_secs INTEGER NOT NULL,
            usn INTEGER NOT NULL, config BLOB NOT NULL
        );
        CREATE TABLE notes (
            id INTEGER PRIMARY KEY, guid TEXT NOT NULL, mid INTEGER NOT NULL,
            mod INTEGER NOT NULL, usn INTEGER NOT NULL, tags TEXT NOT NULL,
            flds TEXT NOT NULL, sfld INTEGER NOT NULL, csum INTEGER NOT NULL,
            flags INTEGER NOT NULL, data TEXT NOT NULL
        );",
    )
    .expect("schema");
    conn.execute(
        "INSERT INTO col VALUES (1, 0, 0, 0, 18, 0, 0, 0, ?1, ?2, ?3, ?4, '{}')",
        params![
            json!({"loadBalancerEnabled": true}).to_string(),
            json!({"77": {"id": 77, "name": "Dead"}}).to_string(),
            json!({"77": {"id": 77, "name": "Dead", "conf": 77}}).to_string(),
            json!({"77": {"id": 77, "name": "Dead"}}).to_string(),
        ],
    )
    .expect("col");
    conn
}

#[test]
fn schema11_presets_and_decks_decode_non_default_values() {
    let (_directory, path) = fixture();
    {
        let conn = open(&path);
        let config = json!({
            "id": 2,
            "name": "Strict",
            "mod": 12,
            "usn": 3,
            "maxTaken": 45,
            "autoplay": false,
            "timer": 1,
            "replayq": false,
            "new": {"bury": true, "delays": [0.5, 3.25], "initialFactor": 2650, "ints": [2, 7, 0], "order": 0, "perDay": 11},
            "rev": {"bury": true, "ease4": 2.4, "hardFactor": 1.1, "ivlFct": 1.7, "maxIvl": 999, "perDay": 33},
            "lapse": {"delays": [5.5], "leechAction": 0, "leechFails": 4, "minInt": 3, "mult": 0.6},
            "newMix": 2,
            "newPerDayMinimum": 4,
            "interdayLearningMix": 1,
            "reviewOrder": 3,
            "newSortOrder": 2,
            "newGatherPriority": 5,
            "buryInterdayLearning": true,
            "stopTimerOnAnswer": true,
            "secondsToShowQuestion": 2.5,
            "secondsToShowAnswer": 1.5,
            "questionAction": 1,
            "answerAction": 4,
            "waitForAudio": false,
            "easyDaysPercentages": [1.0, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7],
            "fsrsWeights": [4.0],
            "fsrsParams5": [5.0],
            "fsrsParams6": [6.0],
            "desiredRetention": 0.87,
            "sm2Retention": 0.85,
            "weightSearch": "search",
            "ignoreRevlogsBeforeDate": "2024-01-01",
            "futureKey": {"kept": true}
        });
        let decks = json!({
            "1": {"id": 1, "name": "Default", "conf": 1},
            "2": {"id": 2, "name": "Study", "conf": 2, "desc": "Full deck", "dyn": 0, "extendNew": 2, "extendRev": 3, "newToday": [4, 5], "revToday": [6, 7], "newLimit": 15, "reviewLimit": 60, "newLimitToday": [4, 5], "reviewLimitToday": [6, 7], "desiredRetention": 83, "md": true, "future": "kept"},
            "3": {"id": 3, "name": "Filtered", "conf": 2, "dyn": 1}
        });
        conn.execute(
            "UPDATE col SET dconf = ?1, decks = ?2 WHERE id = 1",
            params![json!({"2": config}).to_string(), decks.to_string()],
        )
        .expect("metadata");
    }
    let store = Collection::open(&path).expect("open");
    let preset = store.preset(2).expect("preset").expect("found");
    assert_eq!(preset.name, "Strict");
    assert_eq!(preset.learning_steps, [0.5, 3.25]);
    assert_eq!(preset.relearning_steps, [5.5]);
    assert_eq!(preset.graduating_interval_good, 2);
    assert_eq!(preset.graduating_interval_easy, 7);
    assert!((preset.initial_ease - 2.65).abs() < 0.001);
    assert_eq!(preset.easy_multiplier, 2.4);
    assert_eq!(preset.hard_multiplier, 1.1);
    assert_eq!(preset.interval_multiplier, 1.7);
    assert_eq!(preset.lapse_multiplier, 0.6);
    assert_eq!(preset.maximum_interval, 999);
    assert_eq!(preset.minimum_lapse_interval, 3);
    assert_eq!(preset.new_per_day, 11);
    assert_eq!(preset.reviews_per_day, 33);
    assert_eq!(preset.new_per_day_minimum, 4);
    assert!(
        preset.bury_new && preset.bury_reviews && preset.bury_interday_learning
    );
    assert_eq!(preset.leech_action, LeechAction::Suspend);
    assert_eq!(preset.leech_threshold, 4);
    assert_eq!(preset.new_card_insert_order, 1);
    assert_eq!(preset.new_card_gather_priority, 5);
    assert_eq!(preset.new_card_sort_order, 2);
    assert_eq!(preset.new_mix, 2);
    assert_eq!(preset.review_order, 3);
    assert_eq!(preset.interday_learning_mix, 1);
    assert_eq!(preset.fsrs_params(), [6.0]);
    assert_eq!(preset.desired_retention, 0.87);
    assert_eq!(preset.historical_retention, 0.85);
    assert_eq!(preset.easy_days_percentages[1], 1.2);
    assert!(!preset.wait_for_audio && preset.stop_timer_on_answer);
    assert_eq!(preset.seconds_to_show_question, 2.5);
    assert_eq!(preset.answer_action, 4);
    let decoded: Value =
        serde_json::from_str(preset.raw_json.as_deref().expect("raw config"))
            .expect("raw JSON");
    assert_eq!(decoded["futureKey"]["kept"], true);

    let decks = store.effective_decks().expect("decks");
    let study = decks.iter().find(|deck| deck.id == 2).expect("study");
    assert_eq!(study.description, "Full deck");
    assert_eq!(study.preset_id, 2);
    assert_eq!(study.overrides.extend_new, 2);
    assert_eq!(study.overrides.new_today.day, 5);
    assert_eq!(
        study.overrides.new_today.today, 0,
        "day 4 count is stale at day 6"
    );
    assert_eq!(study.overrides.new_today.limit, Some(4));
    assert_eq!(study.overrides.new_limit, Some(15));
    assert_eq!(study.overrides.review_limit, Some(60));
    assert_eq!(
        study.common.new_studied, 0,
        "an earlier-day count is not current"
    );
    assert_eq!(study.common.last_day_studied, 6);
    assert!(study.markdown_description);
    assert!((study.desired_retention(&preset) - 0.83).abs() < 0.001);
    let raw: Value =
        serde_json::from_str(study.raw_json.as_deref().expect("raw"))
            .expect("raw deck");
    assert_eq!(raw["future"], "kept");
    let filtered = decks.iter().find(|deck| deck.id == 3).expect("filtered");
    assert_eq!(filtered.kind, DeckKind::Filtered);
}

#[test]
fn schema18_ignores_nonempty_json_and_decodes_proto_defaults() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("collection.anki2");
    let conn = schema18(&path);
    let mut config = varint(9, 42);
    config.extend(varint(10, 175));
    config.extend(f32_field(11, 2.7));
    config.extend(float_slice(1, &[0.25, 2.5]));
    config.extend(float_slice(2, &[7.5]));
    config.extend(float_slice(6, &[6.0, 6.5]));
    config.extend(varint(18, 3));
    config.extend(varint(19, 8));
    config.extend(varint(21, 0));
    config.extend(f32_field(37, 0.88));
    config.extend(nested(255, b"future"));
    conn.execute(
        "INSERT INTO deck_config VALUES (2, 'Strict', 5, 2, ?1), (3, 'Empty', 0, 0, ?2)",
        params![config, Vec::<u8>::new()],
    )
    .expect("config rows");

    let mut normal = varint(1, 2);
    normal.extend(nested(4, b"Proto description"));
    normal.extend(varint(7, 12));
    normal.extend(f32_field(10, 0.83));
    let mut common = varint(2, 1);
    common.extend(varint(3, 40));
    common.extend(varint(4, 5));
    common.extend(nested(255, b"common-extra"));
    let mut kind = nested(1, &normal);
    let filtered = nested(2, b"filtered");
    kind.extend(nested(2, &filtered));
    conn.execute(
        "INSERT INTO decks VALUES (2, 'Study', 5, 2, ?1, ?2), (3, 'Filtered\u{001f}Deck', 0, 0, x'', ?3)",
        params![common, nested(1, &normal), nested(2, &filtered)],
    )
    .expect("deck rows");
    drop(conn);

    let store = Collection::open(&path).expect("open");
    let presets = store.presets().expect("presets");
    assert_eq!(presets.len(), 2, "dead JSON must not become presets");
    let strict = presets
        .iter()
        .find(|preset| preset.id == 2)
        .expect("strict");
    assert_eq!(strict.learning_steps, [0.25, 2.5]);
    assert_eq!(strict.relearning_steps, [7.5]);
    assert_eq!(strict.fsrs_params(), [6.0, 6.5]);
    assert_eq!(strict.new_per_day, 42);
    assert_eq!(strict.reviews_per_day, 175);
    assert!((strict.initial_ease - 2.7).abs() < 0.001);
    assert_eq!(strict.graduating_interval_good, 3);
    assert_eq!(strict.leech_action, LeechAction::Suspend);
    assert_eq!(strict.desired_retention, 0.88);
    assert_eq!(strict.raw, b"future");

    let empty = presets.iter().find(|preset| preset.id == 3).expect("empty");
    assert_eq!(empty.learning_steps, [1.0, 10.0]);
    assert_eq!(empty.relearning_steps, [10.0]);
    assert_eq!(empty.initial_ease, 2.5);
    assert_eq!(empty.easy_days_percentages, [1.0; 7]);
    assert_eq!(empty.leech_action, LeechAction::TagOnly);

    let decks = store.effective_decks().expect("decks");
    let study = decks.iter().find(|deck| deck.id == 2).expect("study");
    assert_eq!(study.description, "Proto description");
    assert_eq!(study.preset_id, 2);
    assert_eq!(study.overrides.new_limit, Some(12));
    assert_eq!(study.desired_retention(strict), 0.83);
    assert_eq!(study.common.last_day_studied, 40);
    assert_eq!(study.common.new_studied, 5);
    assert_eq!(study.raw_common, b"common-extra");
    let filtered = decks.iter().find(|deck| deck.id == 3).expect("filtered");
    assert_eq!(filtered.name, "Filtered::Deck");
    assert_eq!(filtered.kind, DeckKind::Filtered);

    let mut changed = strict.clone();
    changed.new_per_day = 77;
    changed.fsrs_params_6 = vec![6.25];
    store.write_preset(&changed).expect("write preset");
    let reread = store.preset(2).expect("preset").expect("found");
    assert_eq!(reread.new_per_day, 77);
    assert_eq!(reread.fsrs_params(), [6.25]);
    assert_eq!(reread.raw, b"future");

    let mut changed = study.clone();
    changed.description = "Edited".into();
    changed.overrides.review_limit = Some(31);
    store.write_deck(&changed).expect("write deck");
    let reread = store.effective_decks().expect("decks");
    let study = reread.iter().find(|deck| deck.id == 2).expect("study");
    assert_eq!(study.description, "Edited");
    assert_eq!(study.overrides.review_limit, Some(31));

    let conn = open(&path);
    let json: String = conn
        .query_row("SELECT dconf FROM col WHERE id = 1", [], |row| row.get(0))
        .expect("dead JSON");
    assert_eq!(
        serde_json::from_str::<Value>(&json).expect("JSON")["77"]["name"],
        "Dead"
    );
    {
        // Future fields in preset, deck common, kind, and filtered configs
        // survive edits, and large values read back unclamped.
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let conn = schema18(&path);
        let future_varint = varint(47, 12345);
        let future_bytes = nested(48, b"future-preset");
        let mut config = varint(9, 20_000);
        config.extend(varint(16, 100_000));
        config.extend(f32_field(37, 0.5));
        config.extend(nested(255, b"other"));
        config.extend(&future_varint);
        config.extend(&future_bytes);
        conn.execute(
            "INSERT INTO deck_config VALUES (2, 'Strict', 5, 2, ?1)",
            params![config],
        )
        .expect("config row");
        let future_common = varint(8, 9);
        let mut common = varint(3, 40);
        common.extend(&future_common);
        common.extend(nested(255, b"common-other"));
        let future_normal = varint(11, 7);
        let future_kind = varint(3, 5);
        let mut normal = varint(1, 2);
        normal.extend(&future_normal);
        let mut kind = nested(1, &normal);
        kind.extend(&future_kind);
        conn.execute(
            "INSERT INTO decks VALUES (2, 'Study', 5, 2, ?1, ?2)",
            params![common, kind],
        )
        .expect("deck row");
        let future_filtered = varint(8, 42);
        let mut filtered_message = varint(1, 1);
        filtered_message.extend(&future_filtered);
        conn.execute(
            "INSERT INTO decks VALUES (3, 'Filtered', 5, 2, x'', ?1)",
            params![nested(2, &filtered_message)],
        )
        .expect("filtered deck row");
        drop(conn);
        let store = Collection::open(&path).expect("open");
        let mut preset = store.preset(2).expect("preset").expect("found");
        assert_eq!(preset.new_per_day, 20_000);
        assert_eq!(preset.maximum_interval, 100_000);
        assert!((preset.desired_retention - 0.5).abs() < 0.001);
        preset.new_per_day = 77;
        store.write_preset(&preset).expect("write preset");
        let mut deck = store
            .effective_decks()
            .expect("decks")
            .into_iter()
            .find(|deck| deck.id == 2)
            .expect("study");
        deck.description = "Edited".into();
        store.write_deck(&deck).expect("write deck");
        let mut filtered_deck = store
            .effective_decks()
            .expect("decks")
            .into_iter()
            .find(|deck| deck.id == 3)
            .expect("filtered deck");
        filtered_deck
            .filtered
            .as_mut()
            .expect("filtered config")
            .preview_good_secs = 9;
        store
            .write_deck(&filtered_deck)
            .expect("write filtered deck");
        let preset = store.preset(2).expect("preset").expect("found");
        assert_eq!(preset.new_per_day, 77);
        assert_eq!(preset.maximum_interval, 100_000);
        assert!((preset.desired_retention - 0.5).abs() < 0.001);
        assert_eq!(preset.raw, b"other");
        let conn = open(&path);
        let rewritten: Vec<u8> = conn
            .query_row(
                "SELECT config FROM deck_config WHERE id = 2",
                [],
                |row| row.get(0),
            )
            .expect("config blob");
        assert!(
            rewritten
                .windows(future_varint.len())
                .any(|chunk| chunk == future_varint),
            "future preset varint field must survive the edit"
        );
        assert!(
            rewritten
                .windows(future_bytes.len())
                .any(|chunk| chunk == future_bytes),
            "future preset bytes field must survive the edit"
        );
        let (rewritten_common, rewritten_kind): (Vec<u8>, Vec<u8>) = conn
            .query_row(
                "SELECT common, kind FROM decks WHERE id = 2",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("deck blobs");
        assert!(
            rewritten_common
                .windows(future_common.len())
                .any(|chunk| chunk == future_common),
            "future common field must survive the edit"
        );
        assert!(
            rewritten_kind
                .windows(future_normal.len())
                .any(|chunk| chunk == future_normal),
            "future normal field must survive the edit"
        );
        assert!(
            rewritten_kind
                .windows(future_kind.len())
                .any(|chunk| chunk == future_kind),
            "future kind field must survive the edit"
        );
        let rewritten_filtered: Vec<u8> = conn
            .query_row("SELECT kind FROM decks WHERE id = 3", [], |row| {
                row.get(0)
            })
            .expect("filtered kind blob");
        assert!(
            rewritten_filtered
                .windows(future_filtered.len())
                .any(|chunk| chunk == future_filtered),
            "future filtered field must survive the edit"
        );
    }
}
