//! Deck names and the deck `kind` blob that carries the preset id.

use super::proto::append_varint;
use super::proto::protobuf_bytes;
use super::proto::protobuf_field_range;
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

/// Replaces the preset id in a schema-18 deck's `kind` blob.
#[must_use]
pub fn with_deck_kind_config_id(
    kind: &[u8],
    config_id: i64,
) -> Option<Vec<u8>> {
    let range = protobuf_field_range(kind, 1, 2)?;
    let mut normal = kind.get(range.clone())?.to_vec();
    let value = protobuf_field_range(&normal, 1, 0)?;
    let mut id = Vec::new();
    append_varint(&mut id, u64::try_from(config_id).ok()?);
    normal.splice(value, id);

    let mut length_start = range.start.checked_sub(1)?;
    while kind.get(length_start)? & 0x80 != 0 {
        length_start = length_start.checked_sub(1)?;
    }
    let mut rewritten = kind.get(..length_start)?.to_vec();
    append_varint(&mut rewritten, u64::try_from(normal.len()).ok()?);
    rewritten.extend(normal);
    rewritten.extend_from_slice(kind.get(range.end..)?);
    Some(rewritten)
}

#[cfg(test)]
mod tests {
    #[test]
    fn normal_deck_kind_declares_a_normal_deck() {
        assert_eq!(super::normal_deck_kind(1), vec![0x0a, 0x02, 0x08, 0x01]);
    }
}
