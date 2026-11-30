//! The media mapping a package carries and the media files it lists.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::str;

use zip::ZipArchive;
use zip::result::ZipError;

use crate::FormatError;
use crate::error::io_error;
use crate::error::json_error;
use crate::error::zip_error;
use crate::media::MediaEntry;
use crate::media::MediaFile;
use crate::media::sanitize_filename;
use crate::media::sha1_bytes;
use crate::media::write_new_file;

use super::compression::decode_versioned;
use super::compression::maybe_decompress;
use super::read::read_bytes;
use super::read::read_varint;
use super::version::PackageVersion;

fn append_varint(bytes: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        let byte = u8::try_from(value & 0x7F).unwrap_or_default();
        bytes.push(byte | 0x80);
        value >>= 7;
    }
    bytes.push(u8::try_from(value & 0x7F).unwrap_or_default());
}

fn append_bytes_field(bytes: &mut Vec<u8>, field: u32, value: &[u8]) {
    append_varint(bytes, u64::from(field) << 3 | 2);
    append_varint(bytes, u64::try_from(value.len()).unwrap_or_default());
    bytes.extend_from_slice(value);
}

fn append_varint_field(bytes: &mut Vec<u8>, field: u32, value: u64) {
    append_varint(bytes, u64::from(field) << 3);
    append_varint(bytes, value);
}

pub(super) fn is_media_entry(name: &str) -> bool {
    name.starts_with("media/") && !name.ends_with('/')
}

pub(super) fn extract_media_file(
    archive: &mut ZipArchive<File>,
    media_dir: &Path,
    (entry, name): (&str, &str),
) -> Result<(), FormatError> {
    let filename = sanitize_filename(name);
    if filename.is_empty() {
        return Err(FormatError::new(format!(
            "invalid media filename in package: '{name}'"
        )));
    }
    let target = media_dir.join(filename);
    if target.exists() {
        return Ok(());
    }
    let bytes = maybe_decompress(read_bytes(archive, entry)?)?;
    write_new_file(&target, &bytes, &target.display().to_string())
}

struct MappingEntry {
    index: usize,
    name: String,
    size: Option<u32>,
    sha1: Option<[u8; 20]>,
}

pub(super) fn read_media_entries(
    archive: &mut ZipArchive<File>,
    names: &BTreeSet<String>,
    version: PackageVersion,
) -> Result<Vec<MediaEntry>, FormatError> {
    let bytes = match archive.by_name("media") {
        Ok(mut file) => {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)
                .map_err(io_error("cannot read media mapping"))?;
            decode_versioned(bytes, version.zstd(), "media mapping")?
        }
        Err(ZipError::FileNotFound) => Vec::new(),
        Err(error) => {
            return Err(zip_error("cannot read media mapping")(error));
        }
    };
    let mapping = if version.protobuf_media_map() {
        parse_protobuf_mapping(&bytes)?
    } else {
        parse_legacy_mapping(&bytes)?
    };
    let mut media = Vec::new();
    for entry in mapping {
        if !names.contains(&entry.index.to_string()) {
            return Err(FormatError::new(format!(
                "media entry '{}' is missing from package",
                entry.index
            )));
        }
        let bytes = decode_versioned(
            read_bytes(archive, &entry.index.to_string())?,
            version.zstd(),
            "media file",
        )?;
        if let Some(size) = entry.size
            && u64::try_from(bytes.len()).unwrap_or_default() != u64::from(size)
        {
            return Err(FormatError::new(format!(
                "media file '{}' has the wrong size",
                entry.name
            )));
        }
        if let Some(expected) = entry.sha1
            && sha1_bytes(&bytes) != expected
        {
            return Err(FormatError::new(format!(
                "media file '{}' has the wrong checksum",
                entry.name
            )));
        }
        media.push(MediaEntry::new(entry.name, bytes));
    }
    Ok(media)
}

fn parse_legacy_mapping(
    bytes: &[u8],
) -> Result<Vec<MappingEntry>, FormatError> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let map: BTreeMap<String, String> = serde_json::from_slice(bytes)
        .map_err(|_| FormatError::new("invalid media mapping in package"))?;
    let mut entries = Vec::new();
    for (raw_index, name) in map {
        let index = raw_index.parse::<usize>().map_err(|_| {
            FormatError::new("invalid media entry index in package")
        })?;
        if sanitize_filename(&name).is_empty() {
            return Err(FormatError::new("invalid media filename in package"));
        }
        entries.push(MappingEntry {
            index,
            name,
            size: None,
            sha1: None,
        });
    }
    entries.sort_by_key(|entry| entry.index);
    Ok(entries)
}

fn parse_protobuf_mapping(
    bytes: &[u8],
) -> Result<Vec<MappingEntry>, FormatError> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    let mut offset = 0;
    while offset < bytes.len() {
        let (tag, next) = read_varint(bytes, offset)?;
        offset = next;
        if tag >> 3 != 1 || tag & 0x07 != 2 {
            return Err(invalid_media_mapping());
        }
        let (raw_length, next) = read_varint(bytes, offset)?;
        offset = next;
        let length =
            usize::try_from(raw_length).map_err(|_| invalid_media_mapping())?;
        let end = offset
            .checked_add(length)
            .ok_or_else(invalid_media_mapping)?;
        let message =
            bytes.get(offset..end).ok_or_else(invalid_media_mapping)?;
        offset = end;
        entries.push(parse_media_entry(message, entries.len())?);
    }
    Ok(entries)
}

#[expect(
    clippy::excessive_nesting,
    reason = "protobuf field handling is clearer inline"
)]
fn parse_media_entry(
    message: &[u8],
    fallback_index: usize,
) -> Result<MappingEntry, FormatError> {
    let mut offset = 0;
    let mut name = None;
    let mut size = None;
    let mut sha1 = None;
    let mut index = None;
    while offset < message.len() {
        let (tag, next) = read_varint(message, offset)?;
        offset = next;
        let field = tag >> 3;
        match tag & 0x07 {
            0 => {
                let (value, next) = read_varint(message, offset)?;
                offset = next;
                if field == 2 {
                    size = Some(
                        u32::try_from(value)
                            .map_err(|_| invalid_media_mapping())?,
                    );
                } else if field == 255 {
                    index = Some(
                        usize::try_from(value)
                            .map_err(|_| invalid_media_mapping())?,
                    );
                }
            }
            2 => {
                let (raw_length, next) = read_varint(message, offset)?;
                offset = next;
                let length = usize::try_from(raw_length)
                    .map_err(|_| invalid_media_mapping())?;
                let end = offset
                    .checked_add(length)
                    .ok_or_else(invalid_media_mapping)?;
                let value = message
                    .get(offset..end)
                    .ok_or_else(invalid_media_mapping)?;
                offset = end;
                match field {
                    1 => {
                        name = Some(
                            str::from_utf8(value)
                                .map_err(|_| invalid_media_mapping())?
                                .to_owned(),
                        );
                    }
                    3 => {
                        let mut hash = [0_u8; 20];
                        if value.len() != hash.len() {
                            return Err(invalid_media_mapping());
                        }
                        hash.copy_from_slice(value);
                        sha1 = Some(hash);
                    }
                    _ => {}
                }
            }
            _ => return Err(invalid_media_mapping()),
        }
    }
    let original_name = name.ok_or_else(invalid_media_mapping)?;
    if sanitize_filename(&original_name).is_empty() {
        return Err(invalid_media_mapping());
    }
    let file_size = size.unwrap_or_default();
    let file_sha1 = sha1.ok_or_else(invalid_media_mapping)?;
    Ok(MappingEntry {
        index: index.unwrap_or(fallback_index),
        name: original_name,
        size: Some(file_size),
        sha1: Some(file_sha1),
    })
}

fn invalid_media_mapping() -> FormatError {
    FormatError::new("invalid media mapping in package")
}

fn legacy_media_mapping(names: &[String]) -> BTreeMap<String, String> {
    names
        .iter()
        .enumerate()
        .map(|(index, name)| (index.to_string(), name.clone()))
        .collect()
}

fn media_too_large() -> FormatError {
    FormatError::new("media file is too large for a package")
}

pub(super) fn read_media_bytes(
    media: &MediaFile,
    version: PackageVersion,
) -> Result<Vec<u8>, FormatError> {
    let context = format!("cannot read media file {}", media.path.display());
    if version.protobuf_media_map() {
        let metadata =
            fs::metadata(&media.path).map_err(io_error(context.clone()))?;
        if metadata.len() > u64::from(u32::MAX) {
            return Err(media_too_large());
        }
    }
    fs::read(&media.path).map_err(io_error(context))
}

pub(super) struct MediaMappingBuilder {
    version: PackageVersion,
    names: Vec<String>,
    protobuf: Vec<u8>,
}

impl MediaMappingBuilder {
    pub(super) const fn new(version: PackageVersion) -> Self {
        Self {
            version,
            names: Vec::new(),
            protobuf: Vec::new(),
        }
    }

    pub(super) fn push(
        &mut self,
        media: &MediaFile,
        bytes: &[u8],
    ) -> Result<(), FormatError> {
        if self.version.protobuf_media_map() {
            let size =
                u32::try_from(bytes.len()).map_err(|_| media_too_large())?;
            let mut entry = Vec::new();
            append_bytes_field(&mut entry, 1, media.name.as_bytes());
            append_varint_field(&mut entry, 2, u64::from(size));
            append_bytes_field(&mut entry, 3, &sha1_bytes(bytes));
            append_bytes_field(&mut self.protobuf, 1, &entry);
        } else {
            self.names.push(media.name.clone());
        }
        Ok(())
    }

    pub(super) fn finish(self) -> Result<Vec<u8>, FormatError> {
        if self.version.protobuf_media_map() {
            Ok(self.protobuf)
        } else {
            serde_json::to_vec(&legacy_media_mapping(&self.names))
                .map_err(json_error("cannot encode media mapping"))
        }
    }
}
