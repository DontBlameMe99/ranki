//! Deck overrides and day limits in their stored JSON and protobuf forms.

use super::codec::i32_from_u32;
use super::codec::pair;
use super::codec::parse_json;
use super::codec::proto_i32;
use super::codec::proto_i64;
use super::codec::proto_u32;
use super::codec::put_bool;
use super::codec::put_i32;
use super::codec::put_u32;
use super::codec::text;
use super::codec::u32_from_i32;
use super::codec::unsigned;
use super::preset::retention_percent;
use crate::anki;
use ranki_model::DayLimit;
use ranki_model::DeckCommon;
use ranki_model::DeckKind;
use ranki_model::DeckOverrides;
use ranki_model::EffectiveDeck;
use ranki_model::FilteredDeck;
use ranki_model::FilteredOrder;
use ranki_model::FilteredSearchTerm;
use ranki_model::Id;
use serde_json::Value as Json;
use serde_json::json;

/// Reads a deck from its schema-11 JSON entry.
#[must_use]
pub fn deck_from_json(id: Id, value: &Json) -> EffectiveDeck {
    let preset_id = value.get("conf").and_then(Json::as_i64).unwrap_or(1);
    let dynamic = value.get("dyn").and_then(Json::as_i64).unwrap_or_default();
    let (new_day, new_amount) = pair(value.get("newToday"));
    let (review_day, review_amount) = pair(value.get("revToday"));
    let (learning_day, learning_amount) = pair(value.get("lrnToday"));
    let (time_day, time_amount) = pair(value.get("timeToday"));
    let combined_day = new_day.max(review_day).max(learning_day).max(time_day);
    let new_amount = if new_day == combined_day {
        new_amount
    } else {
        0
    };
    let review_amount = if review_day == combined_day {
        review_amount
    } else {
        0
    };
    let learning_amount = if learning_day == combined_day {
        learning_amount
    } else {
        0
    };
    let time_amount = if time_day == combined_day {
        time_amount
    } else {
        0
    };
    let desired_retention = unsigned(value.get("desiredRetention"))
        .map(|percent| f32::from(u16::try_from(percent).unwrap_or(90)) / 100.0);
    let filtered = (dynamic == 1).then(|| filtered_from_json(value));
    EffectiveDeck {
        id,
        name: text(value.get("name")).unwrap_or_default(),
        description: text(value.get("desc")).unwrap_or_default(),
        kind: DeckKind::from_code(i32::try_from(dynamic).unwrap_or_default()),
        preset_id,
        common: DeckCommon {
            last_day_studied: combined_day,
            new_studied: i32_from_u32(new_amount),
            review_studied: i32_from_u32(review_amount),
            learning_studied: i32_from_u32(learning_amount),
            milliseconds_studied: i32_from_u32(time_amount),
            study_collapsed: value
                .get("collapsed")
                .and_then(Json::as_bool)
                .unwrap_or_default(),
            browser_collapsed: value
                .get("browserCollapsed")
                .and_then(Json::as_bool)
                .unwrap_or_default(),
        },
        overrides: DeckOverrides {
            new_limit: unsigned(value.get("newLimit")),
            review_limit: unsigned(value.get("reviewLimit")),
            desired_retention,
            extend_new: unsigned(value.get("extendNew")).unwrap_or_default(),
            extend_review: unsigned(value.get("extendRev")).unwrap_or_default(),
            new_today: json_day_limit(
                value.get("newLimitToday"),
                combined_day,
                new_amount,
            ),
            review_today: json_day_limit(
                value.get("reviewLimitToday"),
                combined_day,
                review_amount,
            ),
        },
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

/// Anki accepts resched as a boolean or as 0/1, and terms as
/// [limit, search, order] triples.
fn filtered_from_json(value: &Json) -> FilteredDeck {
    let reschedule = match value.get("resched") {
        Some(Json::Bool(flag)) => *flag,
        other => other.and_then(Json::as_i64).unwrap_or_default() != 0,
    };
    let terms = value
        .get("terms")
        .and_then(Json::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry.as_array())
                .map(|entry| FilteredSearchTerm {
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
                })
                .collect()
        })
        .unwrap_or_default();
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

/// Decodes the Deck.Filtered message from the protobuf kind blob.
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

/// Encodes the Deck.Filtered message in field order, the way Anki writes it.
fn filtered_to_proto(filtered: &FilteredDeck) -> Vec<u8> {
    let mut bytes = Vec::new();
    if filtered.reschedule {
        anki::put_varint(&mut bytes, 1, 1);
    }
    for term in &filtered.terms {
        let mut message = Vec::new();
        if !term.search.is_empty() {
            anki::put_bytes(&mut message, 1, term.search.as_bytes());
        }
        if term.limit != 0 {
            put_u32(&mut message, 2, term.limit);
        }
        if term.order != FilteredOrder::default() {
            anki::put_varint(
                &mut message,
                3,
                u64::try_from(term.order.code()).unwrap_or_default(),
            );
        }
        anki::put_bytes(&mut bytes, 2, &message);
    }
    if filtered.preview_hard_secs != 0 {
        put_u32(&mut bytes, 5, filtered.preview_hard_secs);
    }
    if filtered.preview_good_secs != 0 {
        put_u32(&mut bytes, 6, filtered.preview_good_secs);
    }
    if filtered.preview_again_secs != 0 {
        put_u32(&mut bytes, 7, filtered.preview_again_secs);
    }
    bytes.extend_from_slice(&filtered.unknown_fields);
    bytes
}

/// Reads a deck from schema-18 `decks.common` and `decks.kind` blobs.
#[must_use]
pub fn deck_from_proto(
    id: Id,
    name: &str,
    common: &[u8],
    kind: &[u8],
) -> EffectiveDeck {
    let default = EffectiveDeck::default();
    let normal = anki::protobuf_bytes(kind, 1);
    let filtered = anki::protobuf_bytes(kind, 2);
    let normal = normal.as_deref().unwrap_or_default();
    let mut deck = EffectiveDeck {
        id,
        name: crate::anki::decode_deck_name(name),
        kind: if filtered.is_some() {
            DeckKind::Filtered
        } else {
            DeckKind::Normal
        },
        raw_common: anki::protobuf_bytes(common, 255).unwrap_or_default(),
        unknown_common_fields: anki::protobuf_unknown_fields(
            common,
            &[1, 2, 3, 4, 5, 6, 7],
        ),
        unknown_kind_fields: anki::protobuf_unknown_fields(kind, &[1, 2]),
        filtered: filtered.as_deref().map(filtered_from_proto),
        raw_kind: filtered,
        ..default
    };
    deck.common = DeckCommon {
        study_collapsed: anki::protobuf_varint(common, 1).unwrap_or_default()
            != 0,
        browser_collapsed: anki::protobuf_varint(common, 2).unwrap_or_default()
            != 0,
        last_day_studied: proto_u32(common, 3).unwrap_or_default(),
        new_studied: proto_i32(common, 4).unwrap_or_default(),
        review_studied: proto_i32(common, 5).unwrap_or_default(),
        learning_studied: proto_i32(common, 6).unwrap_or_default(),
        milliseconds_studied: proto_i32(common, 7).unwrap_or_default(),
    };
    if anki::protobuf_bytes(kind, 1).is_some() {
        deck.preset_id = proto_i64(normal, 1).unwrap_or(1);
        deck.unknown_normal_fields = anki::protobuf_unknown_fields(
            normal,
            &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        );
        deck.description = anki::protobuf_string(normal, 4).unwrap_or_default();
        deck.markdown_description =
            anki::protobuf_varint(normal, 5).unwrap_or_default() != 0;
        deck.overrides = DeckOverrides {
            extend_new: proto_u32(normal, 2).unwrap_or_default(),
            extend_review: proto_u32(normal, 3).unwrap_or_default(),
            review_limit: proto_u32(normal, 6),
            new_limit: proto_u32(normal, 7),
            desired_retention: anki::protobuf_f32(normal, 10),
            new_today: if let Some(bytes) = anki::protobuf_bytes(normal, 9) {
                day_limit(&bytes, u32_from_i32(deck.common.new_studied))
            } else {
                missing_day_limit(
                    u32_from_i32(deck.common.new_studied),
                    deck.common.last_day_studied,
                )
            },
            review_today: if let Some(bytes) = anki::protobuf_bytes(normal, 8) {
                day_limit(&bytes, u32_from_i32(deck.common.review_studied))
            } else {
                missing_day_limit(
                    u32_from_i32(deck.common.review_studied),
                    deck.common.last_day_studied,
                )
            },
        };
    }
    deck
}

/// Encodes a deck into the schema-18 `common` and `kind` blobs.
#[must_use]
pub fn deck_to_proto(deck: &EffectiveDeck) -> (Vec<u8>, Vec<u8>) {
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
    anki::put_varint(
        &mut normal,
        1,
        u64::try_from(deck.preset_id).unwrap_or(1),
    );
    put_u32(&mut normal, 2, deck.overrides.extend_new);
    put_u32(&mut normal, 3, deck.overrides.extend_review);
    anki::put_bytes(&mut normal, 4, deck.description.as_bytes());
    put_bool(&mut normal, 5, deck.markdown_description);
    if let Some(limit) = deck.overrides.review_limit {
        put_u32(&mut normal, 6, limit);
    }
    if let Some(limit) = deck.overrides.new_limit {
        put_u32(&mut normal, 7, limit);
    }
    put_day_limit(&mut normal, 8, &deck.overrides.review_today);
    put_day_limit(&mut normal, 9, &deck.overrides.new_today);
    if let Some(retention) = deck.overrides.desired_retention {
        anki::put_f32(&mut normal, 10, retention);
    }
    normal.extend_from_slice(&deck.unknown_normal_fields);
    let mut kind = Vec::new();
    anki::put_bytes(&mut kind, 1, &normal);
    kind.extend_from_slice(&deck.unknown_kind_fields);
    (common, kind)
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

fn missing_day_limit(studied: u32, day: u32) -> DayLimit {
    DayLimit {
        limit: None,
        today: studied,
        day,
    }
}

/// `newLimitToday` and `reviewLimitToday` are `[limit, day]`, not counts.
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

/// Preserves unknown keys from a schema-11 deck entry.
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
    match deck.overrides.new_limit {
        Some(limit) => {
            object.insert("newLimit".into(), json!(limit));
        }
        None => {
            object.remove("newLimit");
        }
    }
    match deck.overrides.review_limit {
        Some(limit) => {
            object.insert("reviewLimit".into(), json!(limit));
        }
        None => {
            object.remove("reviewLimit");
        }
    }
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
    if deck.markdown_description {
        object.insert("md".into(), json!(true));
    }
    if let Some(filtered) = &deck.filtered {
        object.insert("resched".into(), json!(filtered.reschedule));
        object.insert(
            "terms".into(),
            Json::Array(
                filtered
                    .terms
                    .iter()
                    .map(|term| {
                        json!([term.limit, term.search, term.order.code()])
                    })
                    .collect(),
            ),
        );
        object.insert(
            "previewAgainSecs".into(),
            json!(filtered.preview_again_secs),
        );
        object.insert(
            "previewHardSecs".into(),
            json!(filtered.preview_hard_secs),
        );
        object.insert(
            "previewGoodSecs".into(),
            json!(filtered.preview_good_secs),
        );
        object.insert("separate".into(), json!(false));
    }
    entry
}
