//! Deck names and the deck `kind` blob that carries the preset id.

use super::proto::append_varint;
use super::proto::protobuf_bytes;
use super::proto::protobuf_varint;

#[must_use]
pub fn decode_deck_name(name: &str) -> String {
    name.replace('\u{001f}', "::")
}

#[must_use]
pub fn encode_deck_name(name: &str) -> String {
    name.replace("::", "\u{001f}")
}

#[must_use]
pub fn normal_deck_kind(config_id: i64) -> Vec<u8> {
    let mut normal = vec![0x08];
    append_varint(&mut normal, u64::try_from(config_id).unwrap_or(1));
    let mut bytes = vec![0x0a];
    append_varint(&mut bytes, u64::try_from(normal.len()).unwrap_or(2));
    bytes.extend_from_slice(&normal);
    bytes
}

/// Reads the preset id from a schema-18 deck's `kind` blob.
#[must_use]
pub fn deck_kind_config_id(kind: &[u8]) -> Option<i64> {
    let normal = protobuf_bytes(kind, 1)?;
    i64::try_from(protobuf_varint(&normal, 1)?).ok()
}
