//! Anki package import and export.
//!
//! The crate reads and writes `.apkg` and `.colpkg` files directly. Collection
//! changes are applied through SQLite so existing notes, cards and metadata
//! survive an import.

pub mod backup;
pub mod csv;

mod error;
mod media;
mod media_db;
mod merge;
mod package;
mod proto;
mod schema;
pub mod shared;
mod text;

pub use error::FormatError;
pub use package::PackageKind;
pub use package::detect_package_kind;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::path::PathBuf;
use std::str::FromStr;

use ranki_model::Id;
use ranki_storage::Collection;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;
use rusqlite::params_from_iter;
use serde_json::Value;

pub use crate::media::MediaCheck;
use crate::media::MediaEntry;
pub use crate::media::PrunedMedia;
pub use crate::media::check_media;
use crate::media::copy_media_with_db;
use crate::media::is_static_media_name;
pub use crate::media::purge_unused_media;
pub use crate::media::remove_unused_media;
pub use crate::media::restore_media;
pub use crate::media_db::MediaRowBackup;
use crate::media_db::media_db_path;
use crate::package::choose_version;
use crate::package::collection_reference_index;
use crate::package::rewrite_note_media;
use crate::package::sql::placeholders;
use crate::package::validate_collection_ids;

/// When an incoming record should replace a matching target record.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateCondition {
    #[default]
    IfNewer,
    Always,
    Never,
}

/// Choices shared by package exports.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the four export choices map directly onto CLI flags"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportOptions {
    pub with_scheduling: bool,
    pub with_deck_configs: bool,
    pub with_media: bool,
    pub legacy: bool,
    pub overwrite: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            with_scheduling: true,
            with_deck_configs: true,
            with_media: true,
            legacy: false,
            overwrite: true,
        }
    }
}

impl FromStr for UpdateCondition {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "if-newer" => Ok(Self::IfNewer),
            "always" => Ok(Self::Always),
            "never" => Ok(Self::Never),
            _ => Err(format!(
                "invalid update condition '{value}', expected if-newer, always, or never"
            )),
        }
    }
}

/// Result of replacing a collection from a `.colpkg` backup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreReport {
    pub media: usize,
    pub backup: Option<PathBuf>,
}

/// Outcomes recorded for one kind of imported record.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportCounts {
    pub new: usize,
    pub updated: usize,
    pub duplicate: usize,
    pub conflicting: usize,
    pub missing: usize,
    pub empty: usize,
}

impl ImportCounts {
    pub(crate) fn increment(count: &mut usize) -> Result<(), FormatError> {
        *count = count
            .checked_add(1)
            .ok_or_else(|| FormatError::new("too many records to import"))?;
        Ok(())
    }
}

/// Counts and outcomes from an `.apkg` import.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// New and updated notes, matching the CLI's historical note count.
    pub notes: usize,
    /// Inserted cards.
    pub cards: usize,
    /// Copied media files.
    pub media: usize,
    pub note_outcomes: ImportCounts,
    pub notetype_outcomes: ImportCounts,
    pub deck_outcomes: ImportCounts,
    pub preset_outcomes: ImportCounts,
    pub cards_missing: usize,
    pub revlogs: usize,
}

/// Choices controlling how a package is merged into a collection.
#[expect(
    clippy::struct_excessive_bools,
    reason = "import switches map directly onto CLI flags"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportOptions {
    pub update_notes: UpdateCondition,
    pub update_notetypes: UpdateCondition,
    pub merge_notetypes: bool,
    pub with_scheduling: bool,
    pub with_deck_configs: bool,
    pub with_media: bool,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            update_notes: UpdateCondition::IfNewer,
            update_notetypes: UpdateCondition::IfNewer,
            merge_notetypes: false,
            with_scheduling: true,
            with_deck_configs: true,
            with_media: true,
        }
    }
}
/// Merge an `.apkg` with the default import options.
///
/// # Errors
///
/// Returns an error when the package is malformed, media cannot be copied, or
/// the destination collection cannot be opened and updated.
pub fn import_apkg(
    imported_package: &Path,
    collection: &Path,
    media_dir: &Path,
) -> Result<ImportReport, FormatError> {
    import_apkg_with_options(
        imported_package,
        collection,
        media_dir,
        ImportOptions::default(),
    )
}

/// Merge an `.apkg` into an existing collection with explicit options.
///
/// # Errors
///
/// Returns an error when the package is malformed, media cannot be copied, or
/// the destination collection cannot be opened and updated.
#[expect(
    clippy::too_many_arguments,
    reason = "paths and options are passed separately to the wrapper"
)]
pub fn import_apkg_with_options(
    imported_package: &Path,
    collection: &Path,
    media_dir: &Path,
    options: ImportOptions,
) -> Result<ImportReport, FormatError> {
    let scratch_dir = collection
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    schema::ensure_parent(collection)?;
    let mut contents =
        package::read_apkg(imported_package, scratch_dir, options.with_media)?;
    if contents.kind() == PackageKind::Colpkg {
        return Err(FormatError::new(format!(
            "package {} is a colpkg backup of a whole collection; importing it would replace {} instead of merging",
            imported_package.display(),
            collection.display()
        )));
    }
    let source_crt = package_creation_time(contents.path())?;
    let (copied, media_count) = if options.with_media {
        let contents_path = contents.path().to_path_buf();
        retain_referenced_media(&mut contents.media, &contents_path)?;
        let copied = copy_media_with_db(
            media_dir,
            &media_db_path(media_dir),
            &contents.media,
        )?;
        if !copied.renames().is_empty() {
            let connection = schema::open_collection(contents.path())?;
            rewrite_note_media(&connection, copied.renames())?;
        }
        (Some(copied), contents.media.len())
    } else {
        (None, 0)
    };
    let mut connection =
        schema::open_or_create_for_import(collection, Some(source_crt))?;
    let incoming = contents.path().to_string_lossy().into_owned();
    connection
        .execute("ATTACH DATABASE ? AS incoming", params![incoming])
        .map_err(error::db_error("cannot open package collection"))?;

    let result =
        merge::merge_collection(&mut connection, &[], media_count, options);
    let indexes = schema::ensure_standard_indexes(&connection);
    let detach = connection
        .execute_batch("DETACH DATABASE incoming")
        .map_err(error::db_error("cannot close package collection"));
    let report = result?;
    indexes?;
    if let Some(staged) = copied {
        staged.keep();
    }
    detach?;
    Ok(report)
}

fn package_creation_time(path: &Path) -> Result<i64, FormatError> {
    let connection = schema::open_collection(path)?;
    connection
        .query_row("SELECT crt FROM col WHERE id = 1", [], |row| row.get(0))
        .map_err(error::db_error("cannot read package creation time"))
}

fn retain_referenced_media(
    media: &mut Vec<MediaEntry>,
    collection: &Path,
) -> Result<(), FormatError> {
    if media.is_empty() {
        return Ok(());
    }
    let reference_index = {
        let connection = schema::open_collection(collection)?;
        collection_reference_index(&connection)?
    };
    media.retain(|entry| {
        is_static_media_name(&entry.name)
            || reference_index.contains(&entry.name)
    });
    Ok(())
}

/// Export a collection into an `.apkg` file Anki can import.
///
/// # Errors
///
/// Returns an error when the collection cannot be read, media cannot be read,
/// or the destination package cannot be written.
pub fn export_apkg(
    collection: &Path,
    media_dir: &Path,
    destination: &Path,
) -> Result<(), FormatError> {
    export_apkg_with_options(
        collection,
        media_dir,
        destination,
        ExportOptions::default(),
    )
}

/// Export a collection with Anki's common package choices.
///
/// # Errors
///
/// Returns an error when the collection or media cannot be read, or the
/// package cannot be written.
#[expect(
    clippy::too_many_arguments,
    reason = "collection, media, destination, and options are separate inputs"
)]
pub fn export_apkg_with_options(
    collection: &Path,
    media_dir: &Path,
    destination: &Path,
    options: ExportOptions,
) -> Result<(), FormatError> {
    export_package(collection, media_dir, destination, options, None)
}

/// Export the collection as delimited text Anki can import back: one row per
/// note, a header row of field names, and a trailing `tags` column. Notes of
/// more than one note type shares the file, so the header is the union of
/// the fields of the note types that have notes in note type order, and a
/// note leaves fields it does not have empty.
///
/// The destination is refused when it already exists unless `overwrite` is
/// set, the same rule package export follows.
///
/// # Errors
///
/// Returns an error when the collection cannot be read or the destination
/// cannot be written.
#[expect(
    clippy::excessive_nesting,
    clippy::too_many_arguments,
    reason = "collection, destination, delimiter, and overwrite are separate inputs"
)]
pub fn export_csv(
    collection: &Path,
    destination: &Path,
    delimiter: char,
    overwrite: bool,
) -> Result<(), FormatError> {
    use ranki_model::Store as _;

    if !overwrite && destination.exists() {
        return Err(FormatError::new(format!(
            "export destination already exists: {}",
            destination.display()
        )));
    }
    let store = Collection::open(collection).map_err(|error| {
        FormatError::with_source("cannot read collection", error)
    })?;
    let models = store.models().map_err(|error| {
        FormatError::with_source("cannot read collection", error)
    })?;
    let mut note_ids: Vec<Id> = Vec::new();
    let all_cards = store.find_cards("").map_err(|error| {
        FormatError::with_source("cannot read collection", error)
    })?;
    for card_id in all_cards {
        let loaded = store.card(card_id).map_err(|error| {
            FormatError::with_source("cannot read collection", error)
        })?;
        if let Some(card) = loaded {
            note_ids.push(card.note_id);
        }
    }
    note_ids.sort_unstable();
    note_ids.dedup();
    let mut notes = Vec::new();
    for note_id in &note_ids {
        let loaded = store.note(*note_id).map_err(|error| {
            FormatError::with_source("cannot read collection", error)
        })?;
        if let Some(note) = loaded {
            notes.push(note);
        }
    }
    let mut field_names: Vec<String> = Vec::new();
    for model in &models {
        if notes.iter().any(|note| note.model_id == model.id) {
            for field in &model.fields {
                if !field_names.contains(field) {
                    field_names.push(field.clone());
                }
            }
        }
    }
    let mut text = String::new();
    let mut header = field_names.clone();
    header.push(String::from("tags"));
    push_csv_row(&mut text, &header, delimiter);
    for note in &notes {
        let found = models.iter().find(|model| model.id == note.model_id);
        let mut row: Vec<String> =
            field_names.iter().map(|_| String::new()).collect();
        if let Some(model) = found {
            for (name, value) in model.fields.iter().zip(note.fields.iter()) {
                if let Some(slot) =
                    field_names.iter().position(|field| field == name)
                    && let Some(cell) = row.get_mut(slot)
                {
                    cell.clone_from(value);
                }
            }
        }
        row.push(note.tags.join(" "));
        push_csv_row(&mut text, &row, delimiter);
    }
    fs::write(destination, text)
        .map_err(error::io_error("cannot write csv export"))?;
    Ok(())
}

fn push_csv_row(text: &mut String, row: &[String], delimiter: char) {
    for (index, field) in row.iter().enumerate() {
        if index > 0 {
            text.push(delimiter);
        }
        text.push_str(&csv::escape_field(field, delimiter));
    }
    text.push('\n');
}

/// Export one deck and its subdecks with Anki's common package choices.
///
/// # Errors
///
/// Returns an error when the deck is missing or the package cannot be written.
#[expect(
    clippy::too_many_arguments,
    reason = "collection, media, destination, deck id, and options are separate inputs"
)]
pub fn export_deck_apkg_with_options(
    collection: &Path,
    media_dir: &Path,
    destination: &Path,
    deck_id: Id,
    options: ExportOptions,
) -> Result<(), FormatError> {
    export_package(collection, media_dir, destination, options, Some(deck_id))
}

/// The media an export carries: every file the collection refers to, plus
/// static names (underscore and `latex-` prefixed) whether or not anything
/// refers to them, matching what import keeps.
fn kept_export_media(
    media_dir: &Path,
    connection: &Connection,
) -> Result<Vec<media::MediaFile>, FormatError> {
    let files = media::collect_media_files(media_dir)?;
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let reference_index = collection_reference_index(connection)?;
    let mut kept = Vec::new();
    for file in files {
        if reference_index.contains(&file.name)
            || is_static_media_name(&file.name)
        {
            kept.push(file);
        }
    }
    Ok(kept)
}

#[expect(
    clippy::too_many_arguments,
    reason = "collection, media, destination, options, and deck id are separate inputs"
)]
fn export_package(
    collection: &Path,
    media_dir: &Path,
    destination: &Path,
    options: ExportOptions,
    deck_id: Option<Id>,
) -> Result<(), FormatError> {
    let snapshot = package::snapshot_collection(collection)?;
    if let Some(id) = deck_id {
        let subtree = deck_subtree(snapshot.path(), id)?;
        if subtree.is_empty() {
            return Err(FormatError::new(format!("deck does not exist: {id}")));
        }
        let connection = schema::open_collection(snapshot.path())?;
        filter_records(&connection, &subtree)?;
        filter_deck_metadata(&connection, &subtree)?;
        drop(connection);
    }
    let connection = schema::open_collection(snapshot.path())?;
    validate_collection_ids(&connection)?;
    package::apply_normalization(
        &connection,
        options.with_scheduling,
        options.with_deck_configs,
        true,
        false,
    )?;
    let media = if options.with_media {
        kept_export_media(media_dir, &connection)?
    } else {
        Vec::new()
    };
    let schema = package::collection_schema_version(snapshot.path())?;
    let version = choose_version(schema, options.legacy)?;
    drop(connection);
    package::write_apkg_with_version(
        snapshot.path(),
        &media,
        destination,
        version,
        options.overwrite,
        PackageKind::Apkg,
    )
}

fn deck_subtree(path: &Path, deck_id: Id) -> Result<Vec<Id>, FormatError> {
    let store = Collection::open(path).map_err(|error| {
        FormatError::with_source("cannot read deck export snapshot", error)
    })?;
    store.deck_subtree(deck_id).map_err(|error| {
        FormatError::with_source("cannot read exported deck", error)
    })
}

fn filter_records(
    connection: &Connection,
    subtree: &[Id],
) -> Result<(), FormatError> {
    let list = placeholders(subtree.len());
    connection
        .execute(
            &format!("DELETE FROM cards WHERE did NOT IN ({list})"),
            params_from_iter(subtree.iter().copied()),
        )
        .map_err(error::db_error("cannot filter exported cards"))?;
    connection
        .execute_batch(
            "DELETE FROM revlog WHERE cid NOT IN (SELECT id FROM cards);
             DELETE FROM notes WHERE id NOT IN (SELECT nid FROM cards);
             DELETE FROM graves;",
        )
        .map_err(error::db_error("cannot filter exported records"))?;
    connection
        .execute(
            &format!("UPDATE cards SET odid = 0 WHERE odid NOT IN ({list})"),
            params_from_iter(subtree.iter().copied()),
        )
        .map_err(error::db_error("cannot filter exported card decks"))?;

    let has_deck_table: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'decks')",
            [],
            |row| row.get(0),
        )
        .map_err(error::db_error("cannot inspect exported decks"))?;
    if has_deck_table {
        connection
            .execute(
                &format!("DELETE FROM decks WHERE id NOT IN ({list})"),
                params_from_iter(subtree.iter().copied()),
            )
            .map_err(error::db_error("cannot filter exported decks"))?;
    }
    Ok(())
}

fn filter_deck_metadata(
    connection: &Connection,
    subtree: &[Id],
) -> Result<(), FormatError> {
    let raw_metadata: Option<String> = connection
        .query_row("SELECT decks FROM col WHERE id = 1", [], |row| row.get(0))
        .optional()
        .map_err(error::db_error("cannot read exported deck metadata"))?;
    let Some(stored) = raw_metadata.filter(|value| !value.trim().is_empty())
    else {
        return Ok(());
    };
    let mut value: Value = serde_json::from_str(&stored)
        .map_err(error::json_error("cannot read exported deck metadata"))?;
    let Some(object) = value.as_object_mut() else {
        return Ok(());
    };
    object.retain(|key, _| {
        key.parse::<Id>().is_ok_and(|id| subtree.contains(&id))
    });
    let filtered = serde_json::to_string(&value)
        .map_err(error::json_error("cannot write exported deck metadata"))?;
    if filtered == stored {
        return Ok(());
    }
    connection
        .execute("UPDATE col SET decks = ?1 WHERE id = 1", params![filtered])
        .map_err(error::db_error("cannot write exported deck metadata"))?;
    Ok(())
}

/// Export a collection into a `.colpkg` backup Anki can import.
///
/// # Errors
///
/// Returns an error when the collection or media cannot be read, or the
/// destination package cannot be written.
pub fn export_colpkg(
    collection: &Path,
    media_dir: &Path,
    destination: &Path,
) -> Result<(), FormatError> {
    export_colpkg_with_options(
        collection,
        media_dir,
        destination,
        ExportOptions::default(),
    )
}

/// Export a backup with Anki's common package choices.
///
/// # Errors
///
/// Returns an error when the collection or media cannot be read, or the
/// package cannot be written.
#[expect(
    clippy::too_many_arguments,
    reason = "collection, media, destination, and options are separate inputs"
)]
pub fn export_colpkg_with_options(
    collection: &Path,
    media_dir: &Path,
    destination: &Path,
    options: ExportOptions,
) -> Result<(), FormatError> {
    let snapshot = package::snapshot_collection(collection)?;
    let version = choose_version(
        package::collection_schema_version(snapshot.path())?,
        options.legacy,
    )?;
    let connection = schema::open_collection(snapshot.path())?;
    validate_collection_ids(&connection)?;
    if !options.with_scheduling || !options.with_deck_configs {
        package::apply_normalization(
            &connection,
            options.with_scheduling,
            options.with_deck_configs,
            false,
            options.with_scheduling && !options.with_deck_configs,
        )?;
    }
    let media = if options.with_media {
        media::collect_media_files(media_dir)?
    } else {
        Vec::new()
    };
    drop(connection);
    package::write_apkg_with_version(
        snapshot.path(),
        &media,
        destination,
        version,
        options.overwrite,
        PackageKind::Colpkg,
    )
}

/// Extract a `.colpkg` backup without overwriting existing files.
///
/// # Errors
///
/// Returns an error when the package is malformed or the destination already
/// contains a collection file.
pub fn import_colpkg(
    imported_package: &Path,
    destination_dir: &Path,
) -> Result<PathBuf, FormatError> {
    package::extract_colpkg(imported_package, destination_dir)
}

/// Replace the target collection from a `.colpkg` backup.
///
/// A copy of the existing collection is written beside it before the restore.
/// Media is restored with Anki's filename rules and recorded in the media DB.
///
/// # Errors
///
/// Returns an error when the package is invalid or the collection cannot be
/// replaced.
pub fn restore_colpkg(
    package: &Path,
    collection: &Path,
    media_dir: &Path,
) -> Result<RestoreReport, FormatError> {
    schema::ensure_parent(collection)?;
    let scratch_dir = collection
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let contents = package::read_apkg(package, scratch_dir, true)?;
    if contents.kind() == PackageKind::Apkg {
        return Err(FormatError::new(format!(
            "package {} is an apkg; importing it merges its notes instead of replacing the collection",
            package.display()
        )));
    }
    validate_restored_collection(contents.path())?;
    let copied = copy_media_with_db(
        media_dir,
        &media_db_path(media_dir),
        &contents.media,
    )?;
    {
        let connection = schema::open_collection(contents.path())?;
        rewrite_note_media(&connection, copied.renames())?;
    }

    let backup = if collection.is_file() {
        let backup = backup_path(collection);
        package::backup_collection(collection, &backup)?;
        Some(backup)
    } else {
        None
    };
    remove_stale_sidecars(collection)?;
    fs::rename(contents.path(), collection).map_err(error::io_error(
        format!("cannot replace collection {}", collection.display()),
    ))?;
    copied.keep();
    Ok(RestoreReport {
        media: contents.media.len(),
        backup,
    })
}

/// Drops the target collection's SQLite WAL and shm sidecars. They belong
/// to the database being replaced, and a stale WAL would replay old pages
/// over the restored collection.
fn remove_stale_sidecars(collection: &Path) -> Result<(), FormatError> {
    for suffix in ["-wal", "-shm"] {
        let mut sidecar_name = collection.as_os_str().to_owned();
        sidecar_name.push(suffix);
        let sidecar = PathBuf::from(sidecar_name);
        match fs::remove_file(&sidecar) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error::io_error(format!(
                    "cannot remove stale sidecar {}",
                    sidecar.display()
                ))(error));
            }
        }
    }
    Ok(())
}
fn backup_path(collection: &Path) -> PathBuf {
    let first = collection.with_extension("pre-restore.anki2");
    if !first.exists() {
        return first;
    }
    let mut counter = 1_u32;
    loop {
        let candidate =
            collection.with_extension(format!("pre-restore-{counter}.anki2"));
        if !candidate.exists() {
            return candidate;
        }
        counter = counter.saturating_add(1);
    }
}

fn validate_restored_collection(path: &Path) -> Result<(), FormatError> {
    let version = package::collection_schema_version(path)?;
    choose_version(version, false)?;
    let connection = schema::open_collection_read_only(path)?;
    require_columns(
        &connection,
        "col",
        &[
            "id", "crt", "mod", "scm", "ver", "dty", "usn", "ls", "conf",
            "models", "decks", "dconf", "tags",
        ],
    )?;
    require_columns(
        &connection,
        "notes",
        &[
            "id", "guid", "mid", "mod", "usn", "tags", "flds", "sfld", "csum",
            "flags", "data",
        ],
    )?;
    require_columns(
        &connection,
        "cards",
        &[
            "id", "nid", "did", "ord", "mod", "usn", "type", "queue", "due",
            "ivl", "factor", "reps", "lapses", "left", "odue", "odid", "flags",
            "data",
        ],
    )?;
    let integrity: String = connection
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(error::db_error("cannot validate restored collection"))?;
    if integrity != "ok" {
        return Err(FormatError::new(
            "restored collection failed integrity check",
        ));
    }
    validate_collection_ids(&connection)?;
    Ok(())
}

fn require_columns(
    connection: &Connection,
    table: &str,
    columns: &[&str],
) -> Result<(), FormatError> {
    let mut statement = connection
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(error::db_error("cannot inspect restored collection"))?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(error::db_error("cannot inspect restored collection"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(error::db_error("cannot inspect restored collection"))?;
    for column in columns {
        if !rows.iter().any(|name| name == column) {
            return Err(FormatError::new(format!(
                "restored collection is missing {table}.{column}"
            )));
        }
    }
    Ok(())
}
