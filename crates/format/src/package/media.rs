//! The media mapping a package carries and the media files it lists.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use prost::Message;
use prost_reflect::DynamicMessage;
use prost_reflect::Value;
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
use crate::proto;

use super::compression::MAX_ENTRY_BYTES;
use super::compression::decode_versioned;
use super::compression::maybe_decompress;
use super::read::read_bytes;
use super::version::PackageVersion;

pub(super) const MEDIA_ENTRIES: &str = "anki.import_export.MediaEntries";
const MEDIA_ENTRY: &str = "anki.import_export.MediaEntries.MediaEntry";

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
    let bytes = maybe_decompress(read_bytes(archive, entry)?)?;
    if target.exists() {
        let existing = fs::read(&target)
            .map_err(io_error(format!("cannot read {}", target.display())))?;
        if existing == bytes {
            return Ok(());
        }
        return Err(FormatError::new(format!(
            "media filename collision in package: '{name}'"
        )));
    }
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
        Ok(file) => {
            if file.size() > MAX_ENTRY_BYTES {
                return Err(FormatError::new(
                    "media mapping exceeds the maximum entry size",
                ));
            }
            let mut bytes = Vec::new();
            file.take(MAX_ENTRY_BYTES + 1)
                .read_to_end(&mut bytes)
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
    let mut seen_indices = BTreeSet::new();
    for entry in mapping {
        // Aliases such as "01" parse to the same index. Reading the entry
        // once per alias would multiply its bytes in memory.
        if !seen_indices.insert(entry.index) {
            return Err(FormatError::new(format!(
                "duplicate media entry index '{}' in package",
                entry.index
            )));
        }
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
        media.push(MediaEntry {
            name: entry.name,
            bytes,
        });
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
    let mapping = DynamicMessage::decode(proto::message(MEDIA_ENTRIES), bytes)
        .map_err(|_| invalid_media_mapping())?;
    let Some(Value::List(entries)) =
        mapping.get_field_by_name("entries").map(Cow::into_owned)
    else {
        return Err(invalid_media_mapping());
    };
    entries
        .into_iter()
        .enumerate()
        .map(|(index, entry)| parse_media_entry(entry, index))
        .collect()
}

fn parse_media_entry(
    value: Value,
    fallback_index: usize,
) -> Result<MappingEntry, FormatError> {
    let Value::Message(entry) = value else {
        return Err(invalid_media_mapping());
    };
    let Some(Value::String(name)) =
        entry.get_field_by_name("name").map(Cow::into_owned)
    else {
        return Err(invalid_media_mapping());
    };
    if sanitize_filename(&name).is_empty() {
        return Err(invalid_media_mapping());
    }
    let Some(Value::Bytes(digest)) =
        entry.get_field_by_name("sha1").map(Cow::into_owned)
    else {
        return Err(invalid_media_mapping());
    };
    let sha1: [u8; 20] = digest
        .as_ref()
        .try_into()
        .map_err(|_| invalid_media_mapping())?;
    let Some(Value::U32(size)) =
        entry.get_field_by_name("size").map(Cow::into_owned)
    else {
        return Err(invalid_media_mapping());
    };
    let index = if entry.has_field_by_name("legacy_zip_filename") {
        let Some(Value::U32(index)) = entry
            .get_field_by_name("legacy_zip_filename")
            .map(Cow::into_owned)
        else {
            return Err(invalid_media_mapping());
        };
        usize::try_from(index).map_err(|_| invalid_media_mapping())?
    } else {
        fallback_index
    };
    Ok(MappingEntry {
        index,
        name,
        size: Some(size),
        sha1: Some(sha1),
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
    entries: Vec<DynamicMessage>,
}

impl MediaMappingBuilder {
    pub(super) const fn new(version: PackageVersion) -> Self {
        Self {
            version,
            names: Vec::new(),
            entries: Vec::new(),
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
            let sha1 = sha1_bytes(bytes);
            let mut entry = DynamicMessage::new(proto::message(MEDIA_ENTRY));
            set_field(&mut entry, "name", Value::String(media.name.clone()))?;
            set_field(&mut entry, "size", Value::U32(size))?;
            set_field(&mut entry, "sha1", Value::Bytes(sha1.to_vec().into()))?;
            self.entries.push(entry);
        } else {
            self.names.push(media.name.clone());
        }
        Ok(())
    }

    pub(super) fn finish(self) -> Result<Vec<u8>, FormatError> {
        if self.version.protobuf_media_map() {
            encode_mapping(self.entries)
        } else {
            serde_json::to_vec(&legacy_media_mapping(&self.names))
                .map_err(json_error("cannot encode media mapping"))
        }
    }
}

fn encode_mapping(
    entries: Vec<DynamicMessage>,
) -> Result<Vec<u8>, FormatError> {
    let mut mapping = DynamicMessage::new(proto::message(MEDIA_ENTRIES));
    let values: Vec<Value> = entries.into_iter().map(Value::Message).collect();
    set_field(&mut mapping, "entries", Value::List(values))?;
    let mut bytes = Vec::new();
    mapping.encode(&mut bytes).map_err(|_| mapping_error())?;
    Ok(bytes)
}

fn mapping_error() -> FormatError {
    FormatError::new("cannot encode media mapping in package")
}

fn set_field(
    message: &mut DynamicMessage,
    name: &str,
    value: Value,
) -> Result<(), FormatError> {
    message
        .try_set_field_by_name(name, value)
        .map_err(|_| mapping_error())
}
