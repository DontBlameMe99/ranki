//! Reading the collection and media entries out of a package archive.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fs;
use std::fs::File;
use std::io::BufReader;
use std::io::Error as IoError;
use std::io::Read;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::path::PathBuf;

use tempfile::Builder;
use tempfile::TempDir;
use zip::ZipArchive;

use crate::FormatError;
use crate::error::io_error;
use crate::error::zip_error;
use crate::media::MediaEntry;
use ranki_storage::read_varint;

use super::compression::MAX_ENTRY_BYTES;
use super::media::read_media_entries;
use super::version::PackageVersion;

pub(super) const PACKAGE_KIND_APKG: &str = ".ranki-apkg";
pub(super) const PACKAGE_KIND_COLPKG: &str = ".ranki-colpkg";

/// Package kind recorded in the ZIP by `ranki-format`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageKind {
    Apkg,
    Colpkg,
    /// A valid package without a Ranki kind marker.
    Unknown,
}

/// Opens a package and reads its version and collection entry name.
///
/// `malformed` names the package kind in the zip error, as callers have
/// always worded it.
#[expect(
    clippy::type_complexity,
    reason = "one opened package is its archive, entry names, version, and collection entry"
)]
pub(super) fn open_package(
    package: &Path,
    malformed: &str,
) -> Result<
    (
        ZipArchive<File>,
        BTreeSet<String>,
        PackageVersion,
        &'static str,
    ),
    FormatError,
> {
    let file = File::open(package).map_err(io_error(format!(
        "cannot open package {}",
        package.display()
    )))?;
    let mut archive = ZipArchive::new(file)
        .map_err(zip_error(format!("{malformed} {}", package.display())))?;
    let names = entry_names(&archive)?;
    let version = read_version(&mut archive, &names)?;
    let collection_name = version.collection_name();
    if !names.contains(collection_name) {
        return Err(FormatError::new(format!(
            "package is missing {collection_name}"
        )));
    }
    Ok((archive, names, version, collection_name))
}
/// Detect an Anki package's kind from its ZIP contents.
///
/// The kind markers are written by this crate. Anki packages and older
/// Ranki packages have no marker and return [`PackageKind::Unknown`].
///
/// # Errors
///
/// Returns an error when the package is unreadable, unsupported, or carries
/// conflicting kind markers.
pub fn detect_package_kind(package: &Path) -> Result<PackageKind, FormatError> {
    let (_, names, _, _) = open_package(package, "malformed package")?;
    kind_from_names(&names)
}

fn kind_from_names(
    names: &BTreeSet<String>,
) -> Result<PackageKind, FormatError> {
    match (
        names.contains(PACKAGE_KIND_APKG),
        names.contains(PACKAGE_KIND_COLPKG),
    ) {
        (true, false) => Ok(PackageKind::Apkg),
        (false, true) => Ok(PackageKind::Colpkg),
        (false, false) => Ok(PackageKind::Unknown),
        (true, true) => Err(FormatError::new(
            "package has conflicting apkg and colpkg markers",
        )),
    }
}

pub struct ApkgPackage {
    _scratch: TempDir,
    collection: PathBuf,
    kind: PackageKind,
    pub media: Vec<MediaEntry>,
}

impl ApkgPackage {
    /// Path to the collection extracted from the package.
    pub fn path(&self) -> &Path {
        &self.collection
    }

    /// Kind recorded in the same archive read that produced this package.
    ///
    /// Callers use this instead of re-reading the package path, so a file
    /// swapped between classification and extraction cannot change the outcome.
    pub const fn kind(&self) -> PackageKind {
        self.kind
    }
}

pub fn read_apkg(
    package: &Path,
    scratch_dir: &Path,
    with_media: bool,
) -> Result<ApkgPackage, FormatError> {
    let (mut archive, names, version, collection_name) =
        open_package(package, "malformed apkg package")?;
    let media = if with_media {
        read_media_entries(&mut archive, &names, version)?
    } else {
        Vec::new()
    };
    let kind = kind_from_names(&names)?;
    let (scratch, collection) = write_temp_collection(
        &mut archive,
        collection_name,
        version.zstd(),
        scratch_dir,
    )?;

    Ok(ApkgPackage {
        _scratch: scratch,
        collection,
        kind,
        media,
    })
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
        let tag = read_varint(&bytes, &mut offset).ok_or_else(invalid_meta)?;
        let field = tag >> 3;
        match tag & 0x07 {
            0 => {
                let value = read_varint(&bytes, &mut offset)
                    .ok_or_else(invalid_meta)?;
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
                let length = read_varint(&bytes, &mut offset)
                    .ok_or_else(invalid_meta)?;
                offset = offset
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

pub(super) fn entry_names(
    archive: &ZipArchive<File>,
) -> Result<BTreeSet<String>, FormatError> {
    let names = archive
        .file_names()
        .map(|name| {
            name.map(Cow::into_owned)
                .map_err(zip_error("cannot read package entry names"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let unique: BTreeSet<String> = names.iter().cloned().collect();
    // A repeated entry name would silently resolve last-wins in the zip
    // index, so the package could show one collection and import another.
    if unique.len() != names.len() {
        return Err(FormatError::new(
            "package contains a duplicate entry name",
        ));
    }
    Ok(unique)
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

#[expect(
    clippy::too_many_arguments,
    reason = "archive, entry, compression and scratch directory are the inputs"
)]
pub(super) fn write_temp_collection(
    archive: &mut ZipArchive<File>,
    name: &str,
    compressed: bool,
    scratch_dir: &Path,
) -> Result<(TempDir, PathBuf), FormatError> {
    let directory = Builder::new()
        .prefix(".ranki-import-")
        .tempdir_in(scratch_dir)
        .map_err(io_error("cannot create temporary collection directory"))?;
    let path = directory.path().join("collection.anki2");
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options
        .open(&path)
        .map_err(io_error("cannot create temporary collection"))?;
    let entry = archive
        .by_name(name)
        .map_err(zip_error(format!("cannot read package entry '{name}'")))?;
    if entry.size() > MAX_ENTRY_BYTES {
        return Err(FormatError::new(format!(
            "package entry '{name}' exceeds the maximum entry size"
        )));
    }
    let mut buffered = BufReader::with_capacity(256 * 1024, entry);
    let mut reader: Box<dyn Read + '_> = if compressed {
        Box::new(
            zstd::stream::Decoder::new(&mut buffered)
                .map_err(io_error("cannot decompress package collection"))?,
        )
    } else {
        Box::new(&mut buffered)
    };
    let stream_error = |error: IoError| {
        if compressed {
            io_error("cannot decompress package collection")(error)
        } else {
            io_error(format!("cannot read package entry '{name}'"))(error)
        }
    };
    // A wide manual buffer: io::copy through the take adapter reads in
    // small chunks, which taxes the zip inflater per call.
    let mut buffer = vec![0_u8; 256 * 1024];
    let mut written = 0_u64;
    loop {
        let count = reader.read(&mut buffer).map_err(stream_error)?;
        if count == 0 {
            break;
        }
        written =
            written.saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
        if written > MAX_ENTRY_BYTES {
            return Err(FormatError::new(format!(
                "package entry '{name}' exceeds the maximum entry size"
            )));
        }
        file.write_all(buffer.get(..count).unwrap_or_default())
            .map_err(io_error("cannot write temporary collection"))?;
    }
    file.flush()
        .map_err(io_error("cannot flush temporary collection"))?;
    drop(file);
    Ok((directory, path))
}
