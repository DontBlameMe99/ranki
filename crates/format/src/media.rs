use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::HashSet;
use std::fs;
use std::io;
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

use crate::media_db::record_media;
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
    i64::try_from(elapsed.as_millis())
        .map_err(|_| FormatError::new("media file time is out of range"))
}

/// A media file taken out of the folder, and where it waits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrunedMedia {
    /// Where the file was.
    pub original: PathBuf,
    /// Where it waits, so a removal can be undone.
    pub trashed: PathBuf,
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
        let references = media_reference_names(field, false)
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
    let trashed = trash.join(name);
    match fs::rename(&original, &trashed) {
        Ok(()) => Ok(Some(PrunedMedia { original, trashed })),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(format!(
            "cannot remove unused media file {}",
            original.display()
        ))(error)),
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

    pub fn rewrite<'a>(&self, text: &'a str) -> Cow<'a, str> {
        self.rewrite_with(text, false)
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
    use std::fs;
    use std::path::Path;

    use super::Cow;
    use super::MediaEntry;
    use super::MediaRename;
    use super::PrunedMedia;
    use super::ReferenceMatcher;
    use super::copy_media_with_db;
    use super::remove_unused_media;
    use super::restore_media;
    use super::sanitize_filename;
    use super::sha1_bytes;
    use super::trash_dir;
    use ranki_model::NewNote;
    use ranki_model::Store as _;
    use ranki_storage::Collection;
    use tempfile::TempDir;

    #[test]
    fn normalizes_unicode_device_names_and_length() {
        assert_eq!(sanitize_filename("cafe\u{301}.mp3"), "café.mp3");
        assert_eq!(sanitize_filename("con.jpg[]><:\"?*^|"), "con_.jpg");
        assert_eq!(sanitize_filename("com1.txt"), "com1_.txt");
        assert_eq!(sanitize_filename("test."), "test._");
        assert_eq!(sanitize_filename(" lead.png"), " lead.png");
        let long = format!("{}.jpg", "x".repeat(200));
        let normalized = sanitize_filename(&long);
        assert!(normalized.len() <= 120, "{normalized}");
        assert_eq!(
            Path::new(&normalized)
                .extension()
                .and_then(|ext| ext.to_str()),
            Some("jpg")
        );
    }

    #[test]
    fn conflicting_media_uses_sha1_suffix() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("media");
        fs::create_dir_all(&media).unwrap();
        fs::write(media.join("pic.png"), b"old").unwrap();
        let db = dir.path().join("media.db2");

        let renames = copy_media_with_db(
            &media,
            &db,
            &[MediaEntry::new("pic.png".to_owned(), b"new".to_vec())],
        )
        .unwrap();

        let hashed_name = format!("pic-{}.png", super::sha1_hex(b"new"));
        let copied = renames;
        let renames = copied.renames();
        assert_eq!(renames.len(), 1);
        assert_eq!(renames[0].from, "pic.png");
        assert_eq!(renames[0].to, hashed_name);
        assert!(media.join(&hashed_name).is_file());
        assert!(hashed_name.len() <= 120, "{hashed_name}");
        assert_eq!(fs::read(media.join(&hashed_name)).unwrap(), b"new");
    }

    #[test]
    fn imported_media_keeps_the_case_of_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("media");
        let names = [
            "1-Brass-Buddha-Dharmachakra-Statue.jpg",
            "_eidetic_CormorantGaramond_w600_latin.woff2",
        ];
        let entries: Vec<MediaEntry> = names
            .iter()
            .map(|name| {
                MediaEntry::new((*name).to_owned(), name.as_bytes().to_vec())
            })
            .collect();

        let copy =
            copy_media_with_db(&media, &dir.path().join("media.db2"), &entries)
                .unwrap();

        for name in names {
            assert!(media.join(name).is_file(), "{name}");
        }
        assert_eq!(copy.renames().len(), names.len());
    }

    #[test]
    fn hash_suffix_keeps_names_within_the_length_limit() {
        let long_name =
            sanitize_filename(&format!("{}.abcdefghij", "x".repeat(200)));
        let hashed = super::hash_suffix_name(&long_name, &[1; 20]);
        assert!(hashed.len() <= 120, "{hashed}");
        assert!(hashed.ends_with(".abcdefghij"));
    }

    #[test]
    fn exact_names_win_over_encoded_aliases() {
        let renames = vec![
            MediaRename {
                from: "pic%3Aa.png".to_owned(),
                to: "first.png".to_owned(),
            },
            MediaRename {
                from: "pic:a.png".to_owned(),
                to: "second.png".to_owned(),
            },
        ];
        let matcher = ReferenceMatcher::new(&renames);
        assert_eq!(
            matcher.rewrite("<img src=pic%3Aa.png>").as_ref(),
            "<img src=first.png>"
        );
        assert_eq!(
            matcher.rewrite("<img src=pic:a.png>").as_ref(),
            "<img src=second.png>"
        );
    }

    #[test]
    fn encoded_aliases_use_raw_destinations() {
        let matcher = ReferenceMatcher::new(&[MediaRename {
            from: "My Photo.png".to_owned(),
            to: "my-photo.png".to_owned(),
        }]);
        assert_eq!(
            matcher.rewrite("<img src=My%20Photo.png>").as_ref(),
            "<img src=my-photo.png>"
        );
    }

    #[test]
    fn case_aliases_leave_the_stored_name_untouched() {
        let matcher = ReferenceMatcher::new(&[
            MediaRename {
                from: "yo soy bajo..mp3".to_owned(),
                to: "Yo soy bajo..mp3".to_owned(),
            },
            MediaRename {
                from: "él tiene un monopatín..mp3".to_owned(),
                to: "Él tiene un monopatín..mp3".to_owned(),
            },
        ]);
        let text =
            "<img src=\"Yo soy bajo..mp3\"> [sound:Él tiene un monopatín..mp3]";
        let rewritten = matcher.rewrite(text);
        assert!(matches!(&rewritten, Cow::Borrowed(_)));
        assert_eq!(rewritten, text);
    }

    #[test]
    fn ambiguous_case_variants_are_not_rewritten() {
        let matcher = ReferenceMatcher::new(&[
            MediaRename {
                from: "Pic.png".to_owned(),
                to: "first.png".to_owned(),
            },
            MediaRename {
                from: "pic.png".to_owned(),
                to: "second.png".to_owned(),
            },
        ]);
        assert_eq!(
            matcher.rewrite("<img src=PIC.PNG>").as_ref(),
            "<img src=PIC.PNG>"
        );
    }

    #[test]
    fn case_variant_references_resolve() {
        let matcher = ReferenceMatcher::new(&[MediaRename {
            from: "Pic.png".to_owned(),
            to: "pic-hash.png".to_owned(),
        }]);
        assert_eq!(
            matcher.rewrite("<img src=PIC.PNG>").as_ref(),
            "<img src=pic-hash.png>"
        );
    }

    #[test]
    fn hash_collision_falls_back_to_numbered_name() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("media");
        fs::create_dir_all(&media).unwrap();
        let incoming = b"new";
        let hashed = super::hash_suffix_name("pic.png", &sha1_bytes(incoming));
        fs::write(media.join("pic.png"), b"old").unwrap();
        fs::write(media.join(&hashed), b"other").unwrap();
        let renamed = copy_media_with_db(
            &media,
            &dir.path().join("media.db2"),
            &[MediaEntry::new("pic.png".to_owned(), incoming.to_vec())],
        )
        .unwrap();
        let copied = renamed;
        let renamed = copied.renames();
        let final_name = &renamed[0].to;
        assert_ne!(final_name, &hashed);
        assert_eq!(fs::read(media.join(final_name)).unwrap(), incoming);
    }

    #[test]
    fn numbered_suffix_reserves_extension_and_budget() {
        let mut base = "x".repeat(118);
        for suffix in 1..=9 {
            let name = super::numbered_name(&base, suffix);
            assert!(name.len() <= 120, "{name}");
            assert!(name.ends_with(&format!("_{suffix}")));
            base = name;
        }
    }

    #[test]
    fn matcher_only_rewrites_media_references() {
        let renames = vec![
            MediaRename {
                from: "pic:a.png".to_owned(),
                to: "pic_a.png".to_owned(),
            },
            MediaRename {
                from: "pic:a.png.bak".to_owned(),
                to: "backup.png".to_owned(),
            },
        ];
        let matcher = ReferenceMatcher::new(&renames);
        let text =
            "pic:a.png plain <img src=\"pic:a.png.bak\"> [sound:pic%3Aa.png]";
        assert_eq!(
            matcher.rewrite(text).as_ref(),
            "pic:a.png plain <img src=\"backup.png\"> [sound:pic_a.png]"
        );
        assert!(matches!(matcher.rewrite("plain text"), Cow::Borrowed(_)));
    }

    #[test]
    fn hash_suffix_name_writes_lowercase_hex() {
        assert_eq!(
            super::hash_suffix_name("pic.png", &[0xab; 20]),
            format!("pic-{}.png", "ab".repeat(20))
        );
    }

    #[test]
    fn sha1_matches_anki() {
        assert_eq!(
            super::sha1_hex(b"hello"),
            "aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d"
        );
        assert_eq!(sha1_bytes(b"hello").len(), 20);
    }

    #[test]
    fn removes_only_the_media_nothing_else_names() {
        let directory = TempDir::new().unwrap();
        let collection = directory.path().join("collection.anki2");
        let media = directory.path().join("collection.media");
        fs::create_dir_all(&media).unwrap();
        for name in ["solo.png", "shared.png", "kept.png", "orphan.png"] {
            fs::write(media.join(name), b"bytes").unwrap();
        }
        let mut store = Collection::create(&collection).unwrap();
        let deleted_fields = vec![
            String::from("<img src=\"solo.png\"><img src=\"shared.png\">"),
            String::from("back"),
        ];
        let deleted_card = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: deleted_fields.clone(),
                tags: Vec::new(),
            })
            .unwrap()[0];
        let deleted_note = store.card(deleted_card).unwrap().unwrap().note_id;
        store.remove_note(deleted_note).unwrap();
        store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec![
                    String::from(
                        "<img src=\"shared.png\"><img src=\"kept.png\">",
                    ),
                    String::from("back"),
                ],
                tags: Vec::new(),
            })
            .unwrap();
        drop(store);

        let removed =
            remove_unused_media(&collection, &media, &deleted_fields).unwrap();

        assert_eq!(
            removed,
            [PrunedMedia {
                original: media.join("solo.png"),
                trashed: trash_dir(&media).join("solo.png"),
            }]
        );
        assert!(!media.join("solo.png").exists());
        assert!(trash_dir(&media).join("solo.png").exists());
        for name in ["shared.png", "kept.png", "orphan.png"] {
            assert!(media.join(name).exists(), "{name}");
        }
    }

    #[test]
    fn a_pruned_file_can_be_put_back() {
        let directory = TempDir::new().unwrap();
        let collection = directory.path().join("collection.anki2");
        let media = directory.path().join("collection.media");
        fs::create_dir_all(&media).unwrap();
        fs::write(media.join("solo.png"), b"bytes").unwrap();
        let mut store = Collection::create(&collection).unwrap();
        let fields =
            vec![String::from("<img src=\"solo.png\">"), String::from("back")];
        let card = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: fields.clone(),
                tags: Vec::new(),
            })
            .unwrap()[0];
        let note = store.card(card).unwrap().unwrap().note_id;
        store.remove_note(note).unwrap();
        drop(store);

        let pruned = remove_unused_media(&collection, &media, &fields).unwrap();
        restore_media(&pruned).unwrap();

        assert_eq!(fs::read(media.join("solo.png")).unwrap(), b"bytes");
        assert!(!trash_dir(&media).join("solo.png").exists());
    }

    #[test]
    fn keeps_a_file_a_note_type_still_uses() {
        let directory = TempDir::new().unwrap();
        let collection = directory.path().join("collection.anki2");
        let media = directory.path().join("collection.media");
        fs::create_dir_all(&media).unwrap();
        fs::write(media.join("background.png"), b"bytes").unwrap();
        let mut store = Collection::create(&collection).unwrap();
        let mut model = store
            .models()
            .unwrap()
            .into_iter()
            .find(|model| model.id == ranki_model::DEFAULT_MODEL_ID)
            .unwrap();
        model.css = String::from("#card { background: url(background.png); }");
        store.update_model(&model).unwrap();
        let fields = vec![
            String::from("<img src=\"background.png\">"),
            String::from("back"),
        ];
        store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: fields.clone(),
                tags: Vec::new(),
            })
            .unwrap();
        drop(store);

        let removed =
            remove_unused_media(&collection, &media, &fields).unwrap();

        assert!(removed.is_empty(), "{removed:?}");
        assert!(media.join("background.png").exists());
    }
}
