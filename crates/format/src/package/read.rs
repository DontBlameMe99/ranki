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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageKind {
    Apkg,
    Colpkg,
    Unknown,
}

pub(super) struct OpenedPackage {
    pub(super) archive: ZipArchive<File>,
    pub(super) names: BTreeSet<String>,
    pub(super) version: PackageVersion,
}

pub(super) fn open_package(
    package: &Path,
    malformed: &str,
) -> Result<OpenedPackage, FormatError> {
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
    Ok(OpenedPackage {
        archive,
        names,
        version,
    })
}
pub fn detect_package_kind(package: &Path) -> Result<PackageKind, FormatError> {
    let opened = open_package(package, "malformed package")?;
    kind_from_names(&opened.names)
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
    pub fn path(&self) -> &Path {
        &self.collection
    }

    /// Recorded in the same archive read; re-reading the path could classify one file and extract another.
    pub const fn kind(&self) -> PackageKind {
        self.kind
    }
}

pub fn read_apkg(
    package: &Path,
    scratch_dir: &Path,
    with_media: bool,
) -> Result<ApkgPackage, FormatError> {
    let OpenedPackage {
        mut archive,
        names,
        version,
    } = open_package(package, "malformed apkg package")?;
    let media = if with_media {
        read_media_entries(&mut archive, &names, version)?
    } else {
        Vec::new()
    };
    let kind = kind_from_names(&names)?;
    let (scratch, collection) =
        write_temp_collection(&mut archive, version, scratch_dir)?;

    Ok(ApkgPackage {
        _scratch: scratch,
        collection,
        kind,
        media,
    })
}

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
    parse_meta_version(&bytes)?
        .ok_or_else(|| FormatError::new("package meta has no version"))
}

fn parse_meta_version(
    bytes: &[u8],
) -> Result<Option<PackageVersion>, FormatError> {
    let mut offset = 0;
    let mut version = None;
    while offset < bytes.len() {
        let tag = read_varint(bytes, &mut offset).ok_or_else(invalid_meta)?;
        let field = tag >> 3;
        match tag & 0x07 {
            0 => {
                let value =
                    read_varint(bytes, &mut offset).ok_or_else(invalid_meta)?;
                read_meta_scalar(field, value, &mut version)?;
            }
            1 => offset = advance_meta(bytes, offset, 8)?,
            2 => {
                let raw_length =
                    read_varint(bytes, &mut offset).ok_or_else(invalid_meta)?;
                let length =
                    usize::try_from(raw_length).map_err(|_| invalid_meta())?;
                offset = advance_meta(bytes, offset, length)?;
            }
            5 => offset = advance_meta(bytes, offset, 4)?,
            _ => return Err(invalid_meta()),
        }
    }
    Ok(version)
}

fn read_meta_scalar(
    field: u64,
    value: u64,
    version: &mut Option<PackageVersion>,
) -> Result<(), FormatError> {
    if field == 1 {
        let parsed = PackageVersion::from_byte(value).ok_or_else(|| {
            FormatError::new(format!("unsupported package version: {value}"))
        })?;
        *version = Some(parsed);
    }
    Ok(())
}

fn advance_meta(
    bytes: &[u8],
    offset: usize,
    count: usize,
) -> Result<usize, FormatError> {
    let end = offset.checked_add(count).ok_or_else(invalid_meta)?;
    if end > bytes.len() {
        return Err(invalid_meta());
    }
    Ok(end)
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
    // A repeated entry name resolves last-wins in the zip index, so the package could show one collection and import another.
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

pub(super) fn write_temp_collection(
    archive: &mut ZipArchive<File>,
    version: PackageVersion,
    scratch_dir: &Path,
) -> Result<(TempDir, PathBuf), FormatError> {
    let name = version.collection_name();
    let compressed = version.zstd();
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
