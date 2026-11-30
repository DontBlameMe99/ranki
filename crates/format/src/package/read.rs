//! Reading the collection and media entries out of a package archive.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::io::Write;
use std::path::Path;

use tempfile::Builder;
use tempfile::NamedTempFile;
use zip::ZipArchive;

use crate::FormatError;
use crate::error::io_error;
use crate::error::zip_error;
use crate::media::MediaEntry;

use super::compression::decode_versioned;
use super::media::read_media_entries;
use super::version::PackageVersion;

pub struct ApkgPackage {
    pub collection: NamedTempFile,
    pub media: Vec<MediaEntry>,
}

pub fn read_apkg(
    package: &Path,
    scratch_dir: &Path,
) -> Result<ApkgPackage, FormatError> {
    let file = File::open(package).map_err(io_error(format!(
        "cannot open package {}",
        package.display()
    )))?;
    let mut archive = ZipArchive::new(file).map_err(zip_error(format!(
        "malformed apkg package {}",
        package.display()
    )))?;
    let names = entry_names(&archive)?;
    let version = read_version(&mut archive, &names)?;
    let collection_name = version.collection_name();
    if !names.contains(collection_name) {
        return Err(FormatError::new(format!(
            "package is missing {collection_name}"
        )));
    }
    let collection_bytes = decode_versioned(
        read_bytes(&mut archive, collection_name)?,
        version.zstd(),
        "collection",
    )?;
    let media = read_media_entries(&mut archive, &names, version)?;
    let collection = write_temp_collection(&collection_bytes, scratch_dir)?;

    Ok(ApkgPackage { collection, media })
}

#[expect(
    clippy::excessive_nesting,
    reason = "protobuf field handling is clearer inline"
)]
pub(super) fn read_version(
    archive: &mut ZipArchive<File>,
    names: &BTreeSet<String>,
) -> Result<PackageVersion, FormatError> {
    if !names.contains("meta") {
        return Ok(if names.contains("collection.anki21b") {
            PackageVersion::Latest
        } else if names.contains("collection.anki21") {
            PackageVersion::Legacy2
        } else {
            PackageVersion::Legacy1
        });
    }
    let bytes = read_bytes(archive, "meta")?;

    let mut offset = 0;
    let mut version = None;
    while offset < bytes.len() {
        let (tag, next) = read_varint(&bytes, offset)?;
        offset = next;
        let field = tag >> 3;
        match tag & 0x07 {
            0 => {
                let (value, next) = read_varint(&bytes, offset)?;
                offset = next;
                if field == 1 {
                    version = Some(
                        PackageVersion::from_byte(value).ok_or_else(|| {
                            FormatError::new(format!(
                                "unsupported package version: {value}"
                            ))
                        })?,
                    );
                }
            }
            1 => offset = offset.checked_add(8).ok_or_else(invalid_meta)?,
            2 => {
                let (length, next) = read_varint(&bytes, offset)?;
                offset = next
                    .checked_add(
                        usize::try_from(length).map_err(|_| invalid_meta())?,
                    )
                    .ok_or_else(invalid_meta)?;
                if offset > bytes.len() {
                    return Err(invalid_meta());
                }
            }
            5 => offset = offset.checked_add(4).ok_or_else(invalid_meta)?,
            _ => return Err(invalid_meta()),
        }
    }
    version.ok_or_else(|| FormatError::new("package meta has no version"))
}

pub(super) fn invalid_meta() -> FormatError {
    FormatError::new("invalid package metadata")
}

pub(super) fn read_varint(
    bytes: &[u8],
    mut offset: usize,
) -> Result<(u64, usize), FormatError> {
    let mut value = 0_u64;
    let mut shift = 0_u32;
    loop {
        let byte = *bytes.get(offset).ok_or_else(invalid_meta)?;
        offset = offset.checked_add(1).ok_or_else(invalid_meta)?;
        let part = u64::from(byte & 0x7F)
            .checked_shl(shift)
            .ok_or_else(invalid_meta)?;
        value = value.checked_add(part).ok_or_else(invalid_meta)?;
        if byte & 0x80 == 0 {
            return Ok((value, offset));
        }
        shift = shift.checked_add(7).ok_or_else(invalid_meta)?;
    }
}

pub(super) fn entry_names(
    archive: &ZipArchive<File>,
) -> Result<BTreeSet<String>, FormatError> {
    archive
        .file_names()
        .map(|name| {
            name.map(Cow::into_owned)
                .map_err(zip_error("cannot read package entry names"))
        })
        .collect()
}

pub(super) fn read_bytes(
    archive: &mut ZipArchive<File>,
    name: &str,
) -> Result<Vec<u8>, FormatError> {
    let mut entry = archive
        .by_name(name)
        .map_err(zip_error(format!("cannot read package entry '{name}'")))?;
    let mut bytes = Vec::new();
    entry
        .read_to_end(&mut bytes)
        .map_err(io_error(format!("cannot read package entry '{name}'")))?;
    Ok(bytes)
}

pub(super) fn write_temp_collection(
    bytes: &[u8],
    scratch_dir: &Path,
) -> Result<NamedTempFile, FormatError> {
    let mut file = Builder::new()
        .prefix(".ranki-import-")
        .suffix(".anki2")
        .tempfile_in(scratch_dir)
        .map_err(io_error("cannot create temporary collection"))?;
    file.write_all(bytes)
        .map_err(io_error("cannot write temporary collection"))?;
    file.flush()
        .map_err(io_error("cannot flush temporary collection"))?;
    Ok(file)
}
