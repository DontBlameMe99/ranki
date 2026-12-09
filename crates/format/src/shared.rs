//! Linked packages: the shared decks an import came from.
//!
//! An `.apkg` import records the package it read, so a newer copy of that file
//! applies itself the next time Ranki runs. Ranki never fetches a deck; the file
//! the user downloaded is the source. Applying an update merges the package the
//! same way an import does, with two differences: note text follows
//! [`UpdateCondition::IfNewer`] and existing cards keep the local review state.

use std::fs;
use std::io::ErrorKind;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use serde::Deserialize;
use serde::Serialize;
use tempfile::Builder;

use crate::FormatError;
use crate::ImportOptions;
use crate::ImportReport;
use crate::UpdateCondition;
use crate::error::io_error;
use crate::error::json_error;
use crate::import_apkg_with_options;
use crate::package::PackageKind;
use crate::package::detect_package_kind;

/// File next to the collection that lists the packages an import read.
pub const LINKS_FILE: &str = "ranki-shared.json";

/// The file state an import read, taken from the file it was about to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackageState {
    pub size: u64,
    pub modified_ms: i64,
}

/// Reads a package's file state, or `None` when it cannot be inspected.
#[must_use]
pub fn package_state(package: &Path) -> Option<PackageState> {
    let metadata = fs::metadata(package).ok()?;
    Some(PackageState {
        size: metadata.len(),
        modified_ms: modified_ms(&metadata),
    })
}

/// One package an import read, and the file state it applied.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedSource {
    pub path: PathBuf,
    pub size: u64,
    pub modified_ms: i64,
}

impl LinkedSource {
    const fn at(path: PathBuf, state: PackageState) -> Self {
        Self {
            path,
            size: state.size,
            modified_ms: state.modified_ms,
        }
    }
}

/// The packages one collection links, in the order they were imported.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedSources {
    pub sources: Vec<LinkedSource>,
}

/// A package whose newer copy was merged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatedSource {
    pub path: PathBuf,
    pub report: ImportReport,
}

/// A linked package that was left alone, with the reason why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedSource {
    pub path: PathBuf,
    pub reason: String,
}

/// What one pass over the linked packages did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateSummary {
    pub updated: Vec<UpdatedSource>,
    pub skipped: Vec<SkippedSource>,
    /// Linked packages whose file no longer exists.
    pub dropped: usize,
}

impl UpdateSummary {
    /// Notes merged from newer package copies.
    #[must_use]
    pub fn notes(&self) -> usize {
        self.updated.iter().map(|source| source.report.notes).sum()
    }

    /// One sentence the window shows after an update lands, or `None` when
    /// nothing applied.
    #[must_use]
    pub fn message(&self) -> Option<String> {
        let first = self.updated.first()?;
        if self.updated.len() > 1 {
            return Some(format!(
                "Updated {} linked packages.",
                self.updated.len()
            ));
        }
        let name = first.path.file_name().map_or_else(
            || first.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let notes = self.notes();
        Some(if notes == 0 {
            format!("Updated the deck from {name}.")
        } else if notes == 1 {
            format!("Updated 1 note from {name}.")
        } else {
            format!("Updated {notes} notes from {name}.")
        })
    }
}

/// Where one collection's links live.
#[must_use]
pub fn links_path(collection: &Path) -> PathBuf {
    collection.with_file_name(LINKS_FILE)
}

/// Reads the linked packages, returning none when nothing was imported.
///
/// # Errors
/// Returns an error when the file exists but cannot be read as link state.
pub fn load_links(collection: &Path) -> Result<Vec<LinkedSource>, FormatError> {
    let path = links_path(collection);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(Vec::new());
        }
        Err(error) => {
            return Err(io_error(format!("cannot read {}", path.display()))(
                error,
            ));
        }
    };
    let links: LinkedSources = serde_json::from_str(&text)
        .map_err(json_error(format!("cannot parse {}", path.display())))?;
    Ok(links.sources)
}

/// Records the package an import read, replacing any earlier entry for it.
///
/// `state` is the file state the import read, so the link never describes a
/// newer file than the collection holds.
///
/// # Errors
/// Returns an error when the links cannot be read or written.
pub fn record_link(
    collection: &Path,
    package: &Path,
    state: PackageState,
) -> Result<(), FormatError> {
    let source = LinkedSource::at(absolute(package), state);
    let mut sources = load_links(collection)?;
    let position = sources
        .iter()
        .position(|existing| existing.path == source.path);
    match position.and_then(|index| sources.get_mut(index)) {
        Some(existing) => *existing = source,
        None => sources.push(source),
    }
    save_links(collection, &sources)
}

/// Forgets every linked package, so no import updates itself again.
///
/// # Errors
/// Returns an error when the link file exists and cannot be removed.
pub fn forget_links(collection: &Path) -> Result<(), FormatError> {
    save_links(collection, &[])
}

/// Whether the package behind a link changed since the import that recorded it.
#[must_use]
pub fn is_pending(source: &LinkedSource) -> bool {
    // A missing file is not pending; the next pass drops the link.
    fs::metadata(&source.path).is_ok_and(|metadata| {
        metadata.len() != source.size
            || modified_ms(&metadata) != source.modified_ms
    })
}

/// Merges the newer copies of every linked package.
///
/// Each package applies once per file state, so a link costs one `stat` per
/// run. A package whose merge failed keeps its previous state, so the next run
/// retries it.
///
/// # Errors
/// Returns an error when the links cannot be read or written.
pub fn update_linked(
    collection: &Path,
    media_dir: &Path,
) -> Result<UpdateSummary, FormatError> {
    let mut summary = UpdateSummary::default();
    let sources = load_links(collection)?;
    if sources.is_empty() {
        return Ok(summary);
    }
    let mut applied: Vec<LinkedSource> = Vec::new();
    let mut dropped: Vec<PathBuf> = Vec::new();
    for source in sources {
        let metadata = match fs::metadata(&source.path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                summary.dropped = summary.dropped.saturating_add(1);
                dropped.push(source.path);
                continue;
            }
            Err(error) => {
                // The file is still there as far as the link knows: a
                // permission or device error must not unlink it.
                summary.skipped.push(SkippedSource {
                    path: source.path,
                    reason: format!("cannot read it: {error}"),
                });
                continue;
            }
        };
        let state = PackageState {
            size: metadata.len(),
            modified_ms: modified_ms(&metadata),
        };
        if state.size == source.size && state.modified_ms == source.modified_ms
        {
            continue;
        }
        match apply(&source.path, collection, media_dir) {
            Ok(Some(report)) => {
                summary.updated.push(UpdatedSource {
                    path: source.path.clone(),
                    report,
                });
                applied.push(LinkedSource::at(source.path, state));
            }
            // A whole-collection backup is a decision, not a failure: note the
            // state so it is not reported on every run.
            Ok(None) => {
                summary.skipped.push(SkippedSource {
                    path: source.path.clone(),
                    reason: String::from("it replaces a whole collection"),
                });
                applied.push(LinkedSource::at(source.path, state));
            }
            Err(error) => summary.skipped.push(SkippedSource {
                path: source.path.clone(),
                reason: error.to_string(),
            }),
        }
    }
    if !applied.is_empty() || !dropped.is_empty() {
        apply_changes(collection, &applied, &dropped)?;
    }
    Ok(summary)
}

/// Merges one package as an update. `None` means the file is a whole-collection
/// backup, so applying it would replace the collection instead of updating it.
fn apply(
    package: &Path,
    collection: &Path,
    media_dir: &Path,
) -> Result<Option<ImportReport>, FormatError> {
    if detect_package_kind(package)? == PackageKind::Colpkg {
        return Ok(None);
    }
    import_apkg_with_options(
        package,
        collection,
        media_dir,
        ImportOptions {
            update_notes: UpdateCondition::IfNewer,
            update_notetypes: UpdateCondition::IfNewer,
            merge_notetypes: false,
            // An update brings note text, not the author's review history or
            // deck options, and never touches a card the user has studied.
            with_scheduling: false,
            with_deck_configs: false,
            with_media: true,
        },
    )
    .map(Some)
}

/// Writes the outcomes onto the links as they are now.
///
/// The write reloads the registry first, so a link another process recorded or
/// forgot while the packages merged survives.
fn apply_changes(
    collection: &Path,
    applied: &[LinkedSource],
    dropped: &[PathBuf],
) -> Result<(), FormatError> {
    let mut sources = load_links(collection)?;
    sources.retain(|source| !dropped.contains(&source.path));
    for source in applied {
        match sources.iter_mut().find(|known| known.path == source.path) {
            Some(known) => *known = source.clone(),
            None => sources.push(source.clone()),
        }
    }
    save_links(collection, &sources)
}

fn save_links(
    collection: &Path,
    sources: &[LinkedSource],
) -> Result<(), FormatError> {
    let path = links_path(collection);
    if sources.is_empty() {
        // Nothing links anymore, so no file records it.
        return match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(io_error(format!(
                "cannot remove {}",
                path.display()
            ))(error)),
        };
    }
    let links = LinkedSources {
        sources: sources.to_vec(),
    };
    let text = serde_json::to_vec_pretty(&links)
        .map_err(json_error("cannot encode linked packages"))?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(io_error(format!("cannot create {}", parent.display())))?;
    let mut file = Builder::new()
        .prefix(".ranki-shared-")
        .suffix(".json")
        .tempfile_in(parent)
        .map_err(io_error(format!("cannot write {}", path.display())))?;
    file.write_all(&text)
        .map_err(io_error(format!("cannot write {}", path.display())))?;
    file.as_file()
        .sync_all()
        .map_err(io_error(format!("cannot write {}", path.display())))?;
    file.persist(&path).map_err(|error| {
        io_error(format!("cannot write {}", path.display()))(error.error)
    })?;
    Ok(())
}

fn absolute(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn modified_ms(metadata: &fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}
