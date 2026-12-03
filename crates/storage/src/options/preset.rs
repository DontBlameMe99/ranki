//! Deck presets: the stored JSON object and the schema-18 protobuf.

use super::codec::flag;
use super::codec::floats;
use super::codec::number;
use super::codec::parse_json;
use super::codec::proto_u32;
use super::codec::put_bool;
use super::codec::put_u32;
use super::codec::signed;
use super::codec::text;
use super::codec::unsigned;
use super::codec::valid_f32;
use super::codec::valid_u32;
use crate::anki;
use crate::schema;
use ranki_model::DeckPreset;
use ranki_model::Id;
use ranki_model::LeechAction;
use serde_json::Value as Json;
use serde_json::json;

/// Reads one preset from schema-11 JSON.
#[must_use]
pub fn preset_from_json(
    id: Id,
    value: &Json,
    load_balancer: bool,
) -> DeckPreset {
    let mut preset = DeckPreset {
        id,
        name: text(value.get("name")).unwrap_or_else(|| "Default".into()),
        mtime_secs: value.get("mod").and_then(Json::as_i64).unwrap_or_default(),
        usn: signed(value.get("usn")).unwrap_or_default(),
        load_balancer_enabled: load_balancer,
        raw_json: serde_json::to_string(value).ok(),
        ..DeckPreset::default()
    };
    let new = value.get("new");
    let rev = value.get("rev");
    let lapse = value.get("lapse");
    preset.learning_steps = floats(new.and_then(|value| value.get("delays")));
    if preset.learning_steps.is_empty() {
        preset.learning_steps = DeckPreset::default().learning_steps;
    }
    preset.relearning_steps =
        floats(lapse.and_then(|value| value.get("delays")));
    if preset.relearning_steps.is_empty() {
        preset.relearning_steps = DeckPreset::default().relearning_steps;
    }
    let intervals = new
        .and_then(|value| value.get("ints"))
        .and_then(Json::as_array);
    preset.graduating_interval_good = intervals
        .and_then(|items| items.first())
        .and_then(|item| unsigned(Some(item)))
        .unwrap_or(1);
    preset.graduating_interval_easy = intervals
        .and_then(|items| items.get(1))
        .and_then(|item| unsigned(Some(item)))
        .unwrap_or(4);
    if let Some(ease) =
        unsigned(new.and_then(|value| value.get("initialFactor")))
    {
        preset.initial_ease =
            f32::from(u16::try_from(ease).unwrap_or(2500)) / 1000.0;
    }
    preset.hard_multiplier =
        number(rev.and_then(|value| value.get("hardFactor"))).unwrap_or(1.2);
    preset.easy_multiplier =
        number(rev.and_then(|value| value.get("ease4"))).unwrap_or(1.3);
    preset.interval_multiplier =
        number(rev.and_then(|value| value.get("ivlFct"))).unwrap_or(1.0);
    preset.lapse_multiplier =
        number(lapse.and_then(|value| value.get("mult"))).unwrap_or_default();
    preset.maximum_interval =
        unsigned(rev.and_then(|value| value.get("maxIvl"))).unwrap_or(36_500);
    preset.minimum_lapse_interval =
        unsigned(lapse.and_then(|value| value.get("minInt"))).unwrap_or(1);
    preset.new_per_day =
        unsigned(new.and_then(|value| value.get("perDay"))).unwrap_or(20);
    preset.reviews_per_day =
        unsigned(rev.and_then(|value| value.get("perDay"))).unwrap_or(200);
    preset.new_per_day_minimum =
        unsigned(value.get("newPerDayMinimum")).unwrap_or_default();
    preset.bury_new = flag(new.and_then(|value| value.get("bury")), false);
    preset.bury_reviews = flag(rev.and_then(|value| value.get("bury")), false);
    preset.bury_interday_learning =
        flag(value.get("buryInterdayLearning"), false);
    let leech_action =
        unsigned(lapse.and_then(|value| value.get("leechAction"))).unwrap_or(1);
    preset.leech_action = LeechAction::from_code(leech_action);
    preset.leech_threshold =
        unsigned(lapse.and_then(|value| value.get("leechFails"))).unwrap_or(8);
    preset.new_card_insert_order =
        match unsigned(new.and_then(|value| value.get("order"))).unwrap_or(1) {
            0 => 1,
            _ => 0,
        };
    preset.new_card_gather_priority =
        unsigned(value.get("newGatherPriority")).unwrap_or_default();
    preset.new_card_sort_order =
        unsigned(value.get("newSortOrder")).unwrap_or_default();
    preset.review_order =
        unsigned(value.get("reviewOrder")).unwrap_or_default();
    preset.new_mix = unsigned(value.get("newMix")).unwrap_or_default();
    preset.interday_learning_mix =
        unsigned(value.get("interdayLearningMix")).unwrap_or_default();
    preset.fsrs_params_4 = floats(value.get("fsrsWeights"));
    preset.fsrs_params_5 = floats(value.get("fsrsParams5"));
    preset.fsrs_params_6 = floats(value.get("fsrsParams6"));
    preset.desired_retention =
        number(value.get("desiredRetention")).unwrap_or(0.9);
    preset.historical_retention =
        number(value.get("sm2Retention")).unwrap_or(0.9);
    let easy_days = floats(value.get("easyDaysPercentages"));
    preset.easy_days_percentages = if easy_days.is_empty() {
        vec![1.0; 7]
    } else {
        easy_days
    };
    preset.param_search = text(value.get("weightSearch")).unwrap_or_default();
    preset.ignore_revlogs_before_date =
        text(value.get("ignoreRevlogsBeforeDate")).unwrap_or_default();
    preset.max_taken_secs = unsigned(value.get("maxTaken")).unwrap_or(60);
    preset.disable_autoplay = !flag(value.get("autoplay"), true);
    preset.show_timer = unsigned(value.get("timer")).unwrap_or_default() != 0;
    preset.stop_timer_on_answer = flag(value.get("stopTimerOnAnswer"), false);
    preset.seconds_to_show_question =
        number(value.get("secondsToShowQuestion")).unwrap_or_default();
    preset.seconds_to_show_answer =
        number(value.get("secondsToShowAnswer")).unwrap_or_default();
    preset.question_action =
        unsigned(value.get("questionAction")).unwrap_or_default();
    preset.answer_action =
        unsigned(value.get("answerAction")).unwrap_or_default();
    preset.wait_for_audio = flag(value.get("waitForAudio"), true);
    preset.skip_question_when_replaying_answer =
        !flag(value.get("replayq"), true);
    preset
}

/// Reads one preset from a schema-18 `deck_config.config` protobuf.
#[must_use]
pub fn preset_from_proto(
    id: Id,
    name: String,
    mtime_secs: i64,
    usn: i32,
    bytes: &[u8],
    load_balancer: bool,
) -> DeckPreset {
    let defaults = DeckPreset::default();
    let mut preset = DeckPreset {
        id,
        name,
        mtime_secs,
        usn,
        load_balancer_enabled: load_balancer,
        raw: anki::protobuf_bytes(bytes, 255).unwrap_or_default(),
        ..defaults.clone()
    };
    preset.learning_steps = protobuf_steps(bytes, 1, &defaults.learning_steps);
    preset.relearning_steps =
        protobuf_steps(bytes, 2, &defaults.relearning_steps);
    preset.fsrs_params_4 = anki::protobuf_f32s(bytes, 3);
    preset.easy_days_percentages =
        protobuf_steps(bytes, 4, &defaults.easy_days_percentages);
    preset.fsrs_params_5 = anki::protobuf_f32s(bytes, 5);
    preset.fsrs_params_6 = anki::protobuf_f32s(bytes, 6);
    preset.new_per_day = valid_u32(
        proto_u32(bytes, 9).unwrap_or(defaults.new_per_day),
        defaults.new_per_day,
        0,
        9999,
    );
    preset.reviews_per_day = valid_u32(
        proto_u32(bytes, 10).unwrap_or(defaults.reviews_per_day),
        defaults.reviews_per_day,
        0,
        9999,
    );
    preset.new_per_day_minimum = proto_u32(bytes, 35).unwrap_or_default();
    preset.initial_ease = valid_f32(
        anki::protobuf_f32(bytes, 11).unwrap_or(defaults.initial_ease),
        defaults.initial_ease,
        1.31,
        5.0,
    );
    preset.easy_multiplier = valid_f32(
        anki::protobuf_f32(bytes, 12).unwrap_or(defaults.easy_multiplier),
        defaults.easy_multiplier,
        1.0,
        5.0,
    );
    preset.hard_multiplier = valid_f32(
        anki::protobuf_f32(bytes, 13).unwrap_or(defaults.hard_multiplier),
        defaults.hard_multiplier,
        0.5,
        1.3,
    );
    preset.lapse_multiplier = valid_f32(
        anki::protobuf_f32(bytes, 14).unwrap_or(defaults.lapse_multiplier),
        defaults.lapse_multiplier,
        0.0,
        1.0,
    );
    preset.interval_multiplier = valid_f32(
        anki::protobuf_f32(bytes, 15).unwrap_or(defaults.interval_multiplier),
        defaults.interval_multiplier,
        0.5,
        2.0,
    );
    preset.maximum_interval = valid_u32(
        proto_u32(bytes, 16).unwrap_or(defaults.maximum_interval),
        defaults.maximum_interval,
        1,
        36_500,
    );
    preset.minimum_lapse_interval = valid_u32(
        proto_u32(bytes, 17).unwrap_or(defaults.minimum_lapse_interval),
        defaults.minimum_lapse_interval,
        1,
        36_500,
    );
    preset.graduating_interval_good = valid_u32(
        proto_u32(bytes, 18).unwrap_or(defaults.graduating_interval_good),
        defaults.graduating_interval_good,
        1,
        36_500,
    );
    preset.graduating_interval_easy = valid_u32(
        proto_u32(bytes, 19).unwrap_or(defaults.graduating_interval_easy),
        defaults.graduating_interval_easy,
        1,
        36_500,
    );
    preset.new_card_insert_order =
        proto_u32(bytes, 20).unwrap_or(defaults.new_card_insert_order);
    preset.new_card_gather_priority =
        proto_u32(bytes, 34).unwrap_or(defaults.new_card_gather_priority);
    preset.new_card_sort_order =
        proto_u32(bytes, 32).unwrap_or(defaults.new_card_sort_order);
    preset.new_mix = proto_u32(bytes, 30).unwrap_or(defaults.new_mix);
    preset.review_order = proto_u32(bytes, 33).unwrap_or(defaults.review_order);
    preset.interday_learning_mix =
        proto_u32(bytes, 31).unwrap_or(defaults.interday_learning_mix);
    let leech_action =
        proto_u32(bytes, 21).unwrap_or(defaults.leech_action.code());
    preset.leech_action = LeechAction::from_code(leech_action);
    preset.leech_threshold = valid_u32(
        proto_u32(bytes, 22).unwrap_or(defaults.leech_threshold),
        defaults.leech_threshold,
        1,
        9999,
    );
    preset.disable_autoplay =
        anki::protobuf_varint(bytes, 23).unwrap_or_default() != 0;
    preset.max_taken_secs = valid_u32(
        proto_u32(bytes, 24).unwrap_or(defaults.max_taken_secs),
        defaults.max_taken_secs,
        1,
        9999,
    );
    preset.show_timer =
        anki::protobuf_varint(bytes, 25).unwrap_or_default() != 0;
    preset.stop_timer_on_answer =
        anki::protobuf_varint(bytes, 38).unwrap_or_default() != 0;
    preset.seconds_to_show_question =
        anki::protobuf_f32(bytes, 41).unwrap_or_default();
    preset.seconds_to_show_answer =
        anki::protobuf_f32(bytes, 42).unwrap_or_default();
    preset.question_action =
        proto_u32(bytes, 36).unwrap_or(defaults.question_action);
    preset.answer_action =
        proto_u32(bytes, 43).unwrap_or(defaults.answer_action);
    preset.wait_for_audio =
        anki::protobuf_varint(bytes, 44).is_some_and(|value| value != 0);
    preset.skip_question_when_replaying_answer =
        anki::protobuf_varint(bytes, 26).unwrap_or_default() != 0;
    preset.bury_new = anki::protobuf_varint(bytes, 27).unwrap_or_default() != 0;
    preset.bury_reviews =
        anki::protobuf_varint(bytes, 28).unwrap_or_default() != 0;
    preset.bury_interday_learning =
        anki::protobuf_varint(bytes, 29).unwrap_or_default() != 0;
    preset.desired_retention = valid_f32(
        anki::protobuf_f32(bytes, 37).unwrap_or(defaults.desired_retention),
        defaults.desired_retention,
        0.7,
        0.99,
    );
    preset.historical_retention = valid_f32(
        anki::protobuf_f32(bytes, 40).unwrap_or(defaults.historical_retention),
        defaults.historical_retention,
        0.7,
        0.97,
    );
    preset.param_search = anki::protobuf_string(bytes, 45).unwrap_or_default();
    preset.ignore_revlogs_before_date =
        anki::protobuf_string(bytes, 46).unwrap_or_default();
    preset
}

fn protobuf_steps(bytes: &[u8], field: u32, default: &[f32]) -> Vec<f32> {
    let values = anki::protobuf_f32s(bytes, field);
    if values.is_empty() {
        default.to_vec()
    } else {
        values
    }
}

/// Encodes a preset into the schema-11 `dconf` JSON shape.
#[must_use]
pub fn preset_to_json(preset: &DeckPreset) -> Json {
    let mut entry = preset
        .raw_json
        .as_deref()
        .and_then(|json| parse_json(json, "deck config").ok())
        .unwrap_or_else(|| {
            schema::schema11_default_deck_config(preset.mtime_secs)
        });
    let Some(object) = entry.as_object_mut() else {
        return entry;
    };
    object.insert("id".into(), json!(preset.id));
    object.insert("name".into(), json!(preset.name));
    object.insert("mod".into(), json!(preset.mtime_secs));
    object.insert("usn".into(), json!(preset.usn));
    object.insert("maxTaken".into(), json!(preset.max_taken_secs));
    object.insert("autoplay".into(), json!(!preset.disable_autoplay));
    object.insert("timer".into(), json!(u32::from(preset.show_timer)));
    object.insert(
        "replayq".into(),
        json!(!preset.skip_question_when_replaying_answer),
    );
    let new = object.entry("new").or_insert_with(|| json!({}));
    if let Some(new) = new.as_object_mut() {
        new.insert("bury".into(), json!(preset.bury_new));
        new.insert("delays".into(), json!(preset.learning_steps));
        new.insert(
            "initialFactor".into(),
            json!(u32::from(f32_to_ease(preset.initial_ease))),
        );
        new.insert(
            "ints".into(),
            json!([
                preset.graduating_interval_good,
                preset.graduating_interval_easy,
                0
            ]),
        );
        new.insert(
            "order".into(),
            json!(u32::from(preset.new_card_insert_order == 0)),
        );
        new.insert("perDay".into(), json!(preset.new_per_day));
    }
    let rev = object.entry("rev").or_insert_with(|| json!({}));
    if let Some(rev) = rev.as_object_mut() {
        rev.insert("bury".into(), json!(preset.bury_reviews));
        rev.insert("ease4".into(), json!(preset.easy_multiplier));
        rev.insert("hardFactor".into(), json!(preset.hard_multiplier));
        rev.insert("ivlFct".into(), json!(preset.interval_multiplier));
        rev.insert("maxIvl".into(), json!(preset.maximum_interval));
        rev.insert("perDay".into(), json!(preset.reviews_per_day));
    }
    let lapse = object.entry("lapse").or_insert_with(|| json!({}));
    if let Some(lapse) = lapse.as_object_mut() {
        lapse.insert("delays".into(), json!(preset.relearning_steps));
        lapse.insert("leechAction".into(), json!(preset.leech_action.code()));
        lapse.insert("leechFails".into(), json!(preset.leech_threshold));
        lapse.insert("minInt".into(), json!(preset.minimum_lapse_interval));
        lapse.insert("mult".into(), json!(preset.lapse_multiplier));
    }
    object.insert("newMix".into(), json!(preset.new_mix));
    object.insert("newPerDayMinimum".into(), json!(preset.new_per_day_minimum));
    object.insert(
        "interdayLearningMix".into(),
        json!(preset.interday_learning_mix),
    );
    object.insert("reviewOrder".into(), json!(preset.review_order));
    object.insert("newSortOrder".into(), json!(preset.new_card_sort_order));
    object.insert(
        "newGatherPriority".into(),
        json!(preset.new_card_gather_priority),
    );
    object.insert(
        "buryInterdayLearning".into(),
        json!(preset.bury_interday_learning),
    );
    object.insert(
        "stopTimerOnAnswer".into(),
        json!(preset.stop_timer_on_answer),
    );
    object.insert(
        "secondsToShowQuestion".into(),
        json!(preset.seconds_to_show_question),
    );
    object.insert(
        "secondsToShowAnswer".into(),
        json!(preset.seconds_to_show_answer),
    );
    object.insert("questionAction".into(), json!(preset.question_action));
    object.insert("answerAction".into(), json!(preset.answer_action));
    object.insert("waitForAudio".into(), json!(preset.wait_for_audio));
    object.insert(
        "easyDaysPercentages".into(),
        json!(preset.easy_days_percentages),
    );
    object.insert("fsrsWeights".into(), json!(preset.fsrs_params_4));
    object.insert("fsrsParams5".into(), json!(preset.fsrs_params_5));
    object.insert("fsrsParams6".into(), json!(preset.fsrs_params_6));
    object.insert("desiredRetention".into(), json!(preset.desired_retention));
    object.insert("sm2Retention".into(), json!(preset.historical_retention));
    object.insert("weightSearch".into(), json!(preset.param_search));
    object.insert(
        "ignoreRevlogsBeforeDate".into(),
        json!(preset.ignore_revlogs_before_date),
    );
    entry
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "retention is stored as an integer percentage"
)]
pub(super) fn retention_percent(retention: f32) -> i64 {
    (f64::from(retention) * 100.0).round() as i64
}

/// Converts an Anki ease factor to the thousandths a card stores.
pub fn f32_to_ease(ease: f32) -> u16 {
    let scaled = f64::from(ease) * 1000.0;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "initial ease is stored in thousands"
    )]
    let rounded = scaled.round() as i64;
    u16::try_from(rounded).unwrap_or(2500)
}

/// Encodes a preset into the schema-18 `deck_config.config` protobuf.
#[must_use]
pub fn preset_to_proto(preset: &DeckPreset) -> Vec<u8> {
    let mut bytes = Vec::new();
    anki::put_f32s(&mut bytes, 1, &preset.learning_steps);
    anki::put_f32s(&mut bytes, 2, &preset.relearning_steps);
    anki::put_f32s(&mut bytes, 3, &preset.fsrs_params_4);
    anki::put_f32s(&mut bytes, 4, &preset.easy_days_percentages);
    anki::put_f32s(&mut bytes, 5, &preset.fsrs_params_5);
    anki::put_f32s(&mut bytes, 6, &preset.fsrs_params_6);
    put_u32(&mut bytes, 9, preset.new_per_day);
    put_u32(&mut bytes, 10, preset.reviews_per_day);
    anki::put_f32(&mut bytes, 11, preset.initial_ease);
    anki::put_f32(&mut bytes, 12, preset.easy_multiplier);
    anki::put_f32(&mut bytes, 13, preset.hard_multiplier);
    anki::put_f32(&mut bytes, 14, preset.lapse_multiplier);
    anki::put_f32(&mut bytes, 15, preset.interval_multiplier);
    put_u32(&mut bytes, 16, preset.maximum_interval);
    put_u32(&mut bytes, 17, preset.minimum_lapse_interval);
    put_u32(&mut bytes, 18, preset.graduating_interval_good);
    put_u32(&mut bytes, 19, preset.graduating_interval_easy);
    put_u32(&mut bytes, 20, preset.new_card_insert_order);
    put_u32(&mut bytes, 21, preset.leech_action.code());
    put_u32(&mut bytes, 22, preset.leech_threshold);
    put_bool(&mut bytes, 23, preset.disable_autoplay);
    put_u32(&mut bytes, 24, preset.max_taken_secs);
    put_bool(&mut bytes, 25, preset.show_timer);
    put_bool(&mut bytes, 26, preset.skip_question_when_replaying_answer);
    put_bool(&mut bytes, 27, preset.bury_new);
    put_bool(&mut bytes, 28, preset.bury_reviews);
    put_bool(&mut bytes, 29, preset.bury_interday_learning);
    put_u32(&mut bytes, 30, preset.new_mix);
    put_u32(&mut bytes, 31, preset.interday_learning_mix);
    put_u32(&mut bytes, 32, preset.new_card_sort_order);
    put_u32(&mut bytes, 33, preset.review_order);
    put_u32(&mut bytes, 34, preset.new_card_gather_priority);
    put_u32(&mut bytes, 35, preset.new_per_day_minimum);
    put_u32(&mut bytes, 36, preset.question_action);
    anki::put_f32(&mut bytes, 37, preset.desired_retention);
    put_bool(&mut bytes, 38, preset.stop_timer_on_answer);
    anki::put_f32(&mut bytes, 40, preset.historical_retention);
    anki::put_f32(&mut bytes, 41, preset.seconds_to_show_question);
    anki::put_f32(&mut bytes, 42, preset.seconds_to_show_answer);
    put_u32(&mut bytes, 43, preset.answer_action);
    put_bool(&mut bytes, 44, preset.wait_for_audio);
    anki::put_bytes(&mut bytes, 45, preset.param_search.as_bytes());
    anki::put_bytes(
        &mut bytes,
        46,
        preset.ignore_revlogs_before_date.as_bytes(),
    );
    if !preset.raw.is_empty() {
        anki::put_bytes(&mut bytes, 255, &preset.raw);
    }
    bytes
}
