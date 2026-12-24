use std::fs::File;
use std::io::Read as _;
use zip::ZipArchive;

use zstd::stream::Decoder;
use zstd::stream::encode_all;

use crate::FormatError;
use crate::error::io_error;
use crate::error::zip_error;

pub(super) const MAX_ENTRY_BYTES: u64 = 1 << 30;

const ZSTD_MAGIC: &[u8] = &[0x28, 0xB5, 0x2F, 0xFD];

fn decode_capped(bytes: &[u8], context: &str) -> Result<Vec<u8>, FormatError> {
    let decoder = Decoder::new(bytes)
        .map_err(io_error(format!("cannot decompress package {context}")))?;
    let mut out = Vec::new();
    decoder
        .take(MAX_ENTRY_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(io_error(format!("cannot decompress package {context}")))?;
    if u64::try_from(out.len()).unwrap_or(u64::MAX) > MAX_ENTRY_BYTES {
        return Err(FormatError::new(format!(
            "package {context} exceeds the maximum entry size"
        )));
    }
    Ok(out)
}

pub(super) fn encode_zstd(bytes: &[u8]) -> Result<Vec<u8>, FormatError> {
    encode_all(bytes, 1).map_err(io_error("cannot compress package data"))
}

pub(super) fn decode_versioned(
    bytes: Vec<u8>,
    compressed: bool,
    context: &str,
) -> Result<Vec<u8>, FormatError> {
    if compressed {
        decode_capped(&bytes, context)
    } else {
        Ok(bytes)
    }
}

pub(super) fn maybe_decompress(bytes: Vec<u8>) -> Result<Vec<u8>, FormatError> {
    if bytes.starts_with(ZSTD_MAGIC) {
        decode_capped(&bytes, "zstd package data")
    } else {
        Ok(bytes)
    }
}

pub(super) fn read_bytes(
    archive: &mut ZipArchive<File>,
    name: &str,
) -> Result<Vec<u8>, FormatError> {
    let entry = archive
        .by_name(name)
        .map_err(zip_error(format!("cannot read package entry '{name}'")))?;
    if entry.size() > MAX_ENTRY_BYTES {
        return Err(FormatError::new(format!(
            "package entry '{name}' exceeds the maximum entry size"
        )));
    }
    let mut bytes = Vec::new();
    entry
        .take(MAX_ENTRY_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error(format!("cannot read package entry '{name}'")))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_ENTRY_BYTES {
        return Err(FormatError::new(format!(
            "package entry '{name}' exceeds the maximum entry size"
        )));
    }
    Ok(bytes)
}
