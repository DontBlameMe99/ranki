use super::codec::flag;
use super::codec::floats;
use super::codec::number;
use super::codec::parse_json;
use super::codec::put_bool;
use super::codec::put_u32;
use super::codec::signed;
use super::codec::text;
use super::codec::unsigned;
use crate::anki;
use crate::anki::proto_u32;
use crate::schema;
use ranki_model::DeckPreset;
use ranki_model::Id;
use ranki_model::LeechAction;
use ranki_model::num::i64_from_f64_saturating;
use serde_json::Value as Json;
use serde_json::json;

#[must_use]
pub fn preset_from_json(id: Id, value: &Json) -> DeckPreset {
    let defaults = DeckPreset::default();
    let mut preset = DeckPreset {
        id,
        name: text(value.get("name")).unwrap_or_else(|| "Default".into()),
        mtime_secs: value.get("mod").and_then(Json::as_i64).unwrap_or_default(),
        usn: signed(value.get("usn")).unwrap_or_default(),
        raw_json: serde_json::to_string(value).ok(),
        ..defaults.clone()
    };
    let new_group = value.get("new");
    let rev_group = value.get("rev");
    let lapse_group = value.get("lapse");
    apply_json_new(&mut preset, new_group, &defaults);
    apply_json_rev(&mut preset, rev_group, &defaults);
    apply_json_lapse(&mut preset, lapse_group, &defaults);
    apply_json_behavior(&mut preset, value);
    preset
}

fn parse_json_steps(value: Option<&Json>, default: &[f32]) -> Vec<f32> {
    let steps = floats(value);
    if steps.is_empty() {
        default.to_vec()
    } else {
        steps
    }
}

fn apply_json_new(
    preset: &mut DeckPreset,
    group: Option<&Json>,
    defaults: &DeckPreset,
) {
    preset.learning_steps = parse_json_steps(
        group.and_then(|value| value.get("delays")),
        &defaults.learning_steps,
    );
    let intervals = group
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
        unsigned(group.and_then(|value| value.get("initialFactor")))
    {
        preset.initial_ease =
            f32::from(u16::try_from(ease).unwrap_or(2500)) / 1000.0;
    }
    preset.new_per_day =
        unsigned(group.and_then(|value| value.get("perDay"))).unwrap_or(20);
    preset.bury_new = flag(group.and_then(|value| value.get("bury")), false);
    preset.new_card_insert_order =
        match unsigned(group.and_then(|value| value.get("order"))).unwrap_or(1)
        {
            0 => 1,
            _ => 0,
        };
}

fn apply_json_rev(
    preset: &mut DeckPreset,
    group: Option<&Json>,
    defaults: &DeckPreset,
) {
    preset.hard_multiplier =
        number(group.and_then(|value| value.get("hardFactor")))
            .unwrap_or(defaults.hard_multiplier);
    preset.easy_multiplier = number(group.and_then(|value| value.get("ease4")))
        .unwrap_or(defaults.easy_multiplier);
    preset.interval_multiplier =
        number(group.and_then(|value| value.get("ivlFct")))
            .unwrap_or(defaults.interval_multiplier);
    preset.maximum_interval =
        unsigned(group.and_then(|value| value.get("maxIvl"))).unwrap_or(36_500);
    preset.reviews_per_day =
        unsigned(group.and_then(|value| value.get("perDay"))).unwrap_or(200);
    preset.bury_reviews =
        flag(group.and_then(|value| value.get("bury")), false);
}

fn apply_json_lapse(
    preset: &mut DeckPreset,
    group: Option<&Json>,
    defaults: &DeckPreset,
) {
    preset.relearning_steps = parse_json_steps(
        group.and_then(|value| value.get("delays")),
        &defaults.relearning_steps,
    );
    preset.lapse_multiplier =
        number(group.and_then(|value| value.get("mult"))).unwrap_or_default();
    preset.minimum_lapse_interval =
        unsigned(group.and_then(|value| value.get("minInt"))).unwrap_or(1);
    let leech_action =
        unsigned(group.and_then(|value| value.get("leechAction"))).unwrap_or(1);
    preset.leech_action = LeechAction::from_code(leech_action);
    preset.leech_threshold =
        unsigned(group.and_then(|value| value.get("leechFails"))).unwrap_or(8);
}

fn apply_json_behavior(preset: &mut DeckPreset, value: &Json) {
    preset.new_per_day_minimum =
        unsigned(value.get("newPerDayMinimum")).unwrap_or_default();
    preset.bury_interday_learning =
        flag(value.get("buryInterdayLearning"), false);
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
}

pub struct StoredPreset<'a> {
    pub id: Id,
    pub name: String,
    pub mtime_secs: i64,
    pub usn: i32,
    pub bytes: &'a [u8],
}

impl StoredPreset<'_> {
    #[must_use]
    pub fn decode(self) -> DeckPreset {
        let defaults = DeckPreset::default();
        // Values stay as Anki wrote them: clamping here would write Ranki's defaults over values a newer Anki set.
        // Range checks belong to the consuming scheduler; non-finite floats fall back because no scheduler can use them.
        let mut preset = DeckPreset {
            id: self.id,
            name: self.name.clone(),
            mtime_secs: self.mtime_secs,
            usn: self.usn,
            raw: anki::protobuf_bytes(self.bytes, 255).unwrap_or_default(),
            unknown_fields: anki::protobuf_unknown_fields(
                self.bytes,
                KNOWN_PRESET_FIELDS,
            ),
            ..defaults.clone()
        };
        apply_proto_schedule(&mut preset, &defaults, self.bytes);
        apply_proto_behavior(&mut preset, &defaults, self.bytes);
        preset
    }
}

#[must_use]
pub fn preset_from_proto(record: StoredPreset<'_>) -> DeckPreset {
    record.decode()
}

fn apply_proto_schedule(
    preset: &mut DeckPreset,
    defaults: &DeckPreset,
    bytes: &[u8],
) {
    preset.learning_steps = protobuf_steps(bytes, 1, &defaults.learning_steps);
    preset.relearning_steps =
        protobuf_steps(bytes, 2, &defaults.relearning_steps);
    preset.fsrs_params_4 = anki::protobuf_f32s(bytes, 3);
    preset.easy_days_percentages =
        protobuf_steps(bytes, 4, &defaults.easy_days_percentages);
    preset.fsrs_params_5 = anki::protobuf_f32s(bytes, 5);
    preset.fsrs_params_6 = anki::protobuf_f32s(bytes, 6);
    preset.new_per_day = proto_u32(bytes, 9).unwrap_or(defaults.new_per_day);
    preset.reviews_per_day =
        proto_u32(bytes, 10).unwrap_or(defaults.reviews_per_day);
    preset.new_per_day_minimum = proto_u32(bytes, 35).unwrap_or_default();
    preset.initial_ease = finite_or(
        anki::protobuf_f32(bytes, 11).unwrap_or(defaults.initial_ease),
        defaults.initial_ease,
    );
    preset.easy_multiplier = finite_or(
        anki::protobuf_f32(bytes, 12).unwrap_or(defaults.easy_multiplier),
        defaults.easy_multiplier,
    );
    preset.hard_multiplier = finite_or(
        anki::protobuf_f32(bytes, 13).unwrap_or(defaults.hard_multiplier),
        defaults.hard_multiplier,
    );
    preset.lapse_multiplier = finite_or(
        anki::protobuf_f32(bytes, 14).unwrap_or(defaults.lapse_multiplier),
        defaults.lapse_multiplier,
    );
    preset.interval_multiplier = finite_or(
        anki::protobuf_f32(bytes, 15).unwrap_or(defaults.interval_multiplier),
        defaults.interval_multiplier,
    );
    preset.maximum_interval =
        proto_u32(bytes, 16).unwrap_or(defaults.maximum_interval);
    preset.minimum_lapse_interval =
        proto_u32(bytes, 17).unwrap_or(defaults.minimum_lapse_interval);
    preset.graduating_interval_good =
        proto_u32(bytes, 18).unwrap_or(defaults.graduating_interval_good);
    preset.graduating_interval_easy =
        proto_u32(bytes, 19).unwrap_or(defaults.graduating_interval_easy);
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
    let default_leech_code = defaults.leech_action.code();
    let leech_action = proto_u32(bytes, 21).unwrap_or(default_leech_code);
    preset.leech_action = LeechAction::from_code(leech_action);
    preset.leech_threshold =
        proto_u32(bytes, 22).unwrap_or(defaults.leech_threshold);
}

fn apply_proto_behavior(
    preset: &mut DeckPreset,
    defaults: &DeckPreset,
    bytes: &[u8],
) {
    preset.disable_autoplay =
        anki::protobuf_varint(bytes, 23).unwrap_or_default() != 0;
    preset.max_taken_secs =
        proto_u32(bytes, 24).unwrap_or(defaults.max_taken_secs);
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
    preset.desired_retention = finite_or(
        anki::protobuf_f32(bytes, 37).unwrap_or(defaults.desired_retention),
        defaults.desired_retention,
    );
    preset.historical_retention = finite_or(
        anki::protobuf_f32(bytes, 40).unwrap_or(defaults.historical_retention),
        defaults.historical_retention,
    );
    preset.param_search = anki::protobuf_string(bytes, 45).unwrap_or_default();
    preset.ignore_revlogs_before_date =
        anki::protobuf_string(bytes, 46).unwrap_or_default();
}

const KNOWN_PRESET_FIELDS: &[u32] = &[
    1, 2, 3, 4, 5, 6, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
    23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 40, 41, 42,
    43, 44, 45, 46,
];

const fn finite_or(value: f32, default: f32) -> f32 {
    if value.is_finite() { value } else { default }
}

fn protobuf_steps(bytes: &[u8], field: u32, default: &[f32]) -> Vec<f32> {
    let values = anki::protobuf_f32s(bytes, field);
    if values.is_empty() {
        default.to_vec()
    } else {
        values
    }
}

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
    apply_json_identity(object, preset);
    apply_json_new_group(object, preset);
    apply_json_rev_group(object, preset);
    apply_json_lapse_group(object, preset);
    apply_json_behavior_group(object, preset);
    entry
}

fn apply_json_identity(
    object: &mut serde_json::Map<String, Json>,
    preset: &DeckPreset,
) {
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
}

fn apply_json_new_group(
    object: &mut serde_json::Map<String, Json>,
    preset: &DeckPreset,
) {
    let new_entry = object.entry("new").or_insert_with(|| json!({}));
    if let Some(new_object) = new_entry.as_object_mut() {
        new_object.insert("bury".into(), json!(preset.bury_new));
        new_object.insert("delays".into(), json!(preset.learning_steps));
        new_object.insert(
            "initialFactor".into(),
            json!(u32::from(f32_to_ease(preset.initial_ease))),
        );
        new_object.insert(
            "ints".into(),
            json!([
                preset.graduating_interval_good,
                preset.graduating_interval_easy,
                0
            ]),
        );
        new_object.insert(
            "order".into(),
            json!(u32::from(preset.new_card_insert_order == 0)),
        );
        new_object.insert("perDay".into(), json!(preset.new_per_day));
    }
}

fn apply_json_rev_group(
    object: &mut serde_json::Map<String, Json>,
    preset: &DeckPreset,
) {
    let rev_entry = object.entry("rev").or_insert_with(|| json!({}));
    if let Some(rev_object) = rev_entry.as_object_mut() {
        rev_object.insert("bury".into(), json!(preset.bury_reviews));
        rev_object.insert("ease4".into(), json!(preset.easy_multiplier));
        rev_object.insert("hardFactor".into(), json!(preset.hard_multiplier));
        rev_object.insert("ivlFct".into(), json!(preset.interval_multiplier));
        rev_object.insert("maxIvl".into(), json!(preset.maximum_interval));
        rev_object.insert("perDay".into(), json!(preset.reviews_per_day));
    }
}

fn apply_json_lapse_group(
    object: &mut serde_json::Map<String, Json>,
    preset: &DeckPreset,
) {
    let lapse_entry = object.entry("lapse").or_insert_with(|| json!({}));
    if let Some(lapse_object) = lapse_entry.as_object_mut() {
        lapse_object.insert("delays".into(), json!(preset.relearning_steps));
        lapse_object
            .insert("leechAction".into(), json!(preset.leech_action.code()));
        lapse_object.insert("leechFails".into(), json!(preset.leech_threshold));
        lapse_object
            .insert("minInt".into(), json!(preset.minimum_lapse_interval));
        lapse_object.insert("mult".into(), json!(preset.lapse_multiplier));
    }
}

fn apply_json_behavior_group(
    object: &mut serde_json::Map<String, Json>,
    preset: &DeckPreset,
) {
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
}

pub(super) fn retention_percent(retention: f32) -> i64 {
    i64_from_f64_saturating((f64::from(retention) * 100.0).round())
}

pub fn f32_to_ease(ease: f32) -> u16 {
    let scaled = f64::from(ease) * 1000.0;
    let rounded = i64_from_f64_saturating(scaled.round());
    u16::try_from(rounded).unwrap_or(2500)
}

#[must_use]
pub fn preset_to_proto(preset: &DeckPreset) -> Vec<u8> {
    let mut bytes = Vec::new();
    put_proto_schedule(&mut bytes, preset);
    put_proto_behavior(&mut bytes, preset);
    bytes.extend_from_slice(&preset.unknown_fields);
    if !preset.raw.is_empty() {
        anki::put_bytes(&mut bytes, 255, &preset.raw);
    }
    bytes
}

fn put_proto_schedule(bytes: &mut Vec<u8>, preset: &DeckPreset) {
    anki::put_f32s(bytes, 1, &preset.learning_steps);
    anki::put_f32s(bytes, 2, &preset.relearning_steps);
    anki::put_f32s(bytes, 3, &preset.fsrs_params_4);
    anki::put_f32s(bytes, 4, &preset.easy_days_percentages);
    anki::put_f32s(bytes, 5, &preset.fsrs_params_5);
    anki::put_f32s(bytes, 6, &preset.fsrs_params_6);
    put_u32(bytes, 9, preset.new_per_day);
    put_u32(bytes, 10, preset.reviews_per_day);
    anki::put_f32(bytes, 11, preset.initial_ease);
    anki::put_f32(bytes, 12, preset.easy_multiplier);
    anki::put_f32(bytes, 13, preset.hard_multiplier);
    anki::put_f32(bytes, 14, preset.lapse_multiplier);
    anki::put_f32(bytes, 15, preset.interval_multiplier);
    put_u32(bytes, 16, preset.maximum_interval);
    put_u32(bytes, 17, preset.minimum_lapse_interval);
    put_u32(bytes, 18, preset.graduating_interval_good);
    put_u32(bytes, 19, preset.graduating_interval_easy);
    put_u32(bytes, 20, preset.new_card_insert_order);
    put_u32(bytes, 21, preset.leech_action.code());
    put_u32(bytes, 22, preset.leech_threshold);
    put_u32(bytes, 30, preset.new_mix);
    put_u32(bytes, 31, preset.interday_learning_mix);
    put_u32(bytes, 32, preset.new_card_sort_order);
    put_u32(bytes, 33, preset.review_order);
    put_u32(bytes, 34, preset.new_card_gather_priority);
    put_u32(bytes, 35, preset.new_per_day_minimum);
    put_u32(bytes, 36, preset.question_action);
    anki::put_f32(bytes, 37, preset.desired_retention);
    anki::put_f32(bytes, 40, preset.historical_retention);
    anki::put_f32(bytes, 41, preset.seconds_to_show_question);
    anki::put_f32(bytes, 42, preset.seconds_to_show_answer);
    put_u32(bytes, 43, preset.answer_action);
}

fn put_proto_behavior(bytes: &mut Vec<u8>, preset: &DeckPreset) {
    put_bool(bytes, 23, preset.disable_autoplay);
    put_u32(bytes, 24, preset.max_taken_secs);
    put_bool(bytes, 25, preset.show_timer);
    put_bool(bytes, 26, preset.skip_question_when_replaying_answer);
    put_bool(bytes, 27, preset.bury_new);
    put_bool(bytes, 28, preset.bury_reviews);
    put_bool(bytes, 29, preset.bury_interday_learning);
    put_bool(bytes, 38, preset.stop_timer_on_answer);
    put_bool(bytes, 44, preset.wait_for_audio);
    anki::put_bytes(bytes, 45, preset.param_search.as_bytes());
    anki::put_bytes(bytes, 46, preset.ignore_revlogs_before_date.as_bytes());
}
