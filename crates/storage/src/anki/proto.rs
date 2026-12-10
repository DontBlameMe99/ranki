//! Reading and writing the protobuf blobs stored in a collection.

use ranki_model::StoreError;
use std::ops::Range;

pub fn signed_i32(unsigned: u32) -> i32 {
    if unsigned > 2_147_483_647 {
        i32::try_from(
            i64::from(unsigned)
                .saturating_sub(i64::from(u32::MAX))
                .saturating_sub(1),
        )
        .unwrap_or(i32::MIN)
    } else {
        i32::try_from(unsigned).unwrap_or(i32::MAX)
    }
}

/// The raw chunks of every field that is neither in `known` nor the `other`
/// field (255) that Anki reserves for bytes it does not expose. Keeping the
/// chunks verbatim lets a rewrite by this build carry fields a newer Anki
/// added. Parsing stops at the first malformed field and keeps what came
/// before it.
#[must_use]
pub fn protobuf_unknown_fields(bytes: &[u8], known: &[u32]) -> Vec<u8> {
    let mut result = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let start = pos;
        let Some(tag) = read_varint(bytes, &mut pos) else {
            break;
        };
        let field = u32::try_from(tag >> 3).unwrap_or_default();
        let chunk_end = match tag & 7 {
            0 => read_varint(bytes, &mut pos).map(|_| pos),
            1 => pos.checked_add(8),
            2 => read_varint(bytes, &mut pos)
                .and_then(|length| usize::try_from(length).ok())
                .and_then(|length| pos.checked_add(length)),
            5 => pos.checked_add(4),
            _ => None,
        };
        let Some(bound_end) = chunk_end.filter(|bound| *bound <= bytes.len())
        else {
            break;
        };
        pos = bound_end;
        if field != 255
            && !known.contains(&field)
            && let Some(chunk) = bytes.get(start..pos)
        {
            result.extend_from_slice(chunk);
        }
    }
    result
}
pub fn as_u32(value: i64) -> Result<u32, StoreError> {
    u32::try_from(value).map_err(|_| {
        StoreError::InvalidData(format!("value out of range: {value}"))
    })
}

pub fn as_u16(value: i64) -> Result<u16, StoreError> {
    u16::try_from(value).map_err(|_| {
        StoreError::InvalidData(format!("value out of range: {value}"))
    })
}

fn varint_field(bytes: &mut Vec<u8>, field: u32, value: u64) {
    let tag = u64::from(field).checked_shl(3).unwrap_or(0);
    append_varint(bytes, tag);
    append_varint(bytes, value);
}

fn bytes_field(bytes: &mut Vec<u8>, field: u32, value: &[u8]) {
    let tag = u64::from(field).checked_shl(3).unwrap_or(0) | 2;
    append_varint(bytes, tag);
    append_varint(bytes, u64::try_from(value.len()).unwrap_or(0));
    bytes.extend_from_slice(value);
}

pub(crate) fn append_varint(bytes: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        let byte = u8::try_from(value & 0x7f).unwrap_or(0) | 0x80;
        bytes.push(byte);
        value >>= 7;
    }
    bytes.push(u8::try_from(value & 0x7f).unwrap_or(0));
}

/// Reads a length-delimited protobuf field from Anki 25's `config` blobs.
pub fn protobuf_string(bytes: &[u8], wanted: u32) -> Option<String> {
    protobuf_bytes(bytes, wanted)
        .and_then(|value| String::from_utf8(value).ok())
}

/// Reads a varint field from an Anki protobuf config blob.
///
/// Length-delimited and fixed-width fields are skipped so callers can read
/// fields that occur after them.
pub fn protobuf_varint(bytes: &[u8], wanted: u32) -> Option<u64> {
    let wanted_field = u64::from(wanted);
    let mut pos = 0usize;
    while pos < bytes.len() {
        let tag = read_varint(bytes, &mut pos)?;
        let field = tag >> 3;
        match (tag & 7, field == wanted_field) {
            (0, true) => return read_varint(bytes, &mut pos),
            (0, false) => {
                let _ = read_varint(bytes, &mut pos)?;
            }
            (2, _) => {
                let length =
                    usize::try_from(read_varint(bytes, &mut pos)?).ok()?;
                pos = pos.checked_add(length)?;
            }
            (1, _) => pos = pos.checked_add(8)?,
            (5, _) => pos = pos.checked_add(4)?,
            _ => return None,
        }
    }
    None
}

/// Reads Anki's repeated float fields, such as learning steps in a deck preset.
#[expect(
    clippy::excessive_nesting,
    reason = "protobuf wire types are handled together"
)]
#[must_use]
pub fn protobuf_floats(bytes: &[u8], wanted: u32) -> Vec<f32> {
    let wanted_field = u64::from(wanted);
    let mut result = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some(tag) = read_varint(bytes, &mut pos) else {
            break;
        };
        let matched = tag >> 3 == wanted_field;
        match tag & 7 {
            0 => {
                if read_varint(bytes, &mut pos).is_none() {
                    break;
                }
            }
            1 => {
                let Some(next) = pos.checked_add(8) else {
                    break;
                };
                pos = next;
            }
            2 => {
                let Some(length) = read_varint(bytes, &mut pos)
                    .and_then(|length| usize::try_from(length).ok())
                else {
                    break;
                };
                let Some(end) = pos.checked_add(length) else {
                    break;
                };
                let Some(slice) = bytes.get(pos..end) else {
                    break;
                };
                if matched {
                    push_floats(&mut result, slice);
                }
                pos = end;
            }
            5 => {
                let Some(end) = pos.checked_add(4) else {
                    break;
                };
                let Some(slice) = bytes.get(pos..end) else {
                    break;
                };
                if matched {
                    push_floats(&mut result, slice);
                }
                pos = end;
            }
            _ => break,
        }
    }
    result
}

fn push_floats(result: &mut Vec<f32>, bytes: &[u8]) {
    if !bytes.len().is_multiple_of(4) {
        return;
    }
    let (chunks, _) = bytes.as_chunks::<4>();
    for &[a, b, c, d] in chunks {
        result.push(f32::from_le_bytes([a, b, c, d]));
    }
}

#[expect(
    clippy::excessive_nesting,
    reason = "protobuf wire types are handled together"
)]
pub(super) fn protobuf_field_range(
    bytes: &[u8],
    wanted: u32,
    wire: u64,
) -> Option<Range<usize>> {
    let wanted_field = u64::from(wanted);
    let mut pos = 0usize;
    while pos < bytes.len() {
        let tag = read_varint(bytes, &mut pos)?;
        let matched = tag >> 3 == wanted_field && tag & 7 == wire;
        let mut start = pos;
        match tag & 7 {
            0 => {
                let _ = read_varint(bytes, &mut pos)?;
                if matched {
                    return Some(start..pos);
                }
            }
            1 => {
                pos = pos.checked_add(8)?;
                if matched {
                    return Some(start..pos);
                }
            }
            2 => {
                let length =
                    usize::try_from(read_varint(bytes, &mut pos)?).ok()?;
                start = pos;
                pos = pos.checked_add(length)?;
                if matched {
                    return Some(start..pos);
                }
            }
            5 => {
                pos = pos.checked_add(4)?;
                if matched {
                    return Some(start..pos);
                }
            }
            _ => return None,
        }
        if pos > bytes.len() {
            return None;
        }
    }
    None
}

/// Reads a nested message or `bytes` field from an Anki protobuf blob.
#[must_use]
pub fn protobuf_bytes(bytes: &[u8], wanted: u32) -> Option<Vec<u8>> {
    let wanted_field = u64::from(wanted);
    let mut pos = 0usize;
    while pos < bytes.len() {
        let tag = read_varint(bytes, &mut pos)?;
        let field = tag >> 3;
        match (tag & 7, field == wanted_field) {
            (2, true) => {
                let length =
                    usize::try_from(read_varint(bytes, &mut pos)?).ok()?;
                let end = pos.checked_add(length)?;
                let slice = bytes.get(pos..end)?;
                return Some(slice.to_vec());
            }
            (2, false) => {
                let length =
                    usize::try_from(read_varint(bytes, &mut pos)?).ok()?;
                pos = pos.checked_add(length)?;
            }
            (0, _) => {
                let _ = read_varint(bytes, &mut pos)?;
            }
            (1, _) => pos = pos.checked_add(8)?,
            (5, _) => pos = pos.checked_add(4)?,
            _ => return None,
        }
    }
    None
}

/// Reads every nested message with the given field number.
#[must_use]
pub fn protobuf_messages(bytes: &[u8], wanted: u32) -> Vec<Vec<u8>> {
    let wanted_field = u64::from(wanted);
    let mut messages = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some(tag) = read_varint(bytes, &mut pos) else {
            break;
        };
        let length = match (tag & 7, tag >> 3 == wanted_field) {
            (2, true) => {
                let Some(length) =
                    usize::try_from(read_varint(bytes, &mut pos).unwrap_or(0))
                        .ok()
                else {
                    break;
                };
                length
            }
            (2, false) => {
                let Some(length) =
                    usize::try_from(read_varint(bytes, &mut pos).unwrap_or(0))
                        .ok()
                else {
                    break;
                };
                pos = pos.saturating_add(length);
                continue;
            }
            (0, _) => {
                if read_varint(bytes, &mut pos).is_none() {
                    break;
                }
                continue;
            }
            (1, _) => {
                pos = pos.saturating_add(8);
                continue;
            }
            (5, _) => {
                pos = pos.saturating_add(4);
                continue;
            }
            _ => break,
        };
        let Some(message) = bytes.get(pos..pos.saturating_add(length)) else {
            break;
        };
        messages.push(message.to_vec());
        pos = pos.saturating_add(length);
    }
    messages
}

/// Reads every value of a repeated varint field, packed or unpacked.
#[must_use]
pub fn protobuf_varints(bytes: &[u8], wanted: u32) -> Vec<u64> {
    let wanted_field = u64::from(wanted);
    let mut values = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some(tag) = read_varint(bytes, &mut pos) else {
            break;
        };
        match (tag & 7, tag >> 3 == wanted_field) {
            (0, true) => {
                let Some(value) = read_varint(bytes, &mut pos) else {
                    break;
                };
                values.push(value);
            }
            (2, true) => {
                let Some(length) =
                    usize::try_from(read_varint(bytes, &mut pos).unwrap_or(0))
                        .ok()
                else {
                    break;
                };
                let Some(raw) = bytes.get(pos..pos.saturating_add(length))
                else {
                    break;
                };
                let mut offset = 0usize;
                while offset < raw.len() {
                    let Some(value) = read_varint(raw, &mut offset) else {
                        break;
                    };
                    values.push(value);
                }
                pos = pos.saturating_add(length);
            }
            (2, false) => {
                let Some(length) =
                    usize::try_from(read_varint(bytes, &mut pos).unwrap_or(0))
                        .ok()
                else {
                    break;
                };
                pos = pos.saturating_add(length);
            }
            (0, false) => {
                if read_varint(bytes, &mut pos).is_none() {
                    break;
                }
            }
            (1, _) => pos = pos.saturating_add(8),
            (5, _) => pos = pos.saturating_add(4),
            _ => break,
        }
        if pos > bytes.len() {
            break;
        }
    }
    values
}

/// Reads a 32-bit float field from an Anki protobuf blob.
#[must_use]
pub fn protobuf_f32(bytes: &[u8], wanted: u32) -> Option<f32> {
    let wanted_field = u64::from(wanted);
    let mut pos = 0usize;
    while pos < bytes.len() {
        let tag = read_varint(bytes, &mut pos)?;
        let field = tag >> 3;
        match (tag & 7, field == wanted_field) {
            (5, true) => {
                let raw = bytes.get(pos..pos.saturating_add(4))?;
                let array: [u8; 4] = raw.try_into().ok()?;
                return Some(f32::from_le_bytes(array));
            }
            (5, false) => pos = pos.saturating_add(4),
            (0, _) => {
                let _ = read_varint(bytes, &mut pos)?;
            }
            (2, _) => {
                let length =
                    usize::try_from(read_varint(bytes, &mut pos)?).ok()?;
                pos = pos.saturating_add(length);
            }
            (1, _) => pos = pos.saturating_add(8),
            _ => return None,
        }
    }
    None
}

/// Reads every value of a repeated float field, packed or unpacked.
#[must_use]
pub fn protobuf_f32s(bytes: &[u8], wanted: u32) -> Vec<f32> {
    let wanted_field = u64::from(wanted);
    let mut values = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some(tag) = read_varint(bytes, &mut pos) else {
            break;
        };
        let field = tag >> 3;
        match (tag & 7, field == wanted_field) {
            (5, true) => {
                let Some(raw) = bytes.get(pos..pos.saturating_add(4)) else {
                    break;
                };
                if let Ok(array) = raw.try_into() {
                    values.push(f32::from_le_bytes(array));
                }
                pos = pos.saturating_add(4);
            }
            (2, true) => {
                let Some(length) =
                    usize::try_from(read_varint(bytes, &mut pos).unwrap_or(0))
                        .ok()
                else {
                    break;
                };
                let Some(raw) = bytes.get(pos..pos.saturating_add(length))
                else {
                    break;
                };
                values.extend(
                    raw.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|chunk| f32::from_le_bytes(*chunk)),
                );
                pos = pos.saturating_add(length);
            }
            (5, false) => pos = pos.saturating_add(4),
            (0, _) => {
                if read_varint(bytes, &mut pos).is_none() {
                    break;
                }
            }
            (2, false) => {
                let Some(length) =
                    usize::try_from(read_varint(bytes, &mut pos).unwrap_or(0))
                        .ok()
                else {
                    break;
                };
                pos = pos.saturating_add(length);
            }
            (1, _) => pos = pos.saturating_add(8),
            _ => break,
        }
        if pos > bytes.len() {
            break;
        }
    }
    values
}

/// Writes a protobuf varint field.
pub(crate) fn put_varint(bytes: &mut Vec<u8>, field: u32, value: u64) {
    varint_field(bytes, field, value);
}

/// Writes a protobuf length-delimited field.
pub(crate) fn put_bytes(bytes: &mut Vec<u8>, field: u32, value: &[u8]) {
    bytes_field(bytes, field, value);
}

/// Writes a protobuf fixed32 field, used for floats.
pub(crate) fn put_f32(bytes: &mut Vec<u8>, field: u32, value: f32) {
    let tag = u64::from(field)
        .checked_shl(3)
        .unwrap_or(0)
        .checked_add(5)
        .unwrap_or(5);
    append_varint(bytes, tag);
    bytes.extend_from_slice(&value.to_le_bytes());
}

/// Writes a repeated float field as a packed protobuf field.
pub(crate) fn put_f32s(bytes: &mut Vec<u8>, field: u32, values: &[f32]) {
    if values.is_empty() {
        return;
    }
    let mut payload = Vec::with_capacity(values.len().saturating_mul(4));
    for value in values {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    put_bytes(bytes, field, &payload);
}

fn read_varint(bytes: &[u8], pos: &mut usize) -> Option<u64> {
    let mut result = 0u64;
    let mut shift = 0u32;
    loop {
        let byte = *bytes.get(*pos)?;
        *pos = pos.checked_add(1)?;
        result |= u64::from(byte & 0x7f).checked_shl(shift)?;
        if byte & 0x80 == 0 {
            return Some(result);
        }
        shift = shift.checked_add(7)?;
    }
}
