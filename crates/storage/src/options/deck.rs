use super::codec::i32_from_u32;
use super::codec::pair;
use super::codec::parse_json;
use super::codec::proto_i32;
use super::codec::put_bool;
use super::codec::put_i32;
use super::codec::put_u32;
use super::codec::text;
use super::codec::u32_from_i32;
use super::codec::unsigned;
use super::preset::retention_percent;
use crate::anki;
use crate::anki::proto_i64;
use crate::anki::proto_u32;
use ranki_model::DayLimit;
use ranki_model::DeckCommon;
use ranki_model::DeckKind;
use ranki_model::DeckOverrides;
use ranki_model::EffectiveDeck;
use ranki_model::FilteredDeck;
use ranki_model::FilteredOrder;
use ranki_model::FilteredSearchTerm;
use ranki_model::Id;
use serde_json::Map;
use serde_json::Value as Json;
use serde_json::json;

#[derive(Clone, Copy)]
struct DayCounts {
    day: u32,
    new: u32,
    review: u32,
    learning: u32,
    time: u32,
}

fn json_day_counts(value: &Json) -> DayCounts {
    let (new_day, new_amount) = pair(value.get("newToday"));
    let (review_day, review_amount) = pair(value.get("revToday"));
    let (learning_day, learning_amount) = pair(value.get("lrnToday"));
    let (time_day, time_amount) = pair(value.get("timeToday"));
    let day = new_day.max(review_day).max(learning_day).max(time_day);
    DayCounts {
        day,
        new: active_amount(new_day, new_amount, day),
        review: active_amount(review_day, review_amount, day),
        learning: active_amount(learning_day, learning_amount, day),
        time: active_amount(time_day, time_amount, day),
    }
}

const fn active_amount(entry_day: u32, amount: u32, combined: u32) -> u32 {
    if entry_day == combined { amount } else { 0 }
}

fn json_desired_retention(value: &Json) -> Option<f32> {
    unsigned(value.get("desiredRetention"))
        .map(|percent| f32::from(u16::try_from(percent).unwrap_or(90)) / 100.0)
}

fn json_deck_common(value: &Json, counts: DayCounts) -> DeckCommon {
    DeckCommon {
        last_day_studied: counts.day,
        new_studied: i32_from_u32(counts.new),
        review_studied: i32_from_u32(counts.review),
        learning_studied: i32_from_u32(counts.learning),
        milliseconds_studied: i32_from_u32(counts.time),
        study_collapsed: value
            .get("collapsed")
            .and_then(Json::as_bool)
            .unwrap_or_default(),
        browser_collapsed: value
            .get("browserCollapsed")
            .and_then(Json::as_bool)
            .unwrap_or_default(),
    }
}

fn json_deck_overrides(value: &Json, counts: DayCounts) -> DeckOverrides {
    DeckOverrides {
        new_limit: unsigned(value.get("newLimit")),
        review_limit: unsigned(value.get("reviewLimit")),
        desired_retention: json_desired_retention(value),
        extend_new: unsigned(value.get("extendNew")).unwrap_or_default(),
        extend_review: unsigned(value.get("extendRev")).unwrap_or_default(),
        new_today: json_day_limit(
            value.get("newLimitToday"),
            counts.day,
            counts.new,
        ),
        review_today: json_day_limit(
            value.get("reviewLimitToday"),
            counts.day,
            counts.review,
        ),
    }
}

#[must_use]
pub fn deck_from_json(id: Id, value: &Json) -> EffectiveDeck {
    let dynamic = value.get("dyn").and_then(Json::as_i64).unwrap_or_default();
    let counts = json_day_counts(value);
    let filtered = (dynamic == 1).then(|| filtered_from_json(value));
    EffectiveDeck {
        id,
        name: text(value.get("name")).unwrap_or_default(),
        description: text(value.get("desc")).unwrap_or_default(),
        kind: DeckKind::from_code(i32::try_from(dynamic).unwrap_or_default()),
        preset_id: value.get("conf").and_then(Json::as_i64).unwrap_or(1),
        common: json_deck_common(value, counts),
        overrides: json_deck_overrides(value, counts),
        markdown_description: value
            .get("md")
            .and_then(Json::as_bool)
            .unwrap_or_default(),
        raw_json: serde_json::to_string(value).ok(),
        raw_common: Vec::new(),
        unknown_common_fields: Vec::new(),
        unknown_normal_fields: Vec::new(),
        unknown_kind_fields: Vec::new(),
        raw_kind: None,
        filtered,
    }
}

fn filtered_from_json(value: &Json) -> FilteredDeck {
    let reschedule = match value.get("resched") {
        Some(Json::Bool(flag)) => *flag,
        other => other.and_then(Json::as_i64).unwrap_or_default() != 0,
    };
    let terms =
        value
            .get("terms")
            .and_then(Json::as_array)
            .map_or_default(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| entry.as_array())
                    .map(|entry| filtered_term_from_json(entry))
                    .collect()
            });
    FilteredDeck {
        reschedule,
        terms,
        preview_again_secs: unsigned(value.get("previewAgainSecs"))
            .unwrap_or_default(),
        preview_hard_secs: unsigned(value.get("previewHardSecs"))
            .unwrap_or_default(),
        preview_good_secs: unsigned(value.get("previewGoodSecs"))
            .unwrap_or_default(),
        unknown_fields: Vec::new(),
    }
}

fn filtered_term_from_json(entry: &[Json]) -> FilteredSearchTerm {
    FilteredSearchTerm {
        limit: entry
            .first()
            .and_then(Json::as_u64)
            .and_then(|limit| u32::try_from(limit).ok())
            .unwrap_or_default(),
        search: entry
            .get(1)
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_owned(),
        order: FilteredOrder::from_code(
            entry
                .get(2)
                .and_then(Json::as_i64)
                .and_then(|code| i32::try_from(code).ok())
                .unwrap_or_default(),
        ),
    }
}

fn filtered_from_proto(bytes: &[u8]) -> FilteredDeck {
    FilteredDeck {
        reschedule: anki::protobuf_varint(bytes, 1).unwrap_or_default() != 0,
        terms: anki::protobuf_messages(bytes, 2)
            .into_iter()
            .map(|term| FilteredSearchTerm {
                search: anki::protobuf_string(&term, 1).unwrap_or_default(),
                limit: proto_u32(&term, 2).unwrap_or_default(),
                order: FilteredOrder::from_code(
                    i32::try_from(
                        anki::protobuf_varint(&term, 3).unwrap_or_default(),
                    )
                    .unwrap_or_default(),
                ),
            })
            .collect(),
        preview_again_secs: proto_u32(bytes, 7).unwrap_or_default(),
        preview_hard_secs: proto_u32(bytes, 5).unwrap_or_default(),
        preview_good_secs: proto_u32(bytes, 6).unwrap_or_default(),
        unknown_fields: anki::protobuf_unknown_fields(bytes, &[1, 2, 5, 6, 7]),
    }
}

fn filtered_to_proto(filtered: &FilteredDeck) -> Vec<u8> {
    let mut bytes = Vec::new();
    if filtered.reschedule {
        anki::put_varint(&mut bytes, 1, 1);
    }
    for term in &filtered.terms {
        let mut message = Vec::new();
        fill_filtered_term(&mut message, term);
        anki::put_bytes(&mut bytes, 2, &message);
    }
    put_optional_u32(&mut bytes, 5, filtered.preview_hard_secs);
    put_optional_u32(&mut bytes, 6, filtered.preview_good_secs);
    put_optional_u32(&mut bytes, 7, filtered.preview_again_secs);
    bytes.extend_from_slice(&filtered.unknown_fields);
    bytes
}

fn fill_filtered_term(message: &mut Vec<u8>, term: &FilteredSearchTerm) {
    if !term.search.is_empty() {
        anki::put_bytes(message, 1, term.search.as_bytes());
    }
    if term.limit != 0 {
        put_u32(message, 2, term.limit);
    }
    if term.order != FilteredOrder::default() {
        anki::put_varint(
            message,
            3,
            u64::try_from(term.order.code()).unwrap_or_default(),
        );
    }
}

fn put_optional_u32(bytes: &mut Vec<u8>, field: u32, value: u32) {
    if value != 0 {
        put_u32(bytes, field, value);
    }
}

pub struct StoredDeck<'a> {
    pub id: Id,
    pub name: &'a str,
    pub common: &'a [u8],
    pub kind: &'a [u8],
}

impl StoredDeck<'_> {
    #[must_use]
    pub fn decode(self) -> EffectiveDeck {
        let normal_bytes = anki::protobuf_bytes(self.kind, 1);
        let filtered = anki::protobuf_bytes(self.kind, 2);
        let filtered_kind = filtered.is_some();
        let mut deck = EffectiveDeck {
            id: self.id,
            name: anki::decode_deck_name(self.name),
            kind: if filtered_kind {
                DeckKind::Filtered
            } else {
                DeckKind::Normal
            },
            raw_common: anki::protobuf_bytes(self.common, 255)
                .unwrap_or_default(),
            unknown_common_fields: anki::protobuf_unknown_fields(
                self.common,
                &[1, 2, 3, 4, 5, 6, 7],
            ),
            unknown_kind_fields: anki::protobuf_unknown_fields(
                self.kind,
                &[1, 2],
            ),
            filtered: filtered.as_deref().map(filtered_from_proto),
            raw_kind: filtered,
            ..EffectiveDeck::default()
        };
        deck.common = common_from_proto(self.common);
        if let Some(normal) = normal_bytes.as_deref() {
            apply_normal_proto(&mut deck, normal);
        }
        deck
    }
}

#[must_use]
pub fn deck_from_proto(record: StoredDeck<'_>) -> EffectiveDeck {
    record.decode()
}

fn common_from_proto(common: &[u8]) -> DeckCommon {
    DeckCommon {
        study_collapsed: anki::protobuf_varint(common, 1).unwrap_or_default()
            != 0,
        browser_collapsed: anki::protobuf_varint(common, 2).unwrap_or_default()
            != 0,
        last_day_studied: proto_u32(common, 3).unwrap_or_default(),
        new_studied: proto_i32(common, 4).unwrap_or_default(),
        review_studied: proto_i32(common, 5).unwrap_or_default(),
        learning_studied: proto_i32(common, 6).unwrap_or_default(),
        milliseconds_studied: proto_i32(common, 7).unwrap_or_default(),
    }
}

fn apply_normal_proto(deck: &mut EffectiveDeck, normal: &[u8]) {
    deck.preset_id = proto_i64(normal, 1).unwrap_or(1);
    deck.unknown_normal_fields =
        anki::protobuf_unknown_fields(normal, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    deck.description = anki::protobuf_string(normal, 4).unwrap_or_default();
    deck.markdown_description =
        anki::protobuf_varint(normal, 5).unwrap_or_default() != 0;
    let new_studied = u32_from_i32(deck.common.new_studied);
    let review_studied = u32_from_i32(deck.common.review_studied);
    let day_limits = ProtoDayLimits {
        normal,
        last_day: deck.common.last_day_studied,
    };
    deck.overrides = DeckOverrides {
        extend_new: proto_u32(normal, 2).unwrap_or_default(),
        extend_review: proto_u32(normal, 3).unwrap_or_default(),
        review_limit: proto_u32(normal, 6),
        new_limit: proto_u32(normal, 7),
        desired_retention: anki::protobuf_f32(normal, 10),
        new_today: day_limits.limit(9, new_studied),
        review_today: day_limits.limit(8, review_studied),
    };
}

struct ProtoDayLimits<'a> {
    normal: &'a [u8],
    last_day: u32,
}

impl ProtoDayLimits<'_> {
    fn limit(&self, field: u32, studied: u32) -> DayLimit {
        anki::protobuf_bytes(self.normal, field).map_or_else(
            || missing_day_limit(studied, self.last_day),
            |bytes| day_limit(&bytes, studied),
        )
    }
}

#[must_use]
pub fn deck_to_proto(deck: &EffectiveDeck) -> (Vec<u8>, Vec<u8>) {
    let mut common = deck_common_to_proto(deck);
    if deck.kind == DeckKind::Filtered {
        let filtered = deck.filtered.as_ref().map_or_else(
            || deck.raw_kind.clone().unwrap_or_default(),
            filtered_to_proto,
        );
        let mut kind = Vec::new();
        anki::put_bytes(&mut kind, 2, &filtered);
        kind.extend_from_slice(&deck.unknown_kind_fields);
        return (common, kind);
    }
    let mut normal = Vec::new();
    fill_normal_proto(&mut normal, deck);
    let mut kind = Vec::new();
    anki::put_bytes(&mut kind, 1, &normal);
    kind.extend_from_slice(&deck.unknown_kind_fields);
    common.shrink_to_fit();
    (common, kind)
}

fn deck_common_to_proto(deck: &EffectiveDeck) -> Vec<u8> {
    let mut common = Vec::new();
    put_bool(&mut common, 1, deck.common.study_collapsed);
    put_bool(&mut common, 2, deck.common.browser_collapsed);
    put_u32(&mut common, 3, deck.common.last_day_studied);
    put_i32(&mut common, 4, deck.common.new_studied);
    put_i32(&mut common, 5, deck.common.review_studied);
    put_i32(&mut common, 6, deck.common.learning_studied);
    put_i32(&mut common, 7, deck.common.milliseconds_studied);
    common.extend_from_slice(&deck.unknown_common_fields);
    if !deck.raw_common.is_empty() {
        anki::put_bytes(&mut common, 255, &deck.raw_common);
    }
    common
}

fn fill_normal_proto(normal: &mut Vec<u8>, deck: &EffectiveDeck) {
    anki::put_varint(normal, 1, u64::try_from(deck.preset_id).unwrap_or(1));
    put_u32(normal, 2, deck.overrides.extend_new);
    put_u32(normal, 3, deck.overrides.extend_review);
    anki::put_bytes(normal, 4, deck.description.as_bytes());
    put_bool(normal, 5, deck.markdown_description);
    if let Some(limit) = deck.overrides.review_limit {
        put_u32(normal, 6, limit);
    }
    if let Some(limit) = deck.overrides.new_limit {
        put_u32(normal, 7, limit);
    }
    put_day_limit(normal, 8, &deck.overrides.review_today);
    put_day_limit(normal, 9, &deck.overrides.new_today);
    if let Some(retention) = deck.overrides.desired_retention {
        anki::put_f32(normal, 10, retention);
    }
    normal.extend_from_slice(&deck.unknown_normal_fields);
}

fn put_day_limit(bytes: &mut Vec<u8>, field: u32, limit: &DayLimit) {
    if limit.limit.is_none() {
        return;
    }
    let mut blob = Vec::new();
    if let Some(value) = limit.limit {
        put_u32(&mut blob, 1, value);
    }
    put_u32(&mut blob, 2, limit.day);
    anki::put_bytes(bytes, field, &blob);
}

fn day_limit(bytes: &[u8], studied: u32) -> DayLimit {
    DayLimit {
        limit: Some(proto_u32(bytes, 1).unwrap_or_default()),
        day: proto_u32(bytes, 2).unwrap_or_default(),
        today: studied,
    }
}

const fn missing_day_limit(studied: u32, day: u32) -> DayLimit {
    DayLimit {
        limit: None,
        today: studied,
        day,
    }
}

fn json_day_limit(
    entry: Option<&Json>,
    studied_day: u32,
    studied: u32,
) -> DayLimit {
    let valid = entry.and_then(Json::as_array).is_some();
    let (limit, day) = pair(entry);
    DayLimit {
        limit: valid.then_some(limit),
        day: if valid { day } else { studied_day },
        today: studied,
    }
}

#[must_use]
pub fn deck_to_json(deck: &EffectiveDeck) -> Json {
    let mut entry = deck
        .raw_json
        .as_deref()
        .and_then(|json| parse_json(json, "deck").ok())
        .unwrap_or_else(|| json!({}));
    let Some(object) = entry.as_object_mut() else {
        return entry;
    };
    apply_deck_identity(object, deck);
    apply_deck_limits(object, deck);
    if let Some(filtered) = &deck.filtered {
        apply_deck_filtered(object, filtered);
    }
    entry
}

fn apply_deck_identity(object: &mut Map<String, Json>, deck: &EffectiveDeck) {
    object.insert("name".into(), json!(deck.name));
    if deck.kind == DeckKind::Normal {
        object.insert("conf".into(), json!(deck.preset_id));
    }
    object.insert("desc".into(), json!(deck.description));
    object.insert("dyn".into(), json!(deck.kind.code()));
    object.insert("extendNew".into(), json!(deck.overrides.extend_new));
    object.insert("extendRev".into(), json!(deck.overrides.extend_review));
    object.insert(
        "newToday".into(),
        json!([
            deck.common.last_day_studied,
            u32_from_i32(deck.common.new_studied)
        ]),
    );
    object.insert(
        "revToday".into(),
        json!([
            deck.common.last_day_studied,
            u32_from_i32(deck.common.review_studied)
        ]),
    );
    if deck.markdown_description {
        object.insert("md".into(), json!(true));
    }
}

fn apply_deck_limits(object: &mut Map<String, Json>, deck: &EffectiveDeck) {
    put_or_remove(object, "newLimit", deck.overrides.new_limit);
    put_or_remove(object, "reviewLimit", deck.overrides.review_limit);
    if let Some(limit) = deck.overrides.new_today.limit {
        object.insert(
            "newLimitToday".into(),
            json!([limit, deck.overrides.new_today.day]),
        );
    }
    if let Some(limit) = deck.overrides.review_today.limit {
        object.insert(
            "reviewLimitToday".into(),
            json!([limit, deck.overrides.review_today.day]),
        );
    }
    match deck.overrides.desired_retention {
        Some(retention) => {
            object.insert(
                "desiredRetention".into(),
                json!(u32::from(
                    u16::try_from(retention_percent(retention)).unwrap_or(90)
                )),
            );
        }
        None => {
            object.remove("desiredRetention");
        }
    }
}

fn put_or_remove(
    object: &mut Map<String, Json>,
    key: &str,
    value: Option<u32>,
) {
    match value {
        Some(limit) => {
            object.insert(key.into(), json!(limit));
        }
        None => {
            object.remove(key);
        }
    }
}

fn apply_deck_filtered(
    object: &mut Map<String, Json>,
    filtered: &FilteredDeck,
) {
    object.insert("resched".into(), json!(filtered.reschedule));
    object.insert(
        "terms".into(),
        Json::Array(
            filtered
                .terms
                .iter()
                .map(|term| json!([term.limit, term.search, term.order.code()]))
                .collect(),
        ),
    );
    object.insert(
        "previewAgainSecs".into(),
        json!(filtered.preview_again_secs),
    );
    object.insert("previewHardSecs".into(), json!(filtered.preview_hard_secs));
    object.insert("previewGoodSecs".into(), json!(filtered.preview_good_secs));
    object.insert("separate".into(), json!(false));
}
