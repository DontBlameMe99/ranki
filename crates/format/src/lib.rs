//! Anki package import and export.
//!
//! The crate reads and writes `.apkg` and `.colpkg` files directly. Collection
//! changes are applied through SQLite so existing notes, cards and metadata
//! survive an import.

mod error;
mod media;
mod media_db;
mod merge;
mod package;
mod schema;
mod text;

pub use error::FormatError;
pub use package::PackageKind;
pub use package::detect_package_kind;
use std::collections::HashMap;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::str::FromStr;

use ranki_model::Id;
use ranki_storage::Collection;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;
use serde_json::Value;
use tempfile::NamedTempFile;

use crate::media::MediaRename;
use crate::media::ReferenceMatcher;
use crate::media::copy_media_with_db;
use crate::media::percent_encode;
use crate::media::sanitize_filename;
use crate::media::sha1_bytes;
use crate::media_db::media_db_path;
use crate::package::choose_version;
use crate::package::validate_collection_ids;
use crate::text::media_reference_names;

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
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            update_notes: UpdateCondition::IfNewer,
            update_notetypes: UpdateCondition::IfNewer,
            merge_notetypes: false,
            with_scheduling: true,
            with_deck_configs: true,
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
    let mut contents = package::read_apkg(imported_package, scratch_dir)?;
    if contents.kind() == PackageKind::Colpkg {
        return Err(FormatError::new(format!(
            "package {} is a colpkg backup of a whole collection; importing it would replace {} instead of merging",
            imported_package.display(),
            collection.display()
        )));
    }
    let source_crt = package_creation_time(contents.path())?;
    let reference_index = {
        let connection = Connection::open(contents.path())
            .map_err(error::db_error("cannot open package collection"))?;
        collection_reference_index(&connection)?
    };
    contents
        .media
        .retain(|entry| reference_index.contains(&entry.name));
    let copied = copy_media_with_db(
        media_dir,
        &media_db_path(media_dir),
        &contents.media,
    )?;
    let media_count = contents.media.len();
    {
        let connection = Connection::open(contents.path())
            .map_err(error::db_error("cannot open package collection"))?;
        rewrite_note_media(&connection, copied.renames())?;
    }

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
    copied.keep();
    detach?;
    Ok(report)
}

fn package_creation_time(path: &Path) -> Result<i64, FormatError> {
    let connection = rusqlite::Connection::open(path)
        .map_err(error::db_error("cannot open package collection"))?;
    connection
        .query_row("SELECT crt FROM col WHERE id = 1", [], |row| row.get(0))
        .map_err(error::db_error("cannot read package creation time"))
}

type TextRef = (String, bool);

fn collection_text(
    connection: &Connection,
) -> Result<Vec<TextRef>, FormatError> {
    let mut statement = connection
        .prepare("SELECT flds FROM notes")
        .map_err(error::db_error("cannot read package notes"))?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(error::db_error("cannot read package notes"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(error::db_error("cannot read package notes"))?;
    drop(statement);
    let mut result = rows
        .into_iter()
        .map(|text| (text, false))
        .collect::<Vec<_>>();
    result.extend(model_text(connection)?.into_iter().map(|text| (text, true)));
    Ok(result)
}

fn collection_reference_index(
    connection: &Connection,
) -> Result<ReferenceIndex, FormatError> {
    let mut names = Vec::new();
    for (text, css) in collection_text(connection)? {
        names.extend(media_reference_names(&text, css));
    }
    Ok(ReferenceIndex::new(&names))
}

/// Matches package media names against the references collected from notes.
///
/// References are folded once so each media name needs a fixed number of
/// lookups instead of a scan over every reference.
#[derive(Debug, Default)]
struct ReferenceIndex {
    folded: HashSet<String>,
    sanitized: HashSet<String>,
}

impl ReferenceIndex {
    fn new(references: &[String]) -> Self {
        let folded = references
            .iter()
            .map(|reference| reference.to_ascii_lowercase())
            .collect();
        let sanitized = references
            .iter()
            .filter(|reference| !is_remote_reference(reference))
            .map(|reference| sanitize_filename(reference))
            .collect();
        Self { folded, sanitized }
    }

    fn contains(&self, name: &str) -> bool {
        let normalized = sanitize_filename(name);
        if self.sanitized.contains(&normalized) {
            return true;
        }
        let lowercase = normalized.to_lowercase();
        let encoded = percent_encode(name);
        let encoded_normalized = percent_encode(&normalized);
        [
            name,
            normalized.as_str(),
            lowercase.as_str(),
            encoded.as_str(),
            encoded_normalized.as_str(),
        ]
        .iter()
        .any(|variant| self.folded.contains(&variant.to_ascii_lowercase()))
    }
}

fn is_remote_reference(reference: &str) -> bool {
    let lowercase = reference.to_ascii_lowercase();
    reference.contains("://")
        || reference.starts_with("//")
        || lowercase.starts_with("data:")
        || lowercase.starts_with("blob:")
}

fn rewrite_note_media(
    connection: &Connection,
    renames: &[MediaRename],
) -> Result<(), FormatError> {
    if renames.is_empty() {
        return Ok(());
    }
    let matcher = ReferenceMatcher::new(renames);
    let sort_fields = model_sort_indexes(connection)?;
    let mut statement =
        connection
            .prepare("SELECT id, mid, flds FROM notes")
            .map_err(error::db_error("cannot read package notes"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(error::db_error("cannot read package notes"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(error::db_error("cannot read package notes"))?;
    drop(statement);
    let mut update = connection
        .prepare(
            "UPDATE notes SET flds = ?1, sfld = ?2, csum = ?3 WHERE id = ?4",
        )
        .map_err(error::db_error("cannot rewrite package notes"))?;
    for (id, model_id, fields) in rows {
        let rewritten = fields
            .split('\u{001f}')
            .map(|field| matcher.rewrite(field).into_owned())
            .collect::<Vec<_>>();
        if rewritten.join("\u{001f}") == fields {
            continue;
        }
        let first = rewritten.first().map_or("", String::as_str);
        let sort_index =
            sort_fields.get(&model_id).copied().unwrap_or_default();
        let sort_field =
            rewritten.get(sort_index).map_or_else(String::new, |field| {
                ranki_storage::strip_html_preserving_media_filenames(field)
            });
        let checksum = checksum_value(
            &ranki_storage::strip_html_preserving_media_filenames(first),
        );
        update
            .execute(params![
                rewritten.join("\u{001f}"),
                sort_field,
                checksum,
                id
            ])
            .map_err(error::db_error("cannot rewrite package notes"))?;
    }
    rewrite_models(connection, &matcher)?;
    Ok(())
}

#[expect(
    clippy::excessive_nesting,
    reason = "model metadata rewrite follows fixed nested JSON fields"
)]
fn rewrite_models(
    connection: &Connection,
    matcher: &ReferenceMatcher,
) -> Result<(), FormatError> {
    let raw: Option<String> = connection
        .query_row("SELECT models FROM col WHERE id = 1", [], |row| row.get(0))
        .optional()
        .map_err(error::db_error("cannot read package note types"))?;
    let Some(stored) = raw else {
        return rewrite_table_blobs(connection, matcher);
    };
    let Ok(mut value) = serde_json::from_str::<Value>(&stored) else {
        return rewrite_table_blobs(connection, matcher);
    };
    let Some(models) = value.as_object_mut() else {
        return rewrite_table_blobs(connection, matcher);
    };
    for model in models.values_mut() {
        let css_text = model
            .get("css")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        if let Some(current_css) = css_text {
            let rewritten = matcher.rewrite_css(&current_css);
            if rewritten.as_ref() != current_css
                && let Some(object) = model.as_object_mut()
            {
                let _ = object.insert(
                    "css".to_owned(),
                    Value::from(rewritten.into_owned()),
                );
            }
        }
        let template_values =
            model.get("tmpls").and_then(Value::as_array).cloned();
        if let Some(current_templates) = template_values {
            for (index, template) in current_templates.iter().enumerate() {
                for key in ["qfmt", "afmt", "bqfmt", "bafmt"] {
                    let template_text =
                        template.get(key).and_then(Value::as_str);
                    if let Some(current_text) = template_text {
                        let rewritten = matcher.rewrite_css(current_text);
                        if rewritten.as_ref() != current_text
                            && let Some(target) = model
                                .get_mut("tmpls")
                                .and_then(Value::as_array_mut)
                                .and_then(|items| items.get_mut(index))
                                .and_then(Value::as_object_mut)
                        {
                            let _ = target.insert(
                                key.to_owned(),
                                Value::from(rewritten.into_owned()),
                            );
                        }
                    }
                }
            }
        }
    }
    let encoded = serde_json::to_string(&value)
        .map_err(error::json_error("cannot encode note types"))?;
    if encoded != stored {
        connection
            .execute(
                "UPDATE col SET models = ?1 WHERE id = 1",
                params![encoded],
            )
            .map_err(error::db_error(
                "cannot rewrite note type media references",
            ))?;
    }
    rewrite_table_blobs(connection, matcher)
}

#[expect(
    clippy::excessive_nesting,
    reason = "config table rewrites follow a fixed shape"
)]
fn rewrite_table_blobs(
    connection: &Connection,
    matcher: &ReferenceMatcher,
) -> Result<(), FormatError> {
    let has_notetypes: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'notetypes')",
            [],
            |row| row.get(0),
        )
        .map_err(error::db_error("cannot inspect note type tables"))?;
    if has_notetypes {
        let rows = query_blobs(connection, "SELECT id, config FROM notetypes")?;
        for (keys, blob) in rows {
            let rewritten = rewrite_protobuf_strings(&blob, &[3], matcher);
            if rewritten != blob {
                connection
                    .execute(
                        "UPDATE notetypes SET config = ?1 WHERE id = ?2",
                        params![
                            rewritten,
                            keys.first().copied().unwrap_or_default()
                        ],
                    )
                    .map_err(error::db_error(
                        "cannot rewrite note type config",
                    ))?;
            }
        }
    }
    let has_templates: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'templates')",
            [],
            |row| row.get(0),
        )
        .map_err(error::db_error("cannot inspect template tables"))?;
    if has_templates {
        let rows =
            query_blobs(connection, "SELECT ntid, ord, config FROM templates")?;
        for (keys, blob) in rows {
            let rewritten = rewrite_protobuf_strings(&blob, &[1, 2], matcher);
            if rewritten != blob {
                connection
                    .execute(
                        "UPDATE templates SET config = ?1 WHERE ntid = ?2 AND ord = ?3",
                        params![
                            rewritten,
                            keys.first().copied().unwrap_or_default(),
                            keys.get(1).copied().unwrap_or_default()
                        ],
                    )
                    .map_err(error::db_error("cannot rewrite template config"))?;
            }
        }
    }
    Ok(())
}

type BlobRow = (Vec<i64>, Vec<u8>);

fn query_blobs(
    connection: &Connection,
    sql: &str,
) -> Result<Vec<BlobRow>, FormatError> {
    let mut statement = connection
        .prepare(sql)
        .map_err(error::db_error("cannot read note type config"))?;
    let columns = statement.column_count();
    statement
        .query_map([], |row| {
            let keys = (0..columns.saturating_sub(1))
                .filter_map(|index| {
                    row.get::<_, Option<i64>>(index).ok().flatten()
                })
                .collect();
            let blob =
                match row.get::<_, SqlValue>(columns.saturating_sub(1))? {
                    SqlValue::Blob(bytes) => bytes,
                    SqlValue::Null
                    | SqlValue::Integer(_)
                    | SqlValue::Real(_)
                    | SqlValue::Text(_) => Vec::new(),
                };
            Ok((keys, blob))
        })
        .map_err(error::db_error("cannot read note type config"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(error::db_error("cannot read note type config"))
}

#[expect(
    clippy::excessive_nesting,
    reason = "protobuf fields have a fixed set of wire types"
)]
fn rewrite_protobuf_strings(
    bytes: &[u8],
    fields: &[u32],
    matcher: &ReferenceMatcher,
) -> Vec<u8> {
    let mut output = Vec::with_capacity(bytes.len());
    let mut cursor = 0;
    while cursor < bytes.len() {
        let Some((tag, after_tag)) = read_protobuf_varint(bytes, cursor) else {
            return bytes.to_vec();
        };
        output.extend_from_slice(
            bytes.get(cursor..after_tag).unwrap_or_default(),
        );
        cursor = after_tag;
        let field = tag >> 3;
        match tag & 0x07 {
            0 => {
                let Some((_, next)) = read_protobuf_varint(bytes, cursor)
                else {
                    return bytes.to_vec();
                };
                output.extend_from_slice(
                    bytes.get(cursor..next).unwrap_or_default(),
                );
                cursor = next;
            }
            1 | 5 => {
                let width =
                    usize::from(tag & 0x07 == 1).checked_mul(8).unwrap_or(4);
                let Some(end) = cursor.checked_add(width) else {
                    return bytes.to_vec();
                };
                let Some(slice) = bytes.get(cursor..end) else {
                    return bytes.to_vec();
                };
                output.extend_from_slice(slice);
                cursor = end;
            }
            2 => {
                let Some((raw_length, after_length)) =
                    read_protobuf_varint(bytes, cursor)
                else {
                    return bytes.to_vec();
                };
                let Ok(length) = usize::try_from(raw_length) else {
                    return bytes.to_vec();
                };
                let Some(end) = after_length.checked_add(length) else {
                    return bytes.to_vec();
                };
                let Some(value) = bytes.get(after_length..end) else {
                    return bytes.to_vec();
                };
                if fields.contains(&u32::try_from(field).unwrap_or_default())
                    && let Ok(text) = str::from_utf8(value)
                {
                    let rewritten = matcher.rewrite_css(text);
                    append_protobuf_varint(&mut output, rewritten.len() as u64);
                    output.extend_from_slice(rewritten.as_bytes());
                } else {
                    output.extend_from_slice(
                        bytes.get(cursor..after_length).unwrap_or_default(),
                    );
                    output.extend_from_slice(value);
                }
                cursor = end;
            }
            _ => return bytes.to_vec(),
        }
    }
    output
}

fn read_protobuf_varint(
    bytes: &[u8],
    mut cursor: usize,
) -> Option<(u64, usize)> {
    let mut value = 0_u64;
    let mut shift = 0_u32;
    loop {
        let byte = *bytes.get(cursor)?;
        cursor = cursor.checked_add(1)?;
        value =
            value.checked_add(u64::from(byte & 0x7F).checked_shl(shift)?)?;
        if byte & 0x80 == 0 {
            return Some((value, cursor));
        }
        shift = shift.checked_add(7)?;
    }
}

fn append_protobuf_varint(bytes: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        bytes.push(u8::try_from(value & 0x7F).unwrap_or_default() | 0x80);
        value >>= 7;
    }
    bytes.push(u8::try_from(value & 0x7F).unwrap_or_default());
}

#[expect(
    clippy::excessive_nesting,
    reason = "model metadata has a fixed set of representations"
)]
fn model_sort_indexes(
    connection: &Connection,
) -> Result<HashMap<i64, usize>, FormatError> {
    let mut indexes = HashMap::new();
    let raw: Option<String> = connection
        .query_row("SELECT models FROM col WHERE id = 1", [], |row| row.get(0))
        .optional()
        .map_err(error::db_error("cannot read package note types"))?;
    if let Some(stored) = raw
        && let Ok(Value::Object(object)) =
            serde_json::from_str::<Value>(&stored)
    {
        for (key, model) in object {
            if let Ok(id) = key.parse::<i64>()
                && let Some(index) = model.get("sortf").and_then(Value::as_i64)
                && index >= 0
            {
                let _ = indexes
                    .insert(id, usize::try_from(index).unwrap_or_default());
            }
        }
    }
    if !indexes.is_empty() {
        return Ok(indexes);
    }
    let exists: i64 = connection
        .query_row(
            "SELECT (EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'notetypes'))
             + (EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'fields'))
             + (EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'templates'))",
            [],
            |row| row.get(0),
        )
        .map_err(error::db_error("cannot inspect package note types"))?;
    if exists == 3
        && let Ok(models) =
            ranki_storage::models_from_tables_with_prefix(connection, "main")
    {
        for model in models {
            let _ =
                indexes.insert(model.id, usize::from(model.sort_field_index));
        }
    }
    Ok(indexes)
}

fn checksum_value(field: &str) -> i64 {
    let digest = sha1_bytes(field.as_bytes());
    let unsigned = u32::from_be_bytes([
        digest.first().copied().unwrap_or_default(),
        digest.get(1).copied().unwrap_or_default(),
        digest.get(2).copied().unwrap_or_default(),
        digest.get(3).copied().unwrap_or_default(),
    ]);
    i64::from(unsigned)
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

/// Export one deck and its subdecks into an `.apkg` file Anki can import.
///
/// # Errors
///
/// Returns an error when the deck does not exist, the collection cannot be
/// read, or the destination package cannot be written.
#[expect(
    clippy::too_many_arguments,
    reason = "collection, media, destination, and deck id are separate inputs"
)]
pub fn export_deck_apkg(
    collection: &Path,
    media_dir: &Path,
    destination: &Path,
    deck_id: Id,
) -> Result<(), FormatError> {
    export_deck_apkg_with_options(
        collection,
        media_dir,
        destination,
        deck_id,
        ExportOptions::default(),
    )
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
    let snapshot = deck_snapshot(collection)?;
    if let Some(id) = deck_id {
        let subtree = deck_subtree(snapshot.path(), id)?;
        if subtree.is_empty() {
            return Err(FormatError::new(format!("deck does not exist: {id}")));
        }
        let connection = Connection::open(snapshot.path())
            .map_err(error::db_error("cannot open export snapshot"))?;
        ranki_storage::register_collations(&connection).map_err(|error| {
            FormatError::with_source("cannot register export collations", error)
        })?;
        filter_records(&connection, &subtree)?;
        filter_deck_metadata(&connection, &subtree)?;
        drop(connection);
    }
    let connection = Connection::open(snapshot.path())
        .map_err(error::db_error("cannot open export snapshot"))?;
    ranki_storage::register_collations(&connection).map_err(|error| {
        FormatError::with_source("cannot register export collations", error)
    })?;
    validate_collection_ids(&connection)?;
    package::normalize_export_collection(
        &connection,
        options.with_scheduling,
        options.with_deck_configs,
        true,
        false,
    )?;
    let media = if options.with_media {
        let reference_index = collection_reference_index(&connection)?;
        media::collect_media_files(media_dir)?
            .into_iter()
            .filter(|file| reference_index.contains(&file.name))
            .collect()
    } else {
        Vec::new()
    };
    let schema = package::collection_schema_version(snapshot.path())?;
    let version = choose_version(schema, options.legacy)?;
    drop(connection);
    package::write_apkg_bytes_with_version(
        &fs::read(snapshot.path())
            .map_err(error::io_error("cannot read export snapshot"))?,
        &media,
        destination,
        version,
        options.overwrite,
        PackageKind::Apkg,
    )
}

fn deck_snapshot(collection: &Path) -> Result<NamedTempFile, FormatError> {
    package::snapshot_collection(collection)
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

fn placeholders(count: usize) -> String {
    (0..count).map(|_| "?").collect::<Vec<_>>().join(", ")
}

#[expect(
    clippy::excessive_nesting,
    reason = "legacy models have a fixed nested shape"
)]
fn model_text(connection: &Connection) -> Result<Vec<String>, FormatError> {
    let raw_models: Option<String> = connection
        .query_row("SELECT models FROM col WHERE id = 1", [], |row| row.get(0))
        .optional()
        .map_err(error::db_error("cannot read note types"))?;
    let Some(stored) = raw_models.filter(|value| !value.trim().is_empty())
    else {
        return Ok(table_model_text(connection).unwrap_or_default());
    };
    if stored.trim() == "{}" {
        return Ok(table_model_text(connection).unwrap_or_default());
    }
    let mut texts = Vec::new();
    if let Ok(Value::Object(models)) = serde_json::from_str::<Value>(&stored) {
        for model in models.values() {
            if let Some(css) = model.get("css").and_then(Value::as_str) {
                texts.push(css.to_owned());
            }
            if let Some(templates) =
                model.get("tmpls").and_then(Value::as_array)
            {
                for template in templates {
                    for key in ["qfmt", "afmt", "bqfmt", "bafmt"] {
                        if let Some(text) =
                            template.get(key).and_then(Value::as_str)
                        {
                            texts.push(text.to_owned());
                        }
                    }
                }
            }
        }
    }
    Ok(texts)
}

fn table_model_text(
    connection: &Connection,
) -> Result<Vec<String>, FormatError> {
    let mut has_tables = true;
    for table in ["notetypes", "fields", "templates"] {
        let exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                params![table],
                |row| row.get(0),
            )
            .map_err(error::db_error("cannot inspect note type tables"))?;
        has_tables &= exists;
    }
    if !has_tables {
        return Ok(Vec::new());
    }
    let models =
        ranki_storage::models_from_tables_with_prefix(connection, "main")
            .map_err(|error| {
                FormatError::with_source(
                    "cannot read exported note types",
                    error,
                )
            })?;
    let mut texts = Vec::new();
    for model in models {
        texts.push(model.css);
        for template in model.templates {
            texts.push(template.question_format);
            texts.push(template.answer_format);
        }
    }
    Ok(texts)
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
    let snapshot = deck_snapshot(collection)?;
    let version = choose_version(
        package::collection_schema_version(snapshot.path())?,
        options.legacy,
    )?;
    let connection = Connection::open(snapshot.path())
        .map_err(error::db_error("cannot open backup snapshot"))?;
    validate_collection_ids(&connection)?;
    if !options.with_scheduling || !options.with_deck_configs {
        ranki_storage::register_collations(&connection).map_err(|error| {
            FormatError::with_source("cannot register backup collations", error)
        })?;
        package::normalize_export_collection(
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
    package::write_apkg_bytes_with_version(
        &fs::read(snapshot.path())
            .map_err(error::io_error("cannot read export snapshot"))?,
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
    let contents = package::read_apkg(package, scratch_dir)?;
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
        let connection = Connection::open(contents.path())
            .map_err(error::db_error("cannot open restored collection"))?;
        rewrite_note_media(&connection, copied.renames())?;
    }

    let backup = if collection.is_file() {
        let backup = backup_path(collection);
        package::backup_collection(collection, &backup)?;
        Some(backup)
    } else {
        None
    };
    fs::rename(contents.path(), collection).map_err(error::io_error(
        format!("cannot replace collection {}", collection.display()),
    ))?;
    copied.keep();
    Ok(RestoreReport {
        media: contents.media.len(),
        backup,
    })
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
    let connection = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(error::db_error("cannot open restored collection"))?;
    ranki_storage::register_collations(&connection).map_err(|error| {
        FormatError::with_source("cannot register restore collations", error)
    })?;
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

#[cfg(test)]
mod tests {
    use super::ReferenceIndex;
    use super::deck_snapshot;
    use super::is_remote_reference;
    use super::package;
    use super::percent_encode;
    use super::sanitize_filename;
    use rusqlite::Connection;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[expect(
        clippy::excessive_nesting,
        reason = "the legacy scan is kept intact for the differential test"
    )]
    fn legacy_names_match(name: &str, references: &[String]) -> bool {
        let normalized = sanitize_filename(name);
        let lowercase = normalized.to_lowercase();
        let variants = [
            name,
            normalized.as_str(),
            lowercase.as_str(),
            &percent_encode(name),
            &percent_encode(&normalized),
        ];
        let variant_matches = |reference: &str| {
            variants.iter().any(|variant| {
                reference == *variant || reference.eq_ignore_ascii_case(variant)
            })
        };
        let sanitized_matches = |reference: &str| {
            !is_remote_reference(reference)
                && sanitize_filename(reference) == normalized
        };
        references.iter().any(|reference| {
            variant_matches(reference) || sanitized_matches(reference)
        })
    }

    #[test]
    fn index_matches_percent_encoded_aliases() {
        let references =
            strings(&["my%20photo.png", "pic%3Aa.png", "My%20Photo.PNG"]);
        let index = ReferenceIndex::new(&references);
        assert!(index.contains("my photo.png"));
        assert!(index.contains("pic:a.png"));
        assert!(index.contains("MY%20PHOTO.PNG"));
        assert!(!index.contains("unrelated.png"));
    }

    #[test]
    fn index_preserves_ascii_and_unicode_case_behavior() {
        let ascii = ReferenceIndex::new(&strings(&["PIC.png"]));
        assert!(ascii.contains("pic.png"));
        assert!(ascii.contains("Pic.PNG"));

        let unicode_lower = ReferenceIndex::new(&strings(&["café.png"]));
        assert!(unicode_lower.contains("CAFÉ.PNG"));

        let unicode_distinct = ReferenceIndex::new(&strings(&["straße.png"]));
        assert!(!unicode_distinct.contains("STRASSE.PNG"));
        let dotted = ReferenceIndex::new(&strings(&["i.png"]));
        assert!(!dotted.contains("İ.png"));
    }

    #[test]
    fn index_matches_sanitized_names() {
        let index = ReferenceIndex::new(&strings(&["café.png", "ab.png"]));
        assert!(index.contains("cafe\u{301}.png"));
        assert!(index.contains("a:b.png"));

        let reverse =
            ReferenceIndex::new(&strings(&["cafe\u{301}.png", "a:b.png"]));
        assert!(reverse.contains("café.png"));
        assert!(reverse.contains("ab.png"));
    }

    #[test]
    fn index_ignores_sanitization_for_remote_references() {
        let index = ReferenceIndex::new(&strings(&[
            "https://example.com/a:b.png",
            "//cdn.example.com/a:b.png",
            "DATA:image/png;base64,abc",
            "blob:media",
        ]));
        assert!(!index.contains("ab.png"));
        assert!(!index.contains("abc"));

        let exact =
            ReferenceIndex::new(&strings(&["HTTPS://EXAMPLE.COM/A:B.PNG"]));
        assert!(exact.contains("https://example.com/a:b.png"));
    }

    #[test]
    fn index_handles_duplicate_names_and_references() {
        let index = ReferenceIndex::new(&strings(&[
            "dup.png",
            "dup.png",
            "DUP.PNG",
            "other.png",
        ]));
        let names = strings(&["dup.png", "dup.png", "missing.png", "dup.png"]);
        let matched: Vec<&str> = names
            .iter()
            .filter(|name| index.contains(name))
            .map(String::as_str)
            .collect();
        assert_eq!(matched, ["dup.png", "dup.png", "dup.png"]);
    }

    #[test]
    fn index_agrees_with_scanning_every_reference() {
        let names = strings(&[
            "pic.png",
            "PIC.PNG",
            "my photo.png",
            "my%20photo.png",
            "cafe\u{301}.png",
            "café.png",
            "a:b.png",
            "ab.png",
            "https://example.com/a:b.png",
            "İ.png",
            "i.png",
            "STRASSE.png",
            "straße.png",
            "dup.png",
        ]);
        let references = strings(&[
            "pic.png",
            "PIC.PNG",
            "my%20photo.png",
            "my photo.png",
            "café.png",
            "cafe\u{301}.png",
            "ab.png",
            "a:b.png",
            "https://example.com/a:b.png",
            "//cdn.example.com/pic.png",
            "data:image/png;base64,abc",
            "BLOB:abc",
            "i.png",
            "İ.png",
            "straße.png",
            "STRASSE.png",
            "dup.png",
            "dup.png",
        ]);
        let index = ReferenceIndex::new(&references);
        for name in &names {
            assert_eq!(
                index.contains(name),
                legacy_names_match(name, &references),
                "{name}"
            );
        }
    }

    #[test]
    fn deck_snapshot_reuses_the_package_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let collection = dir.path().join("source.anki2");
        let _store = ranki_storage::Collection::create(&collection).unwrap();

        let snapshot = deck_snapshot(&collection).unwrap();
        let name = snapshot.path().file_name().unwrap().to_string_lossy();
        assert!(name.starts_with(".ranki-export-"), "{name}");
        assert!(name.ends_with(".anki2"), "{name}");

        let connection = Connection::open(snapshot.path()).unwrap();
        let version: i64 = connection
            .query_row("SELECT ver FROM col WHERE id = 1", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            version,
            package::collection_schema_version(&collection).unwrap()
        );
    }
}
