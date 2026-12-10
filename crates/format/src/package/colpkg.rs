//! Extracting the collection and media files of a `.colpkg` backup.

use std::fs;
use std::fs::File;
use std::path::Path;
use std::path::PathBuf;

use zip::ZipArchive;

use crate::FormatError;
use crate::error::io_error;
use crate::error::zip_error;
use crate::media::MediaEntry;
use crate::media::sanitize_filename;
use crate::media::write_new_file;

use super::compression::decode_versioned;
use super::media::extract_media_file;
use super::media::is_media_entry;
use super::media::read_media_entries;
use super::read::entry_names;
use super::read::read_bytes;
use super::read::read_version;

pub fn extract_colpkg(
    package: &Path,
    destination_dir: &Path,
) -> Result<PathBuf, FormatError> {
    let file = File::open(package).map_err(io_error(format!(
        "cannot open package {}",
        package.display()
    )))?;
    let mut archive = ZipArchive::new(file).map_err(zip_error(format!(
        "malformed colpkg package {}",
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

    fs::create_dir_all(destination_dir).map_err(io_error(format!(
        "cannot create destination {}",
        destination_dir.display()
    )))?;
    let destination = destination_dir.join(collection_name);
    if destination.exists() {
        return Err(FormatError::new(format!(
            "collection already exists: {}",
            destination.display()
        )));
    }
    let collection_bytes = decode_versioned(
        read_bytes(&mut archive, collection_name)?,
        version.zstd(),
        "collection",
    )?;
    write_new_file(
        &destination,
        &collection_bytes,
        &destination.display().to_string(),
    )?;

    let media_dir = destination_dir.join("media");
    fs::create_dir_all(&media_dir).map_err(io_error(format!(
        "cannot create media directory {}",
        media_dir.display()
    )))?;
    let extracted = read_media_entries(&mut archive, &names, version)?;

    for media in extracted {
        write_extracted_media(&media_dir, &media)?;
    }

    for entry in names.iter().filter(|name| is_media_entry(name)) {
        let relative = entry.trim_start_matches("media/");
        extract_media_file(&mut archive, &media_dir, (entry, relative))?;
    }

    if names.contains("meta") {
        let meta_path = destination_dir.join("meta");
        if !meta_path.exists() {
            let bytes = read_bytes(&mut archive, "meta")?;
            write_new_file(
                &meta_path,
                &bytes,
                &meta_path.display().to_string(),
            )?;
        }
    }
    Ok(destination)
}
fn write_extracted_media(
    media_dir: &Path,
    media: &MediaEntry,
) -> Result<(), FormatError> {
    let target = media_dir.join(sanitize_filename(&media.name));
    if target.exists() {
        let existing = fs::read(&target)
            .map_err(io_error(format!("cannot read {}", target.display())))?;
        if existing != media.bytes {
            return Err(FormatError::new(format!(
                "media filename collision in package: '{}'",
                media.name
            )));
        }
        return Ok(());
    }
    write_new_file(&target, &media.bytes, &target.display().to_string())
}
