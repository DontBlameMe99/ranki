#![cfg_attr(
    not(test),
    forbid(
        unsafe_code,
        unused_imports,
        dead_code,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::shadow_reuse,
        clippy::todo,
        clippy::unimplemented,
        clippy::dbg_macro,
        clippy::undocumented_unsafe_blocks,
        clippy::indexing_slicing,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::cast_precision_loss,
        clippy::arithmetic_side_effects,
        clippy::multiple_unsafe_ops_per_block,
        clippy::wildcard_imports,
        clippy::enum_glob_use,
        clippy::unused_result_ok,
        clippy::allow_attributes,
        clippy::missing_panics_doc,
        clippy::unsafe_derive_deserialize,
        clippy::cast_ptr_alignment,
        clippy::result_unit_err,
        clippy::or_fun_call,
        clippy::expect_fun_call,
        clippy::cast_lossless,
        clippy::vec_resize_to_zero,
        clippy::clone_on_ref_ptr,
        clippy::rc_buffer,
        clippy::arc_with_non_send_sync,
        clippy::wildcard_enum_match_arm,
        clippy::match_same_arms,
        clippy::single_match_else,
        clippy::missing_const_for_fn,
        clippy::redundant_pub_crate,
        clippy::option_if_let_else,
        clippy::needless_pass_by_ref_mut,
        clippy::integer_division,
        clippy::use_self,
        clippy::redundant_clone,
        clippy::collapsible_if,
        clippy::excessive_nesting,
        clippy::explicit_auto_deref,
        clippy::explicit_iter_loop,
        clippy::float_cmp,
        clippy::fn_params_excessive_bools,
        clippy::manual_pattern_char_comparison,
        clippy::needless_borrow,
        clippy::needless_pass_by_value,
        clippy::redundant_closure,
        clippy::semicolon_if_nothing_returned,
        clippy::struct_excessive_bools,
        clippy::struct_field_names,
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::type_complexity,
        clippy::unnecessary_wraps,
        clippy::unused_async_trait_impl,
        clippy::unused_self,
        clippy::useless_conversion
    )
)]
pub mod backup;
pub mod csv;

mod error;
mod filename;
mod media;
mod media_db;
mod merge;
mod package;
mod proto;
mod references;
mod schema;
pub mod shared;
mod text;

pub use error::FormatError;
pub use package::PackageKind;
pub use package::detect_package_kind;
use std::fs;
use std::io;
use std::io::ErrorKind;
use std::path::Path;
use std::path::PathBuf;
use std::str::FromStr;

use ranki_core::Store as _;
use ranki_model::Id;
use ranki_model::Note;
use ranki_model::NoteModel;
use ranki_storage::Collection;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;
use rusqlite::params_from_iter;
use serde_json::Value;
use tempfile::Builder;
use tempfile::TempPath;

pub use crate::media::MediaCheck;
use crate::media::MediaCopy;
use crate::media::MediaEntry;
pub use crate::media::PrunedMedia;
pub use crate::media::check_media;
use crate::media::copy_media_with_db;
use crate::media::is_static_media_name;
pub use crate::media::purge_unused_media;
pub use crate::media::remove_unused_media;
pub use crate::media::restore_media;
use crate::media_db::media_db_path;
use crate::package::Normalization;
use crate::package::PackageWriter;
use crate::package::choose_version;
use crate::package::rewrite_note_media;
use crate::package::sql::placeholders;
use crate::package::validate_collection_ids;
use crate::references::collection_reference_index;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateCondition {
    #[default]
    IfNewer,
    Always,
    Never,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeckExportOptions {
    pub options: ExportOptions,
    pub deck_id: Id,
}

impl DeckExportOptions {
    #[must_use]
    pub const fn new(options: ExportOptions, deck_id: Id) -> Self {
        Self { options, deck_id }
    }

    pub fn export(
        self,
        source: &CollectionFiles<'_>,
        destination: &Path,
    ) -> Result<(), FormatError> {
        PackageExport {
            options: self.options,
            deck_id: Some(self.deck_id),
        }
        .export(source, destination)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CsvExportOptions {
    pub delimiter: char,
    pub overwrite: bool,
}

impl CsvExportOptions {
    #[must_use]
    pub const fn new(delimiter: char, overwrite: bool) -> Self {
        Self {
            delimiter,
            overwrite,
        }
    }

    pub fn export(
        self,
        collection: &Path,
        destination: &Path,
    ) -> Result<(), FormatError> {
        if !self.overwrite && destination.exists() {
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
        let notes = load_export_notes(&store)?;
        let field_names = export_field_names(&models, &notes);
        let mut text = String::new();
        let mut header = field_names.clone();
        header.push(String::from("tags"));
        push_csv_row(&mut text, &header, self.delimiter);
        for note in &notes {
            let model = models.iter().find(|model| model.id == note.model_id);
            let row = note_csv_row(model, note, &field_names);
            push_csv_row(&mut text, &row, self.delimiter);
        }
        fs::write(destination, text)
            .map_err(error::io_error("cannot write csv export"))?;
        Ok(())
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

#[derive(Clone, Copy, Debug)]
pub struct CollectionFiles<'a> {
    collection: &'a Path,
    media_dir: &'a Path,
}

impl<'a> CollectionFiles<'a> {
    #[must_use]
    pub const fn new(collection: &'a Path, media_dir: &'a Path) -> Self {
        Self {
            collection,
            media_dir,
        }
    }

    #[must_use]
    pub const fn collection(self) -> &'a Path {
        self.collection
    }

    #[must_use]
    pub const fn media_dir(self) -> &'a Path {
        self.media_dir
    }

    #[must_use]
    pub fn scratch_dir(self) -> &'a Path {
        self.collection
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    }

    #[must_use]
    pub fn media_db_path(self) -> PathBuf {
        media_db_path(self.media_dir)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreReport {
    pub media: usize,
    pub backup: Option<PathBuf>,
}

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub notes: usize,
    pub cards: usize,
    pub media: usize,
    pub note_outcomes: ImportCounts,
    pub notetype_outcomes: ImportCounts,
    pub deck_outcomes: ImportCounts,
    pub preset_outcomes: ImportCounts,
    pub cards_missing: usize,
    pub revlogs: usize,
}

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

pub fn import_apkg_with_options(
    options: ImportOptions,
    imported_package: &Path,
    target: &CollectionFiles<'_>,
) -> Result<ImportReport, FormatError> {
    let collection = target.collection();
    let scratch_dir = target.scratch_dir();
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
    let (media_copy, media_count) = if options.with_media {
        let contents_path = contents.path().to_path_buf();
        stage_import_media(&mut contents.media, &contents_path, target)?
    } else {
        (None, 0)
    };
    let staged_collection = stage_import_collection(collection)?;
    let connection_path = staged_collection.as_deref().unwrap_or(collection);
    let mut connection = schema::open_or_create_for_import(
        connection_path,
        Some(source_crt),
        staged_collection.is_some(),
    )?;
    let incoming = contents.path().to_string_lossy().into_owned();
    connection
        .execute("ATTACH DATABASE ? AS incoming", params![incoming])
        .map_err(error::db_error("cannot open package collection"))?;

    let result = merge::ImportRequest::new(&[], media_count, options)
        .merge(&mut connection);
    let detach = connection
        .execute_batch("DETACH DATABASE incoming")
        .map_err(error::db_error("cannot close package collection"));
    let report = result?;
    let Some(staged) = staged_collection else {
        if let Some(copy) = media_copy {
            copy.keep();
        }
        detach?;
        return Ok(report);
    };
    detach?;
    drop(connection);
    persist_import_collection(collection, staged, media_copy)?;
    Ok(report)
}

pub fn import_apkg(
    imported_package: &Path,
    collection: &Path,
    media_dir: &Path,
) -> Result<ImportReport, FormatError> {
    let target = CollectionFiles::new(collection, media_dir);
    import_apkg_with_options(
        ImportOptions::default(),
        imported_package,
        &target,
    )
}

fn stage_import_collection(
    collection: &Path,
) -> Result<Option<TempPath>, FormatError> {
    if collection.exists() {
        return Ok(None);
    }
    let parent = collection
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file = Builder::new()
        .prefix(".ranki-import-")
        .suffix(".anki2")
        .tempfile_in(parent)
        .map_err(error::io_error(format!(
            "cannot create temporary collection in {}",
            parent.display()
        )))?;
    Ok(Some(file.into_temp_path()))
}

fn persist_import_collection(
    collection: &Path,
    staged: TempPath,
    media_copy: Option<MediaCopy>,
) -> Result<(), FormatError> {
    let file = fs::OpenOptions::new().write(true).open(&staged).map_err(
        error::io_error(format!(
            "cannot sync imported collection {}",
            collection.display()
        )),
    )?;
    file.sync_all().map_err(error::io_error(format!(
        "cannot sync imported collection {}",
        collection.display()
    )))?;
    drop(file);
    staged
        .persist_noclobber(collection)
        .map_err(|error| error.error)
        .map_err(error::io_error(format!(
            "cannot persist imported collection {}",
            collection.display()
        )))?;
    if let Some(copy) = media_copy {
        copy.keep();
    }
    let parent = collection
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if let Err(error) = sync_directory(parent) {
        eprintln!(
            "ranki: imported collection directory {} could not be synced: {error}; the import continues",
            parent.display()
        );
    }
    Ok(())
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> io::Result<()> {
    fs::File::open(path)?.sync_all()
}

#[cfg(windows)]
fn sync_directory(path: &Path) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let directory = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    directory.sync_all()
}

#[cfg(not(any(unix, windows)))]
fn sync_directory(_path: &Path) -> io::Result<()> {
    Err(io::Error::from(ErrorKind::Unsupported))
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

impl ExportOptions {
    pub fn export_apkg(
        self,
        source: &CollectionFiles<'_>,
        destination: &Path,
    ) -> Result<(), FormatError> {
        PackageExport {
            options: self,
            deck_id: None,
        }
        .export(source, destination)
    }

    pub fn export_colpkg(
        self,
        source: &CollectionFiles<'_>,
        destination: &Path,
    ) -> Result<(), FormatError> {
        let collection = source.collection();
        let media_dir = source.media_dir();
        let snapshot = package::snapshot_collection(collection)?;
        let connection = schema::open_snapshot_collection(snapshot.path())?;
        let version = choose_version(
            package::schema_version_of(&connection)?,
            self.legacy,
        )?;
        validate_collection_ids(&connection)?;
        if !self.with_scheduling || !self.with_deck_configs {
            Normalization::for_colpkg((
                self.with_scheduling,
                self.with_deck_configs,
            ))
            .apply(&connection)?;
        }
        let media = if self.with_media {
            media::collect_media_files(media_dir)?
        } else {
            Vec::new()
        };
        drop(connection);
        let content = package::PackageContent::new(snapshot.path(), &media);
        PackageWriter::new(version, PackageKind::Colpkg, self.overwrite)?
            .write(&content, destination)
    }
}

pub fn export_apkg(
    collection: &Path,
    media_dir: &Path,
    destination: &Path,
) -> Result<(), FormatError> {
    let source = CollectionFiles::new(collection, media_dir);
    ExportOptions::default().export_apkg(&source, destination)
}

pub fn export_csv(
    collection: &Path,
    destination: &Path,
    options: CsvExportOptions,
) -> Result<(), FormatError> {
    options.export(collection, destination)
}

fn load_export_notes(store: &Collection) -> Result<Vec<Note>, FormatError> {
    let all_cards = store.find_cards("").map_err(|error| {
        FormatError::with_source("cannot read collection", error)
    })?;
    let mut note_ids: Vec<Id> = Vec::new();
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
    for note_id in note_ids {
        let loaded = store.note(note_id).map_err(|error| {
            FormatError::with_source("cannot read collection", error)
        })?;
        if let Some(note) = loaded {
            notes.push(note);
        }
    }
    Ok(notes)
}

fn export_field_names(models: &[NoteModel], notes: &[Note]) -> Vec<String> {
    let mut field_names = Vec::new();
    let fields = models
        .iter()
        .filter(|model| notes.iter().any(|note| note.model_id == model.id))
        .flat_map(|model| &model.fields);
    for field in fields {
        if !field_names.contains(field) {
            field_names.push(field.clone());
        }
    }
    field_names
}

struct CsvRowBuilder<'a> {
    row: Vec<String>,
    field_names: &'a [String],
}

impl<'a> CsvRowBuilder<'a> {
    fn new(field_names: &'a [String]) -> Self {
        Self {
            row: field_names.iter().map(|_| String::new()).collect(),
            field_names,
        }
    }

    fn set(&mut self, name: &str, value: &String) {
        let Some(slot) =
            self.field_names.iter().position(|field| field == name)
        else {
            return;
        };
        if let Some(cell) = self.row.get_mut(slot) {
            cell.clone_from(value);
        }
    }

    fn finish(mut self, tags: String) -> Vec<String> {
        self.row.push(tags);
        self.row
    }
}

fn note_csv_row(
    note_model: Option<&NoteModel>,
    note: &Note,
    field_names: &[String],
) -> Vec<String> {
    let mut row = CsvRowBuilder::new(field_names);
    if let Some(found) = note_model {
        for (name, value) in found.fields.iter().zip(note.fields.iter()) {
            row.set(name, value);
        }
    }
    row.finish(note.tags.join(" "))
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

struct PackageExport {
    options: ExportOptions,
    deck_id: Option<Id>,
}

impl PackageExport {
    fn export(
        self,
        source: &CollectionFiles<'_>,
        destination: &Path,
    ) -> Result<(), FormatError> {
        let collection = source.collection();
        let media_dir = source.media_dir();
        let snapshot = package::snapshot_collection(collection)?;
        if let Some(id) = self.deck_id {
            filter_export_subtree(snapshot.path(), id)?;
        }
        let connection = schema::open_snapshot_collection(snapshot.path())?;
        validate_collection_ids(&connection)?;
        Normalization::for_apkg((
            self.options.with_scheduling,
            self.options.with_deck_configs,
        ))
        .apply(&connection)?;
        let media = if self.options.with_media {
            kept_export_media(media_dir, &connection)?
        } else {
            Vec::new()
        };
        let schema = package::schema_version_of(&connection)?;
        let version = choose_version(schema, self.options.legacy)?;
        drop(connection);
        let content = package::PackageContent::new(snapshot.path(), &media);
        PackageWriter::new(version, PackageKind::Apkg, self.options.overwrite)?
            .write(&content, destination)
    }
}

fn stage_import_media(
    media: &mut Vec<MediaEntry>,
    contents_path: &Path,
    target: &CollectionFiles<'_>,
) -> Result<(Option<MediaCopy>, usize), FormatError> {
    retain_referenced_media(media, contents_path)?;
    let copied =
        copy_media_with_db(target.media_dir(), &target.media_db_path(), media)?;
    if !copied.renames().is_empty() {
        let connection = schema::open_collection(contents_path)?;
        rewrite_note_media(&connection, copied.renames())?;
    }
    let count = media.len();
    Ok((Some(copied), count))
}

fn filter_export_subtree(
    snapshot_path: &Path,
    deck_id: Id,
) -> Result<(), FormatError> {
    let subtree = deck_subtree(snapshot_path, deck_id)?;
    if subtree.is_empty() {
        return Err(FormatError::new(format!(
            "deck does not exist: {deck_id}"
        )));
    }
    let connection = schema::open_snapshot_collection(snapshot_path)?;
    filter_records(&connection, &subtree)?;
    filter_deck_metadata(&connection, &subtree)?;
    Ok(())
}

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

pub fn export_colpkg(
    collection: &Path,
    media_dir: &Path,
    destination: &Path,
) -> Result<(), FormatError> {
    let source = CollectionFiles::new(collection, media_dir);
    ExportOptions::default().export_colpkg(&source, destination)
}

pub fn import_colpkg(
    imported_package: &Path,
    destination_dir: &Path,
) -> Result<PathBuf, FormatError> {
    package::extract_colpkg(imported_package, destination_dir)
}

pub fn restore_colpkg(
    package: &Path,
    collection: &Path,
    media_dir: &Path,
) -> Result<RestoreReport, FormatError> {
    let target = CollectionFiles::new(collection, media_dir);
    schema::ensure_parent(collection)?;
    let contents = package::read_apkg(package, target.scratch_dir(), true)?;
    if contents.kind() == PackageKind::Apkg {
        return Err(FormatError::new(format!(
            "package {} is an apkg; importing it merges its notes instead of replacing the collection",
            package.display()
        )));
    }
    validate_restored_collection(contents.path())?;
    let copied = copy_media_with_db(
        media_dir,
        &target.media_db_path(),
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
