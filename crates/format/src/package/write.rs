use std::fs;
use std::io;
use std::io::BufWriter;
use std::io::Seek;
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;

use ranki_core::Store as _;
use ranki_model::NewNote;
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

pub struct PackageWriter {
    version: PackageVersion,
    kind: PackageKind,
    overwrite: bool,
}

pub struct PackageContent<'a> {
    database: &'a Path,
    media: &'a [MediaFile],
}

impl<'a> PackageContent<'a> {
    #[must_use]
    pub const fn new(database: &'a Path, media: &'a [MediaFile]) -> Self {
        Self { database, media }
    }
}

impl PackageWriter {
    pub fn new(
        version: PackageVersion,
        kind: PackageKind,
        overwrite: bool,
    ) -> Result<Self, FormatError> {
        if kind == PackageKind::Unknown {
            return Err(FormatError::new(
                "cannot export an unknown package kind",
            ));
        }
        Ok(Self {
            version,
            kind,
            overwrite,
        })
    }

    pub fn write(
        self,
        content: &PackageContent<'_>,
        destination: &Path,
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
        let writer = ZipWriter::new(BufWriter::with_capacity(
            256 * 1024,
            temp.as_file_mut(),
        ));
        let mut archive = PackageArchive::new(writer, self.version, self.kind);
        archive.write_package(content)?;
        let mut output = archive.finish()?;
        output.flush().map_err(io_error(format!(
            "cannot flush package {}",
            destination.display()
        )))?;
        drop(output);

        let persisted = if self.overwrite {
            temp.persist(destination)
        } else {
            temp.persist_noclobber(destination)
        }
        .map_err(|error| error.error);
        persisted.map_err(|error| {
            FormatError::with_source(
                format!("cannot persist package {}", destination.display()),
                error,
            )
        })?;
        Ok(())
    }
}

struct PackageArchive<W: Write + Seek> {
    writer: ZipWriter<W>,
    version: PackageVersion,
    kind: PackageKind,
}

impl<W: Write + Seek> PackageArchive<W> {
    const fn new(
        writer: ZipWriter<W>,
        version: PackageVersion,
        kind: PackageKind,
    ) -> Self {
        Self {
            writer,
            version,
            kind,
        }
    }

    fn write_package(
        &mut self,
        content: &PackageContent<'_>,
    ) -> Result<(), FormatError> {
        self.write_stored_entry("meta", &[0x08, self.version.meta_byte()])?;
        let kind_marker = match self.kind {
            PackageKind::Apkg => PACKAGE_KIND_APKG,
            PackageKind::Colpkg => PACKAGE_KIND_COLPKG,
            PackageKind::Unknown => {
                return Err(FormatError::new(
                    "cannot export an unknown package kind",
                ));
            }
        };
        self.write_stored_entry(kind_marker, &[])?;
        self.write_collection(content.database)?;
        let dummy = dummy_collection()?;
        // The dummy only fills the Legacy1 name for older readers; with both names equal it would shadow the real collection.
        if PackageVersion::Legacy1.collection_name()
            != self.version.collection_name()
        {
            self.write_deflated_entry(
                PackageVersion::Legacy1.collection_name(),
                dummy,
            )?;
        }
        self.write_media(content.media)
    }

    fn write_media(
        &mut self,
        media_files: &[MediaFile],
    ) -> Result<(), FormatError> {
        let mut media_mapping = MediaMappingBuilder::new(self.version);
        for (index, media) in media_files.iter().enumerate() {
            let bytes = read_media_bytes(media, self.version)?;
            media_mapping.push(media, &bytes)?;
            let name = index.to_string();
            self.write_media_file(&name, &bytes)?;
        }
        let mapping = media_mapping.finish()?;
        let encoded_mapping = if self.version.zstd() {
            encode_zstd(&mapping)?
        } else {
            mapping
        };
        self.write_stored_entry("media", &encoded_mapping)
    }

    fn write_media_file(
        &mut self,
        name: &str,
        bytes: &[u8],
    ) -> Result<(), FormatError> {
        if self.version.zstd() {
            let encoded = encode_zstd(bytes)?;
            self.write_stored_entry(name, &encoded)
        } else {
            self.write_stored_entry(name, bytes)
        }
    }

    fn write_collection(
        &mut self,
        database_path: &Path,
    ) -> Result<(), FormatError> {
        let name = self.version.collection_name();
        let mut input = io::BufReader::with_capacity(
            256 * 1024,
            fs::File::open(database_path).map_err(io_error(format!(
                "cannot read export snapshot {}",
                database_path.display()
            )))?,
        );
        if self.version.zstd() {
            let options = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Stored);
            self.writer.start_file(name, options).map_err(zip_error(
                format!("cannot add package entry '{name}'"),
            ))?;
            let mut encoder =
                zstd::stream::Encoder::new(&mut self.writer, 1)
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
            self.writer.start_file(name, options).map_err(zip_error(
                format!("cannot add package entry '{name}'"),
            ))?;
            io::copy(&mut input, &mut self.writer).map_err(io_error(
                format!("cannot write package entry '{name}'"),
            ))?;
        }
        Ok(())
    }

    fn write_stored_entry(
        &mut self,
        name: &str,
        bytes: &[u8],
    ) -> Result<(), FormatError> {
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored);
        self.writer
            .start_file(name, options)
            .map_err(zip_error(format!("cannot add package entry '{name}'")))?;
        self.writer.write_all(bytes).map_err(io_error(format!(
            "cannot write package entry '{name}'"
        )))?;
        Ok(())
    }

    fn write_deflated_entry(
        &mut self,
        name: &str,
        bytes: &[u8],
    ) -> Result<(), FormatError> {
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(1));
        self.writer
            .start_file(name, options)
            .map_err(zip_error(format!("cannot add package entry '{name}'")))?;
        self.writer.write_all(bytes).map_err(io_error(format!(
            "cannot write package entry '{name}'"
        )))?;
        Ok(())
    }

    fn finish(self) -> Result<W, FormatError> {
        self.writer
            .finish()
            .map_err(zip_error("cannot finish apkg package"))
    }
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
