use crate::anki;
use crate::conn::invalid;
use ranki_model::StoreError;
use ranki_model::num::f32_from_f64_finite as f32_from_f64;
use serde_json::Value as Json;

pub(super) fn parse_json(text: &str, label: &str) -> Result<Json, StoreError> {
    serde_json::from_str(text)
        .map_err(|error| invalid(format!("{label}: {error}")))
}

pub(super) fn number(value: Option<&Json>) -> Option<f32> {
    value.and_then(Json::as_f64).and_then(f32_from_f64)
}

pub(super) fn unsigned(value: Option<&Json>) -> Option<u32> {
    value
        .and_then(Json::as_u64)
        .and_then(|number| u32::try_from(number).ok())
}

pub(super) fn signed(value: Option<&Json>) -> Option<i32> {
    value
        .and_then(Json::as_i64)
        .and_then(|number| i32::try_from(number).ok())
}

pub(super) fn to_f32(value: f64) -> Option<f32> {
    f32_from_f64(value)
}

pub(super) fn text(value: Option<&Json>) -> Option<String> {
    value.and_then(Json::as_str).map(ToOwned::to_owned)
}

pub(super) fn flag(value: Option<&Json>, default: bool) -> bool {
    value.and_then(Json::as_bool).unwrap_or(default)
}

pub(super) fn floats(value: Option<&Json>) -> Vec<f32> {
    value.and_then(Json::as_array).map_or_default(|items| {
        items
            .iter()
            .filter_map(Json::as_f64)
            .filter_map(to_f32)
            .collect()
    })
}

pub(super) fn pair(value: Option<&Json>) -> (u32, u32) {
    let items = value.and_then(Json::as_array);
    (
        items
            .and_then(|values| values.first())
            .and_then(|item| unsigned(Some(item)))
            .unwrap_or_default(),
        items
            .and_then(|values| values.get(1))
            .and_then(|item| unsigned(Some(item)))
            .unwrap_or_default(),
    )
}

pub(super) const fn i32_from_u32(value: u32) -> i32 {
    i32::from_le_bytes(value.to_le_bytes())
}

pub(super) const fn u32_from_i32(value: i32) -> u32 {
    u32::from_le_bytes(value.to_le_bytes())
}

pub(super) fn put_u32(bytes: &mut Vec<u8>, field: u32, value: u32) {
    anki::put_varint(bytes, field, u64::from(value));
}

pub(super) fn put_bool(bytes: &mut Vec<u8>, field: u32, value: bool) {
    anki::put_varint(bytes, field, u64::from(value));
}

pub(super) fn put_i32(bytes: &mut Vec<u8>, field: u32, value: i32) {
    anki::put_varint(bytes, field, u64::from(u32_from_i32(value)));
}

pub(super) fn proto_i32(bytes: &[u8], field: u32) -> Option<i32> {
    anki::protobuf_varint(bytes, field)
        .and_then(|value| u32::try_from(value).ok())
        .map(i32_from_u32)
}
