use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::io::Read as _;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use percent_encoding::AsciiSet;
use percent_encoding::NON_ALPHANUMERIC;
use percent_encoding::utf8_percent_encode;
use ranki_model::encode_hex;
use sha1::Digest;
use sha1::Sha1;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::is_nfc;

use crate::FormatError;
use crate::error::io_error;
use crate::media_db::MediaRecord;
use crate::package::collection_reference_index;
use crate::package::is_remote_reference;
use crate::schema;

use crate::media_db::MediaRowBackup;
use crate::media_db::media_checksums;
use crate::media_db::media_db_path;
use crate::media_db::media_row_backup;
use crate::media_db::record_media;
use crate::media_db::restore_media_row;
use crate::media_db::tombstone_media;
use crate::text::latex_media_names;
use crate::text::media_reference_names;
use crate::text::rewrite_media_references;

const MAX_MEDIA_FILENAME_LENGTH: usize = 120;

/// A media file stored in a package.
#[derive(Debug, Clone)]
pub struct MediaEntry {
    pub name: String,
    pub bytes: Vec<u8>,
}

impl MediaEntry {
    pub const fn new(name: String, bytes: Vec<u8>) -> Self {
        Self { name, bytes }
    }
}

/// A filename change that must be applied to note fields.
#[derive(Debug, Clone)]
pub struct MediaRename {
    pub from: String,
    pub to: String,
}

/// Tracks media written during one import and removes it unless kept.
#[derive(Debug, Default)]
pub struct MediaCopy {
    renames: Vec<MediaRename>,
    created: Vec<PathBuf>,
}

impl MediaCopy {
    pub fn renames(&self) -> &[MediaRename] {
        &self.renames
    }

    pub fn keep(mut self) {
        self.created.clear();
    }
}

impl Drop for MediaCopy {
    fn drop(&mut self) {
        for path in &self.created {
            let _ = fs::remove_file(path);
        }
    }
}

/// A media file found in a media directory during export.
#[derive(Debug, Clone)]
pub struct MediaFile {
    pub name: String,
    pub path: PathBuf,
}

/// Normalizes a media filename the way Anki does.
#[expect(
    clippy::manual_pattern_char_comparison,
    reason = "an array pattern matches a sequence, not either separator"
)]
pub fn sanitize_filename(name: &str) -> String {
    let normalized: Cow<'_, str> = if is_nfc(name) {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(name.nfc().collect())
    };
    let base = normalized
        .rsplit(|character| character == '/' || character == '\\')
        .next()
        .unwrap_or(&normalized);
    let cleaned: String = base
        .chars()
        .filter(|character| !is_disallowed_char(*character))
        .map(|character| {
            if character == '\u{a0}' {
                ' '
            } else {
                character
            }
        })
        .collect();
    let device = append_device_suffix(&cleaned);
    let trailing = append_trailing_suffix(&device);
    truncate_filename(&trailing)
}

const fn is_disallowed_char(character: char) -> bool {
    matches!(
        character,
        '[' | ']' | '<' | '>' | ':' | '"' | '/' | '?' | '*' | '^' | '\\' | '|'
    ) || character.is_ascii_control()
}

fn append_device_suffix(name: &str) -> String {
    let (stem, extension) = name.split_once('.').unwrap_or((name, ""));
    let device = stem.to_ascii_uppercase();
    let reserved = matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (device.len() == 4
            && (device.starts_with("COM") || device.starts_with("LPT"))
            && device.as_bytes().get(3).is_some_and(u8::is_ascii_digit)
            && device.as_bytes().get(3) != Some(&b'0'));
    if reserved {
        if extension.is_empty() {
            format!("{name}_")
        } else {
            format!("{stem}_.{extension}")
        }
    } else {
        name.to_owned()
    }
}

fn append_trailing_suffix(name: &str) -> String {
    if name.ends_with('.') || name.ends_with(' ') {
        format!("{name}_")
    } else {
        name.to_owned()
    }
}

fn truncate_filename(name: &str) -> String {
    if name.len() <= MAX_MEDIA_FILENAME_LENGTH {
        return name.to_owned();
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, extension),
        _ => (name, ""),
    };
    let ext = truncate_boundary(extension, 10);
    let stem_length = MAX_MEDIA_FILENAME_LENGTH
        .saturating_sub(ext.len())
        .saturating_sub(if ext.is_empty() { 1 } else { 2 });
    let base = truncate_boundary(stem, stem_length);
    let mut output = if ext.is_empty() {
        base.to_owned()
    } else {
        format!("{base}.{ext}")
    };
    if output.ends_with('.') || output.ends_with(' ') {
        output.push('_');
    }
    output
}

fn truncate_boundary(value: &str, maximum: usize) -> &str {
    if value.len() <= maximum {
        return value;
    }
    let mut end = maximum;
    while !value.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    value.get(..end).unwrap_or_default()
}

pub fn collect_media_files(
    media_dir: &Path,
) -> Result<Vec<MediaFile>, FormatError> {
    if !media_dir.exists() {
        return Ok(Vec::new());
    }

    let mut files = Vec::new();
    let entries = fs::read_dir(media_dir).map_err(io_error(format!(
        "cannot read media directory {}",
        media_dir.display()
    )))?;
    for directory_entry in entries {
        let entry = directory_entry.map_err(io_error(format!(
            "cannot read media directory {}",
            media_dir.display()
        )))?;
        let file_type = entry.file_type().map_err(io_error(format!(
            "cannot inspect media file {}",
            entry.path().display()
        )))?;
        if !file_type.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            return Err(FormatError::new(format!(
                "media filename is not valid UTF-8: {}",
                entry.path().display()
            )));
        };
        files.push(MediaFile {
            name: name.to_owned(),
            path: entry.path(),
        });
    }
    files.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(files)
}

#[expect(
    clippy::excessive_nesting,
    reason = "media copying has a fixed set of filename and collision cases"
)]
pub fn copy_media_with_db(
    media_dir: &Path,
    media_db: &Path,
    entries: &[MediaEntry],
) -> Result<MediaCopy, FormatError> {
    fs::create_dir_all(media_dir).map_err(io_error(format!(
        "cannot create media directory {}",
        media_dir.display()
    )))?;

    let exact_names: HashSet<&str> =
        entries.iter().map(|entry| entry.name.as_str()).collect();
    let mut cache = MediaCache::new(media_dir);
    let mut copied = MediaCopy::default();
    let mut records = Vec::new();
    for entry in entries {
        let normalized = sanitize_filename(&entry.name);
        if normalized.is_empty() {
            return Err(FormatError::new(format!(
                "invalid media filename in package: '{}'",
                entry.name
            )));
        }
        let lowercase = normalized.to_lowercase();
        let hash = sha1_bytes(&entry.bytes);
        let final_name = unique_name(&normalized, hash, &mut cache)?;
        let destination = media_dir.join(&final_name);
        if !cache.contains(&final_name) {
            write_new_file(
                &destination,
                &entry.bytes,
                &destination.display().to_string(),
            )?;
            cache.record(&final_name, hash);
            copied.created.push(destination.clone());
        }
        records.push(MediaRecord {
            name: final_name.clone(),
            sha1: hash,
            mtime: file_mtime(&destination)?,
            dirty: true,
        });

        let mut sources = vec![entry.name.as_str()];
        for alias in [normalized.as_str(), lowercase.as_str()] {
            if !sources.contains(&alias) && !exact_names.contains(alias) {
                sources.push(alias);
            }
        }
        for source in sources {
            if source != final_name {
                copied.renames.push(MediaRename {
                    from: source.to_owned(),
                    to: final_name.clone(),
                });
            }
        }
    }
    record_media(media_db, &records)?;
    Ok(copied)
}

fn file_mtime(path: &Path) -> Result<i64, FormatError> {
    let modified = fs::metadata(path)
        .map_err(io_error(format!(
            "cannot inspect media file {}",
            path.display()
        )))?
        .modified()
        .map_err(io_error(format!(
            "cannot inspect media file {}",
            path.display()
        )))?;
    let elapsed = modified.duration_since(UNIX_EPOCH).map_err(|_| {
        FormatError::new("media file time is before the Unix epoch")
    })?;
    i64::try_from(elapsed.as_secs())
        .map_err(|_| FormatError::new("media file time is out of range"))
}

/// A media file taken out of the folder, and where it waits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrunedMedia {
    /// Where the file was.
    pub original: PathBuf,
    /// Where it waits, so a removal can be undone.
    pub trashed: PathBuf,
    /// The media row as it stood before the file was trashed, so undoing
    /// the removal can put it back instead of leaving the tombstone.
    pub prior_row: Option<MediaRowBackup>,
}

/// The folder pruned media waits in, as Anki names it.
pub fn trash_dir(media_dir: &Path) -> PathBuf {
    media_dir.with_file_name("media.trash")
}

/// Removes the media the deleted note's `fields` referred to and nothing else
/// refers to any more.
///
/// An image or sound another note or a note type still names is kept, so a
/// file shared between notes survives the deletion of one of them. The names
/// come from the note as it was before it was deleted. The next media sync
/// uploads the removals, so `AnkiWeb` drops the files too.
///
/// A file is moved into [`trash_dir`] rather than deleted, so undoing the
/// removal can put it back.
///
/// # Errors
///
/// Returns an error when the collection cannot be read or a file that should
/// go cannot be moved.
pub fn remove_unused_media(
    collection: &Path,
    media_dir: &Path,
    fields: &[String],
) -> Result<Vec<PrunedMedia>, FormatError> {
    let named = named_files(media_dir, fields);
    if named.is_empty() {
        return Ok(Vec::new());
    }
    let referenced = {
        let connection = schema::open_collection_read_only(collection)?;
        collection_reference_index(&connection)?
    };
    let mut removed = Vec::new();
    for name in named {
        if referenced.contains(&name) {
            continue;
        }
        if let Some(file) = trash_file(media_dir, &name)? {
            removed.push(file);
        }
    }
    Ok(removed)
}

/// What a media check found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaCheck {
    /// Names the collection refers to with no file on disk.
    pub missing: Vec<String>,
    /// Files on disk nothing refers to. Static names are left out.
    pub unreferenced: Vec<String>,
    /// Files whose bytes do not match the checksum the media database holds.
    pub checksum_mismatches: Vec<String>,
}

impl MediaCheck {
    #[must_use]
    pub const fn is_ok(&self) -> bool {
        self.missing.is_empty()
            && self.unreferenced.is_empty()
            && self.checksum_mismatches.is_empty()
    }
}

/// Reports missing files, unreferenced files, and checksum mismatches
/// without changing anything.
///
/// # Errors
///
/// Returns an error when the collection or a media file cannot be read.
pub fn check_media(
    collection: &Path,
    media_dir: &Path,
) -> Result<MediaCheck, FormatError> {
    let referenced = {
        let connection = schema::open_collection_read_only(collection)?;
        collection_reference_index(&connection)?
    };
    let files = collect_media_files(media_dir)?;
    let on_disk: HashSet<String> = files
        .iter()
        .map(|file| sanitize_filename(&file.name).to_lowercase())
        .collect();
    let referenced_names = referenced.names();
    let missing = referenced_names
        .iter()
        .filter(|name| {
            !name.is_empty()
                && !on_disk.contains(&sanitize_filename(name).to_lowercase())
        })
        .cloned()
        .collect();
    let unreferenced = files
        .iter()
        .map(|file| file.name.clone())
        .filter(|name| {
            !is_static_media_name(name) && !referenced.contains(name)
        })
        .collect();
    let checksum_mismatches = checksum_mismatches(
        &files,
        &media_checksums(&media_db_path(media_dir))?,
    )?;
    Ok(MediaCheck {
        missing,
        unreferenced,
        checksum_mismatches,
    })
}

/// Moves every unreferenced file into the trash, as [`remove_unused_media`]
/// does for one deleted note. Each media database row becomes a tombstone
/// so the next media sync uploads the deletion. Files are
/// trashed rather than deleted, so a caller can put them back.
///
/// # Errors
///
/// Returns an error when the collection cannot be read or a file cannot move.
pub fn purge_unused_media(
    collection: &Path,
    media_dir: &Path,
) -> Result<Vec<PrunedMedia>, FormatError> {
    let check = check_media(collection, media_dir)?;
    let mut removed = Vec::new();
    for name in &check.unreferenced {
        if let Some(file) = trash_file(media_dir, name)? {
            removed.push(file);
        }
    }
    Ok(removed)
}

/// The SHA1 of a file, read in chunks so a large file stays out of memory.
fn sha1_file_hex(path: &Path) -> Result<String, FormatError> {
    let mut file = fs::File::open(path).map_err(io_error(format!(
        "cannot read media file {}",
        path.display()
    )))?;
    let mut hasher = Sha1::new();
    let mut buffer = [0_u8; 8192];
    loop {
        let read = file.read(&mut buffer).map_err(io_error(format!(
            "cannot read media file {}",
            path.display()
        )))?;
        if read == 0 {
            break;
        }
        hasher.update(buffer.get(..read).unwrap_or_default());
    }
    let digest = hasher.finalize();
    let mut bytes = [0_u8; 20];
    bytes.copy_from_slice(digest.as_slice());
    Ok(encode_hex(&bytes))
}

/// Files whose bytes do not match the checksum the media database holds.
fn checksum_mismatches(
    files: &[MediaFile],
    recorded: &HashMap<String, String>,
) -> Result<Vec<String>, FormatError> {
    let mut mismatches = Vec::new();
    for file in files {
        let Some(expected) = recorded.get(&file.name) else {
            continue;
        };
        let actual = sha1_file_hex(&file.path)?;
        if !actual.eq_ignore_ascii_case(expected) {
            mismatches.push(file.name.clone());
        }
    }
    Ok(mismatches)
}

/// Moves pruned files back where they were, for an undone removal.
///
/// # Errors
///
/// Returns an error when a file cannot be moved back.
pub fn restore_media(pruned: &[PrunedMedia]) -> Result<(), FormatError> {
    for file in pruned {
        if file.original.exists() || !file.trashed.exists() {
            continue;
        }
        if let Some(parent) = file.original.parent() {
            fs::create_dir_all(parent).map_err(io_error(format!(
                "cannot create {}",
                parent.display()
            )))?;
        }
        fs::rename(&file.trashed, &file.original).map_err(io_error(
            format!("cannot restore media file {}", file.original.display()),
        ))?;
        let Some(media_dir) = file.original.parent() else {
            continue;
        };
        let Some(name) =
            file.original.file_name().and_then(|name| name.to_str())
        else {
            continue;
        };
        restore_media_row(
            &media_db_path(media_dir),
            name,
            file.prior_row.as_ref(),
        )?;
    }
    Ok(())
}

/// The distinct files in `media_dir` that the note's fields name.
#[expect(
    clippy::excessive_nesting,
    reason = "each field contributes ordinary and LaTeX references"
)]
fn named_files(media_dir: &Path, fields: &[String]) -> Vec<String> {
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    for field in fields {
        let references = media_reference_names(field, true)
            .into_iter()
            .filter(|reference| !is_remote_reference(reference))
            .chain(latex_media_names(field));
        for reference in references {
            let name = sanitize_filename(&reference);
            let known = !name.is_empty()
                && seen.insert(name.clone())
                && media_dir.join(&name).is_file();
            if known {
                names.push(name);
            }
        }
    }
    names
}

/// Moves one file into the trash folder, as Anki does.
///
/// A name already in the trash is replaced, so the folder cannot grow a second
/// copy of the same file.
fn trash_file(
    media_dir: &Path,
    name: &str,
) -> Result<Option<PrunedMedia>, FormatError> {
    let trash = trash_dir(media_dir);
    fs::create_dir_all(&trash)
        .map_err(io_error(format!("cannot create {}", trash.display())))?;
    let original = media_dir.join(name);
    if !original.exists() {
        return Ok(None);
    }
    let trashed = trash.join(name);
    let db_path = media_db_path(media_dir);
    let prior_row = media_row_backup(&db_path, name)?;
    tombstone_media(&db_path, name)?;
    match fs::rename(&original, &trashed) {
        Ok(()) => Ok(Some(PrunedMedia {
            original,
            trashed,
            prior_row,
        })),
        Err(error) => {
            let _ = restore_media_row(&db_path, name, prior_row.as_ref());
            if error.kind() == io::ErrorKind::NotFound {
                Ok(None)
            } else {
                Err(io_error(format!(
                    "cannot remove unused media file {}",
                    original.display()
                ))(error))
            }
        }
    }
}

/// True for the package media Anki copies without tracking a reference.
///
/// Anki imports every entry whose name starts with an underscore or `latex-`,
/// whatever the collection says about it.
pub fn is_static_media_name(name: &str) -> bool {
    name.starts_with('_') || name.starts_with("latex-")
}

pub fn sha1_bytes(bytes: &[u8]) -> [u8; 20] {
    let digest = Sha1::digest(bytes);
    let mut output = [0_u8; 20];
    output.copy_from_slice(digest.as_slice());
    output
}

pub fn sha1_hex(bytes: &[u8]) -> String {
    encode_hex(&sha1_bytes(bytes))
}

pub fn write_new_file(
    path: &Path,
    bytes: &[u8],
    context: &str,
) -> Result<(), FormatError> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(io_error(format!("cannot create {context}")))?;
    if let Err(error) = file.write_all(bytes) {
        let _ = fs::remove_file(path);
        return Err(io_error(format!("cannot write {context}"))(error));
    }
    Ok(())
}

struct MediaCache {
    directory: PathBuf,
    files: HashMap<String, Option<[u8; 20]>>,
}

impl MediaCache {
    fn new(directory: &Path) -> Self {
        Self {
            directory: directory.to_path_buf(),
            files: HashMap::new(),
        }
    }

    fn hash(&mut self, name: &str) -> Result<Option<[u8; 20]>, FormatError> {
        if let Some(cached) = self.files.get(name) {
            return Ok(*cached);
        }
        let path = self.directory.join(name);
        let hash = match fs::read(&path) {
            Ok(bytes) => Some(sha1_bytes(&bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(FormatError::with_source(
                    format!("cannot inspect media file {}", path.display()),
                    error,
                ));
            }
        };
        let _ = self.files.insert(name.to_owned(), hash);
        Ok(hash)
    }

    fn contains(&self, name: &str) -> bool {
        self.files.get(name).is_some_and(Option::is_some)
    }

    fn record(&mut self, name: &str, hash: [u8; 20]) {
        let _ = self.files.insert(name.to_owned(), Some(hash));
    }
}

fn unique_name(
    preferred: &str,
    hash: [u8; 20],
    cache: &mut MediaCache,
) -> Result<String, FormatError> {
    let existing = cache.hash(preferred)?;
    if existing.is_none_or(|current| current == hash) {
        return Ok(preferred.to_owned());
    }
    let hash_name = hash_suffix_name(preferred, &hash);
    if cache
        .hash(&hash_name)?
        .is_none_or(|current| current == hash)
    {
        return Ok(hash_name);
    }
    for suffix in 1..=u32::MAX {
        let candidate = numbered_name(&hash_name, suffix);
        if cache
            .hash(&candidate)?
            .is_none_or(|current| current == hash)
        {
            return Ok(candidate);
        }
    }
    Err(FormatError::new(format!(
        "cannot find a free media filename for '{preferred}'"
    )))
}

fn numbered_name(name: &str, suffix: u32) -> String {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let ext = truncate_boundary(extension, 10);
    let suffix_text = format!("_{suffix}");
    let ext_budget = ext.len().saturating_add(usize::from(!ext.is_empty()));
    let stem_length = MAX_MEDIA_FILENAME_LENGTH
        .saturating_sub(suffix_text.len())
        .saturating_sub(ext_budget);
    let base = truncate_boundary(stem, stem_length);
    if ext.is_empty() {
        format!("{base}{suffix_text}")
    } else {
        format!("{base}{suffix_text}.{ext}")
    }
}

fn hash_suffix_name(preferred: &str, hash: &[u8; 20]) -> String {
    let (stem, extension) = match preferred.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, extension),
        _ => (preferred, ""),
    };
    let ext = truncate_boundary(extension, 10);
    let stem_length = MAX_MEDIA_FILENAME_LENGTH
        .saturating_sub(41)
        .saturating_sub(ext.len())
        .saturating_sub(2);
    let base = truncate_boundary(stem, stem_length);
    let hash_text = encode_hex(hash);
    if ext.is_empty() {
        format!("{base}-{hash_text}")
    } else {
        format!("{base}-{hash_text}.{ext}")
    }
}

/// Matches media renames inside HTML and sound references.
#[derive(Debug, Default)]
pub struct ReferenceMatcher {
    renames: HashMap<String, String>,
    lowercase: HashMap<String, String>,
}

impl ReferenceMatcher {
    #[expect(
        clippy::excessive_nesting,
        reason = "rename keys and their encoded forms are added together"
    )]
    pub fn new(renames: &[MediaRename]) -> Self {
        let exact: HashSet<&str> =
            renames.iter().map(|rename| rename.from.as_str()).collect();
        let mut lower_counts: HashMap<String, usize> = HashMap::new();
        for rename in renames {
            let count =
                lower_counts.entry(rename.from.to_lowercase()).or_default();
            *count = count.saturating_add(1);
        }
        let mut map = HashMap::new();
        let mut lowercase = HashMap::new();
        for rename in renames {
            let _ = map.insert(rename.from.clone(), rename.to.clone());
            let key = rename.from.to_lowercase();
            if lower_counts.get(&key).copied().unwrap_or_default() == 1 {
                let _ = lowercase.insert(key, rename.to.clone());
            }
            let encoded = percent_encode(&rename.from);
            if encoded != rename.from && !exact.contains(encoded.as_str()) {
                let _ = map.insert(encoded.clone(), rename.to.clone());
                let encoded_key = encoded.to_lowercase();
                if lower_counts.get(&encoded_key).copied().unwrap_or_default()
                    == 1
                {
                    let _ = lowercase.insert(encoded_key, rename.to.clone());
                }
            }
        }
        Self {
            renames: map,
            lowercase,
        }
    }

    pub fn rewrite_css<'a>(&self, text: &'a str) -> Cow<'a, str> {
        self.rewrite_with(text, true)
    }

    #[expect(
        clippy::excessive_nesting,
        reason = "lookup table fallback is clearer inline"
    )]
    fn rewrite_with<'a>(&self, text: &'a str, allow_css: bool) -> Cow<'a, str> {
        rewrite_media_references(
            text,
            &|name| {
                self.renames.get(name).cloned().or_else(|| {
                    self.lowercase.get(&name.to_lowercase()).cloned()
                })
            },
            allow_css,
        )
    }
}

/// Every byte escapes except the four RFC 3986 unreserved punctuation marks.
const MEDIA_NAME_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

pub fn percent_encode(value: &str) -> String {
    utf8_percent_encode(value, MEDIA_NAME_SET).to_string()
}

#[cfg(test)]
mod tests {
    use super::{check_media, purge_unused_media, sha1_bytes};
    use crate::media_db::{MediaRecord, media_db_path, record_media};
    use crate::schema::open_or_create_for_import;
    use std::fs;

    #[test]
    fn purge_trashes_unreferenced_files_and_tombstones_their_media_rows() {
        let directory = tempfile::tempdir().unwrap();
        let collection = directory.path().join("collection.anki2");
        let media_dir = directory.path().join("collection.media");
        fs::create_dir_all(&media_dir).unwrap();
        drop(
            open_or_create_for_import(&collection, Some(1_700_000_000))
                .unwrap(),
        );
        fs::write(media_dir.join("stray.png"), b"stray").unwrap();
        record_media(
            &media_db_path(&media_dir),
            &[MediaRecord {
                name: "stray.png".to_owned(),
                sha1: sha1_bytes(b"stray"),
                mtime: 1_700_000_000,
                dirty: false,
            }],
        )
        .unwrap();

        let check = check_media(&collection, &media_dir).unwrap();
        assert_eq!(check.unreferenced, ["stray.png"]);

        let removed = purge_unused_media(&collection, &media_dir).unwrap();
        assert_eq!(removed.len(), 1);
        assert!(!media_dir.join("stray.png").exists());
        assert!(removed[0].trashed.exists());
        // The row becomes a tombstone (no checksum, dirty) so the next
        // media sync uploads the deletion instead of fetching the file
        // back from AnkiWeb.
        let connection =
            rusqlite::Connection::open(media_db_path(&media_dir)).unwrap();
        let row: (Option<String>, i64, i64) = connection
            .query_row(
                "SELECT csum, mtime, dirty FROM media WHERE fname = 'stray.png'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(row, (None, 0, 1));
        // Undoing the purge puts the file and its prior row back.
        super::restore_media(&removed).unwrap();
        assert!(media_dir.join("stray.png").exists());
        let row: (Option<String>, i64, i64) = connection
            .query_row(
                "SELECT csum, mtime, dirty FROM media WHERE fname = 'stray.png'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            row,
            (
                Some(super::encode_hex(&sha1_bytes(b"stray"))),
                1_700_000_000,
                0
            )
        );
    }

    #[test]
    fn a_case_variant_of_a_referenced_file_is_not_missing() {
        let directory = tempfile::tempdir().unwrap();
        let collection = directory.path().join("collection.anki2");
        let media_dir = directory.path().join("collection.media");
        fs::create_dir_all(&media_dir).unwrap();
        let connection =
            open_or_create_for_import(&collection, Some(1_700_000_000))
                .unwrap();
        connection
            .execute(
                "INSERT INTO notes VALUES (1, 'guid', 1, 0, 0, '', '<img src=\"Photo.PNG\">', '', 0, 0, '')",
                [],
            )
            .unwrap();
        drop(connection);
        fs::write(media_dir.join("photo.png"), b"photo").unwrap();

        let check = check_media(&collection, &media_dir).unwrap();
        assert!(check.missing.is_empty(), "missing: {:?}", check.missing);
        assert!(
            check.unreferenced.is_empty(),
            "unreferenced: {:?}",
            check.unreferenced
        );
    }

    #[test]
    fn a_percent_encoded_reference_names_the_decoded_file() {
        let directory = tempfile::tempdir().unwrap();
        let collection = directory.path().join("collection.anki2");
        let media_dir = directory.path().join("collection.media");
        fs::create_dir_all(&media_dir).unwrap();
        let connection =
            open_or_create_for_import(&collection, Some(1_700_000_000))
                .unwrap();
        connection
            .execute(
                "INSERT INTO notes VALUES (1, 'guid', 1, 0, 0, '', '<img src=\"a%20b.png\">', '', 0, 0, '')",
                [],
            )
            .unwrap();
        drop(connection);
        fs::write(media_dir.join("a b.png"), b"photo").unwrap();

        let check = check_media(&collection, &media_dir).unwrap();
        assert!(check.missing.is_empty(), "missing: {:?}", check.missing);
        assert!(
            check.unreferenced.is_empty(),
            "unreferenced: {:?}",
            check.unreferenced
        );
    }

    #[test]
    fn a_non_ascii_case_variant_of_a_reference_is_not_unreferenced() {
        let directory = tempfile::tempdir().unwrap();
        let collection = directory.path().join("collection.anki2");
        let media_dir = directory.path().join("collection.media");
        fs::create_dir_all(&media_dir).unwrap();
        let connection =
            open_or_create_for_import(&collection, Some(1_700_000_000))
                .unwrap();
        connection
            .execute(
                "INSERT INTO notes VALUES (1, 'guid', 1, 0, 0, '', '<img src=\"Änderung.png\">', '', 0, 0, '')",
                [],
            )
            .unwrap();
        drop(connection);
        fs::write(media_dir.join("änderung.png"), b"photo").unwrap();

        let check = check_media(&collection, &media_dir).unwrap();
        assert!(check.missing.is_empty(), "missing: {:?}", check.missing);
        assert!(
            check.unreferenced.is_empty(),
            "unreferenced: {:?}",
            check.unreferenced
        );
    }

    #[test]
    fn a_reference_that_only_matches_after_decoding_is_not_unreferenced() {
        let directory = tempfile::tempdir().unwrap();
        let collection = directory.path().join("collection.anki2");
        let media_dir = directory.path().join("collection.media");
        fs::create_dir_all(&media_dir).unwrap();
        let connection =
            open_or_create_for_import(&collection, Some(1_700_000_000))
                .unwrap();
        connection
            .execute(
                "INSERT INTO notes VALUES (1, 'guid', 1, 0, 0, '', '<img src=\"a%3Ab.png\">', '', 0, 0, '')",
                [],
            )
            .unwrap();
        drop(connection);
        fs::write(media_dir.join("ab.png"), b"photo").unwrap();

        let check = check_media(&collection, &media_dir).unwrap();
        assert!(check.missing.is_empty(), "missing: {:?}", check.missing);
        assert!(
            check.unreferenced.is_empty(),
            "unreferenced: {:?}",
            check.unreferenced
        );
    }
}
