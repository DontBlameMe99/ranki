//! Hex encoding used to keep raw Anki config blobs in schema-11 JSON.

/// Encodes bytes as lowercase hex.
#[must_use]
pub fn encode_hex(bytes: &[u8]) -> String {
    hex::encode(bytes)
}

/// Decodes hex produced by [`encode_hex`].
#[must_use]
pub fn decode_hex(text: &str) -> Option<Vec<u8>> {
    hex::decode(text).ok()
}
