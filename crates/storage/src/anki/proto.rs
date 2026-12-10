//! Reading and writing the protobuf blobs stored in a collection.

use ranki_model::StoreError;

pub const fn signed_i32(unsigned: u32) -> i32 {
    i32::from_le_bytes(unsigned.to_le_bytes())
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

/// The fields of one protobuf blob, in order, as
/// `(field_number, wire_type, payload_range)`.
///
/// Iteration stops at the first field whose tag, length, or value cannot
/// be read whole. A length-delimited or fixed-width payload that runs
/// past the end still yields its declared range, so readers using
/// `bytes.get(range)` report it as missing.
type Field = (u64, u64, Range<usize>);

struct Fields<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Fields<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    const fn stop(&mut self) -> Option<Field> {
        self.pos = self.bytes.len();
        None
    }
}

impl Iterator for Fields<'_> {
    type Item = Field;

    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.bytes.len() {
            return None;
        }
        let Some(tag) = read_varint(self.bytes, &mut self.pos) else {
            return self.stop();
        };
        let (field, wire) = (tag >> 3, tag & 7);
        let payload_start = self.pos;
        let (start, end) = match wire {
            0 => {
                let Some(_) = read_varint(self.bytes, &mut self.pos) else {
                    return self.stop();
                };
                (payload_start, self.pos)
            }
            1 => match self.pos.checked_add(8) {
                Some(end) => (payload_start, end),
                None => return self.stop(),
            },
            2 => {
                let length = match read_varint(self.bytes, &mut self.pos) {
                    Some(length) => match usize::try_from(length) {
                        Ok(converted) => converted,
                        Err(_) => return self.stop(),
                    },
                    None => return self.stop(),
                };
                let length_start = self.pos;
                match self.pos.checked_add(length) {
                    Some(end) => (length_start, end),
                    None => return self.stop(),
                }
            }
            5 => match self.pos.checked_add(4) {
                Some(end) => (payload_start, end),
                None => return self.stop(),
            },
            _ => return self.stop(),
        };
        self.pos = end;
        Some((field, wire, start..end))
    }
}

/// Reads a length-delimited protobuf field from Anki 25's `config` blobs.
pub fn protobuf_string(bytes: &[u8], wanted: u32) -> Option<String> {
    protobuf_bytes(bytes, wanted)
        .and_then(|value| String::from_utf8(value).ok())
}

/// Reads a varint field as a boolean, with an absent field reading false.
pub fn proto_bool(bytes: &[u8], field: u32) -> bool {
    protobuf_varint(bytes, field).unwrap_or_default() != 0
}

/// Reads a varint field as a `u32`.
pub fn proto_u32(bytes: &[u8], field: u32) -> Option<u32> {
    protobuf_varint(bytes, field).and_then(|value| u32::try_from(value).ok())
}

/// Reads a varint field as an `i64`.
pub fn proto_i64(bytes: &[u8], field: u32) -> Option<i64> {
    protobuf_varint(bytes, field).and_then(|value| i64::try_from(value).ok())
}
/// Reads a varint field from an Anki protobuf config blob.
///
/// Length-delimited and fixed-width fields are skipped so callers can read
/// fields that occur after them.
pub fn protobuf_varint(bytes: &[u8], wanted: u32) -> Option<u64> {
    let wanted_field = u64::from(wanted);
    for (field, wire, range) in Fields::new(bytes) {
        if field == wanted_field && wire == 0 {
            let mut pos = 0usize;
            return read_varint(bytes.get(range)?, &mut pos);
        }
    }
    None
}

/// Reads Anki's repeated float fields, such as learning steps in a deck preset.
#[must_use]
pub fn protobuf_floats(bytes: &[u8], wanted: u32) -> Vec<f32> {
    let wanted_field = u64::from(wanted);
    let mut result = Vec::new();
    for (field, wire, range) in Fields::new(bytes) {
        if field == wanted_field && matches!(wire, 2 | 5) {
            let Some(slice) = bytes.get(range) else {
                break;
            };
            push_floats(&mut result, slice);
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

/// Reads a nested message or `bytes` field from an Anki protobuf blob.
#[must_use]
pub fn protobuf_bytes(bytes: &[u8], wanted: u32) -> Option<Vec<u8>> {
    let wanted_field = u64::from(wanted);
    for (field, wire, range) in Fields::new(bytes) {
        if field == wanted_field && wire == 2 {
            return bytes.get(range).map(ToOwned::to_owned);
        }
    }
    None
}

/// Reads every nested message with the given field number.
#[must_use]
pub fn protobuf_messages(bytes: &[u8], wanted: u32) -> Vec<Vec<u8>> {
    let wanted_field = u64::from(wanted);
    let mut messages = Vec::new();
    for (field, wire, range) in Fields::new(bytes) {
        if field == wanted_field && wire == 2 {
            let Some(message) = bytes.get(range) else {
                break;
            };
            messages.push(message.to_vec());
        }
    }
    messages
}

/// Reads every value of a repeated varint field, packed or unpacked.
#[must_use]
pub fn protobuf_varints(bytes: &[u8], wanted: u32) -> Vec<u64> {
    let wanted_field = u64::from(wanted);
    let mut values = Vec::new();
    for (field, wire, range) in Fields::new(bytes) {
        if field != wanted_field {
            continue;
        }
        match wire {
            0 => {
                let Some(payload) = bytes.get(range) else {
                    break;
                };
                let mut offset = 0usize;
                let Some(value) = read_varint(payload, &mut offset) else {
                    break;
                };
                values.push(value);
            }
            2 => {
                let Some(raw) = bytes.get(range) else {
                    break;
                };
                let mut offset = 0usize;
                while offset < raw.len() {
                    let Some(value) = read_varint(raw, &mut offset) else {
                        break;
                    };
                    values.push(value);
                }
            }
            _ => {}
        }
    }
    values
}

/// Reads a 32-bit float field from an Anki protobuf blob.
#[must_use]
pub fn protobuf_f32(bytes: &[u8], wanted: u32) -> Option<f32> {
    let wanted_field = u64::from(wanted);
    for (field, wire, range) in Fields::new(bytes) {
        if field == wanted_field && wire == 5 {
            let raw = bytes.get(range)?;
            let array: [u8; 4] = raw.try_into().ok()?;
            return Some(f32::from_le_bytes(array));
        }
    }
    None
}

/// Reads every value of a repeated float field, packed or unpacked.
#[must_use]
pub fn protobuf_f32s(bytes: &[u8], wanted: u32) -> Vec<f32> {
    let wanted_field = u64::from(wanted);
    let mut values = Vec::new();
    for (field, wire, range) in Fields::new(bytes) {
        if field != wanted_field {
            continue;
        }
        match wire {
            5 => {
                let Some(raw) = bytes.get(range) else {
                    break;
                };
                if let Ok(array) = raw.try_into() {
                    values.push(f32::from_le_bytes(array));
                }
            }
            2 => {
                let Some(raw) = bytes.get(range) else {
                    break;
                };
                values.extend(
                    raw.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|chunk| f32::from_le_bytes(*chunk)),
                );
            }
            _ => {}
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

#[cfg(test)]
mod characterization_tests {
    use super::protobuf_bytes;
    use super::protobuf_f32;
    use super::protobuf_f32s;
    use super::protobuf_floats;
    use super::protobuf_messages;
    use super::protobuf_string;
    use super::protobuf_varint;
    use super::protobuf_varints;
    use super::signed_i32;

    // Field 1 length-delimited "abc", then field 2 length-delimited
    // declaring 5 bytes with only "xy" present.
    const TRUNCATED_LD: &[u8] =
        &[0x0a, 3, b'a', b'b', b'c', 0x12, 5, b'x', b'y'];
    // Field 1 fixed32 1.5, then field 2 fixed32 with only 2 of 4 bytes.
    const TRUNCATED_FIXED32: &[u8] =
        &[0x0d, 0x00, 0x00, 0xc0, 0x3f, 0x15, 0x00, 0x00];
    // Field 1 varint 42, then field 2 varint truncated mid-value.
    const TRUNCATED_VARINT: &[u8] = &[0x08, 42, 0x10, 0x80];

    #[test]
    fn truncated_length_delimited_tail() {
        assert_eq!(protobuf_bytes(TRUNCATED_LD, 1), Some(b"abc".to_vec()));
        assert_eq!(protobuf_bytes(TRUNCATED_LD, 2), None);
        assert_eq!(protobuf_string(TRUNCATED_LD, 1), Some("abc".to_owned()));
        assert_eq!(protobuf_string(TRUNCATED_LD, 2), None);
        assert_eq!(protobuf_messages(TRUNCATED_LD, 1), [b"abc".to_vec()]);
        assert_eq!(protobuf_messages(TRUNCATED_LD, 2), [] as [Vec<u8>; 0]);
    }

    #[test]
    fn truncated_length_delimited_tail_after_a_varint() {
        let mut bytes = vec![0x08, 42];
        bytes.extend_from_slice(&TRUNCATED_LD[5..]);
        assert_eq!(protobuf_varint(&bytes, 1), Some(42));
        assert_eq!(protobuf_varint(&bytes, 2), None);
        assert_eq!(protobuf_varint(&bytes, 9), None);
    }

    #[test]
    fn truncated_fixed32_tail() {
        assert_eq!(protobuf_f32(TRUNCATED_FIXED32, 1), Some(1.5));
        assert_eq!(protobuf_f32(TRUNCATED_FIXED32, 2), None);
        assert_eq!(protobuf_floats(TRUNCATED_FIXED32, 1), [1.5]);
        assert_eq!(protobuf_floats(TRUNCATED_FIXED32, 2), [] as [f32; 0]);
        assert_eq!(protobuf_f32s(TRUNCATED_FIXED32, 1), [1.5]);
        assert_eq!(protobuf_f32s(TRUNCATED_FIXED32, 2), [] as [f32; 0]);
    }

    #[test]
    fn repeated_readers_keep_values_before_a_truncated_fixed32() {
        let bytes = [0x0d, 0x00, 0x00, 0xc0, 0x3f, 0x0d, 0x00, 0x00];
        assert_eq!(protobuf_floats(&bytes, 1), [1.5]);
        assert_eq!(protobuf_f32s(&bytes, 1), [1.5]);
    }

    #[test]
    fn truncated_varint_tail() {
        assert_eq!(protobuf_varint(TRUNCATED_VARINT, 1), Some(42));
        assert_eq!(protobuf_varint(TRUNCATED_VARINT, 2), None);
        let repeated = [0x08, 1, 0x08, 0x80];
        assert_eq!(protobuf_varints(&repeated, 1), [1]);
    }

    #[test]
    fn truncated_tag_tail_keeps_collected_values() {
        let bytes = [0x08, 1, 0x80];
        assert_eq!(protobuf_varint(&bytes, 1), Some(1));
        assert_eq!(protobuf_varint(&bytes, 9), None);
        assert_eq!(protobuf_bytes(&bytes, 9), None);
        assert_eq!(protobuf_varints(&bytes, 1), [1]);
        assert_eq!(protobuf_messages(&bytes, 1), [] as [Vec<u8>; 0]);
    }

    #[test]
    fn truncated_packed_tails() {
        // Field 1 packed floats, then field 2 packed declaring 8 bytes
        // with only one float present.
        let mut floats = vec![0x0a, 4, 0x00, 0x00, 0xc0, 0x3f];
        floats.extend_from_slice(&[0x12, 8, 0x00, 0x00, 0xc0, 0x3f]);
        assert_eq!(protobuf_floats(&floats, 1), [1.5]);
        assert_eq!(protobuf_floats(&floats, 2), [] as [f32; 0]);
        assert_eq!(protobuf_f32s(&floats, 1), [1.5]);
        assert_eq!(protobuf_f32s(&floats, 2), [] as [f32; 0]);
        // Field 1 packed varints, then field 2 packed truncated.
        let varints = [0x0a, 2, 1, 2, 0x12, 3, 3];
        assert_eq!(protobuf_varints(&varints, 1), [1, 2]);
        assert_eq!(protobuf_varints(&varints, 2), [] as [u64; 0]);
    }

    #[test]
    fn packed_inner_truncation() {
        // Packed varints: the second inner varint never terminates.
        let varints = [0x0a, 3, 1, 0x80, 0x80];
        assert_eq!(protobuf_varints(&varints, 1), [1]);
        // A packed float payload that is not a multiple of four bytes
        // contributes nothing to protobuf_floats, while protobuf_f32s
        // keeps the whole chunks.
        let floats = [0x0a, 6, 0x00, 0x00, 0xc0, 0x3f, 0x00, 0x00];
        assert_eq!(protobuf_floats(&floats, 1), [] as [f32; 0]);
        assert_eq!(protobuf_f32s(&floats, 1), [1.5]);
    }

    #[test]
    fn signed_i32_reinterprets_the_bits() {
        for unsigned in [
            0_u32,
            1,
            2_147_483_646,
            2_147_483_647,
            2_147_483_648,
            3_000_000_000,
            u32::MAX - 1,
            u32::MAX,
        ] {
            assert_eq!(
                signed_i32(unsigned),
                i32::from_le_bytes(unsigned.to_le_bytes()),
                "{unsigned}"
            );
        }
    }
}
