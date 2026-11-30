//! zstd framing for the latest package format.

use zstd::stream::decode_all;
use zstd::stream::encode_all;

use crate::FormatError;
use crate::error::io_error;

const ZSTD_MAGIC: &[u8] = &[0x28, 0xB5, 0x2F, 0xFD];

pub(super) fn encode_zstd(bytes: &[u8]) -> Result<Vec<u8>, FormatError> {
    encode_all(bytes, 0).map_err(io_error("cannot compress package data"))
}

pub(super) fn decode_versioned(
    bytes: Vec<u8>,
    compressed: bool,
    context: &str,
) -> Result<Vec<u8>, FormatError> {
    if compressed {
        decode_all(bytes.as_slice())
            .map_err(io_error(format!("cannot decompress package {context}")))
    } else {
        Ok(bytes)
    }
}

pub(super) fn maybe_decompress(bytes: Vec<u8>) -> Result<Vec<u8>, FormatError> {
    if bytes.starts_with(ZSTD_MAGIC) {
        decode_all(bytes.as_slice())
            .map_err(io_error("cannot decompress zstd package data"))
    } else {
        Ok(bytes)
    }
}
