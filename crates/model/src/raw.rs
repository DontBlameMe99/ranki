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

#[cfg(test)]
mod tests {
    use super::decode_hex;
    use super::encode_hex;

    #[test]
    fn round_trips_raw_config_bytes() {
        let bytes = vec![0, 1, 9, 10, 15, 16, 255];
        let encoded = encode_hex(&bytes);
        assert_eq!(encoded, "0001090a0f10ff");
        assert_eq!(decode_hex(&encoded), Some(bytes));
        assert_eq!(decode_hex("abc"), None);
    }
}
