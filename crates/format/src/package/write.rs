//! Writing a package archive: entries, media mapping, and the legacy filler.

use std::fs;
use std::io;
use std::io::BufWriter;
use std::io::Seek;
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;

use ranki_model::NewNote;
use ranki_model::Store as _;
use tempfile::Builder;
use zip::CompressionMethod;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::FormatError;
use crate::error::io_error;
use crate::error::zip_error;
use crate::media::MediaFile;
use crate::schema;

use super::compression::encode_zstd;
use super::media::MediaMappingBuilder;
use super::media::read_media_bytes;
use super::read::PACKAGE_KIND_APKG;
use super::read::PACKAGE_KIND_COLPKG;
use super::read::PackageKind;
use super::version::PackageVersion;

#[expect(
    clippy::too_many_arguments,
    reason = "the database, media, destination, version, and kind are inputs"
)]
#[expect(
    clippy::too_many_lines,
    reason = "writing the package entries is linear and clearer inline"
)]
pub fn write_apkg_with_version(
    database_path: &Path,
    media_files: &[MediaFile],
    destination: &Path,
    version: PackageVersion,
    overwrite: bool,
    kind: PackageKind,
) -> Result<(), FormatError> {
    schema::ensure_parent(destination)?;
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temp = Builder::new()
        .prefix(".ranki-export-")
        .suffix(".apkg.tmp")
        .tempfile_in(parent)
        .map_err(io_error(format!(
            "cannot create temporary package in {}",
            parent.display()
        )))?;
    let dummy = dummy_collection()?;
    let mut writer = ZipWriter::new(BufWriter::with_capacity(
        256 * 1024,
        temp.as_file_mut(),
    ));
    write_entry(
        &mut writer,
        "meta",
        &[0x08, version.meta_byte()],
        CompressionMethod::Stored,
    )?;
    let kind_marker = match kind {
        PackageKind::Apkg => PACKAGE_KIND_APKG,
        PackageKind::Colpkg => PACKAGE_KIND_COLPKG,
        PackageKind::Unknown => {
            return Err(FormatError::new(
                "cannot export an unknown package kind",
            ));
        }
    };
    write_entry(&mut writer, kind_marker, &[], CompressionMethod::Stored)?;
    write_collection_entry(&mut writer, database_path, version)?;
    // The dummy only fills the Legacy1 name for older readers. When both
    // names are the same entry it would shadow the real collection.
    if PackageVersion::Legacy1.collection_name() != version.collection_name() {
        write_entry(
            &mut writer,
            PackageVersion::Legacy1.collection_name(),
            dummy,
            CompressionMethod::Stored,
        )?;
    }
    let mut media_mapping = MediaMappingBuilder::new(version);
    for (index, media) in media_files.iter().enumerate() {
        let bytes = read_media_bytes(media, version)?;
        media_mapping.push(media, &bytes)?;
        let name = index.to_string();
        if version.zstd() {
            let encoded = encode_zstd(&bytes)?;
            drop(bytes);
            write_entry(
                &mut writer,
                &name,
                &encoded,
                CompressionMethod::Stored,
            )?;
        } else {
            write_entry(&mut writer, &name, &bytes, CompressionMethod::Stored)?;
        }
    }
    let mapping = media_mapping.finish()?;
    let encoded_mapping = if version.zstd() {
        encode_zstd(&mapping)?
    } else {
        mapping
    };
    write_entry(
        &mut writer,
        "media",
        &encoded_mapping,
        CompressionMethod::Stored,
    )?;

    let mut output = writer
        .finish()
        .map_err(zip_error("cannot finish apkg package"))?;
    output.flush().map_err(io_error(format!(
        "cannot flush package {}",
        destination.display()
    )))?;
    drop(output);

    let persisted = if overwrite {
        temp.persist(destination).map_err(|error| error.error)
    } else {
        temp.persist_noclobber(destination)
            .map_err(|error| error.error)
    };
    persisted.map_err(|error| {
        FormatError::with_source(
            format!("cannot persist package {}", destination.display()),
            error,
        )
    })?;
    Ok(())
}

/// Streams the collection database into its zip entry, compressed on the
/// fly so peak memory stays at chunk size instead of the whole database.
fn write_collection_entry<W: Write + Seek>(
    writer: &mut ZipWriter<W>,
    database_path: &Path,
    version: PackageVersion,
) -> Result<(), FormatError> {
    let name = version.collection_name();
    let mut input = io::BufReader::with_capacity(
        256 * 1024,
        fs::File::open(database_path).map_err(io_error(format!(
            "cannot read export snapshot {}",
            database_path.display()
        )))?,
    );
    if version.zstd() {
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored);
        writer
            .start_file(name, options)
            .map_err(zip_error(format!("cannot add package entry '{name}'")))?;
        let mut encoder = zstd::stream::Encoder::new(&mut *writer, 1)
            .map_err(io_error("cannot compress package data"))?;
        io::copy(&mut input, &mut encoder).map_err(io_error(format!(
            "cannot write package entry '{name}'"
        )))?;
        encoder
            .finish()
            .map_err(io_error("cannot compress package data"))?;
    } else {
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(1));
        writer
            .start_file(name, options)
            .map_err(zip_error(format!("cannot add package entry '{name}'")))?;
        io::copy(&mut input, writer).map_err(io_error(format!(
            "cannot write package entry '{name}'"
        )))?;
    }
    Ok(())
}

static DUMMY_COLLECTION: OnceLock<Result<Vec<u8>, String>> = OnceLock::new();

fn dummy_collection() -> Result<&'static [u8], FormatError> {
    match DUMMY_COLLECTION.get_or_init(|| {
        build_dummy_collection().map_err(|error| error.to_string())
    }) {
        Ok(bytes) => Ok(bytes.as_slice()),
        Err(error) => Err(FormatError::new(error.clone())),
    }
}

fn build_dummy_collection() -> Result<Vec<u8>, FormatError> {
    let directory = Builder::new()
        .prefix(".ranki-dummy-")
        .tempdir()
        .map_err(io_error("cannot create dummy collection"))?;
    let path = directory.path().join("collection.anki2");
    let mut collection =
        ranki_storage::Collection::create(&path).map_err(|error| {
            FormatError::with_source("cannot create dummy collection", error)
        })?;
    collection
        .add_note(&NewNote {
            model_id: 1,
            deck_id: 1,
            fields: vec!["compatibility".to_owned(), "note".to_owned()],
            tags: Vec::new(),
        })
        .map_err(|error| {
            FormatError::with_source("cannot fill dummy collection", error)
        })?;
    drop(collection);
    let bytes =
        fs::read(&path).map_err(io_error("cannot read dummy collection"))?;
    Ok(bytes)
}

#[expect(
    clippy::too_many_arguments,
    reason = "zip entry name, bytes, and compression are separate inputs"
)]
fn write_entry<W: Write + Seek>(
    writer: &mut ZipWriter<W>,
    name: &str,
    bytes: &[u8],
    method: CompressionMethod,
) -> Result<(), FormatError> {
    let options = SimpleFileOptions::default().compression_method(method);
    writer
        .start_file(name, options)
        .map_err(zip_error(format!("cannot add package entry '{name}'")))?;
    writer
        .write_all(bytes)
        .map_err(io_error(format!("cannot write package entry '{name}'")))?;
    Ok(())
}
