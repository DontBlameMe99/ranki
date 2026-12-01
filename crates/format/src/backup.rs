//! Automatic collection backups: the newest copy at a stable path, with the
//! copies it replaced rotated beside it.
//!
//! Every backup goes through [`crate::export_colpkg_with_options`], which
//! stages the package in a temporary file and renames it into place, so a
//! crash cannot leave a truncated copy.

use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use rusqlite::Connection;
use rusqlite::OpenFlags;

use crate::ExportOptions;
use crate::FormatError;
use crate::error::db_error;
use crate::error::io_error;
use crate::export_colpkg_with_options;

/// The newest backup, written before the collection is used for writing.
pub const LATEST_BACKUP: &str = "ranki_latest.colpkg";
/// Prefix of the copies a backup rotates aside.
pub const ROTATED_BACKUP_PREFIX: &str = "ranki_backup_";
/// The `col.mod` value the newest backup covers, so an unchanged collection
/// is not exported again.
const STAMP_FILE: &str = "ranki-backup.stamp";
/// Where the export fills the package before it replaces the newest copy.
const STAGING_FILE: &str = "ranki-backup-staging.colpkg";

/// What a backup run did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackupRun {
    /// There is no collection to copy, or it has not changed since the newest
    /// backup.
    Skipped,
    /// A new backup is at this path.
    Written(PathBuf),
}

/// The directory a collection and its backups share.
#[must_use]
pub fn data_dir(collection: &Path) -> &Path {
    match collection.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

/// The path of the newest backup in `data_dir`.
#[must_use]
pub fn latest_backup(data_dir: &Path) -> PathBuf {
    data_dir.join(LATEST_BACKUP)
}

/// Writes a backup of `collection` into `data_dir` unless the newest one
/// already covers every change.
///
/// Media is left out, so a backup costs one copy of the collection database.
/// The previous newest copy is rotated to `ranki_backup_<timestamp>.colpkg`,
/// and only the newest `keep` rotated copies are retained.
///
/// # Errors
/// Returns an error when the collection cannot be read or the package cannot
/// be written or rotated.
#[expect(
    clippy::too_many_arguments,
    reason = "collection, media, data directory, and retention are separate inputs"
)]
pub fn backup(
    collection: &Path,
    media_dir: &Path,
    data_dir: &Path,
    keep: u32,
) -> Result<BackupRun, FormatError> {
    if !collection.is_file() {
        return Ok(BackupRun::Skipped);
    }
    let latest = latest_backup(data_dir);
    let stamp = collection_stamp(collection).ok();
    if latest.is_file()
        && stamp.is_some_and(|value| read_stamp(data_dir) == Some(value))
    {
        return Ok(BackupRun::Skipped);
    }
    fs::create_dir_all(data_dir)
        .map_err(io_error(format!("cannot create {}", data_dir.display())))?;
    let staging = data_dir.join(STAGING_FILE);
    let options = ExportOptions {
        with_media: false,
        ..ExportOptions::default()
    };
    export_colpkg_with_options(collection, media_dir, &staging, options)?;
    rotate(&latest, data_dir)?;
    fs::rename(&staging, &latest)
        .map_err(io_error(format!("cannot replace {}", latest.display())))?;
    prune(data_dir, keep)?;
    if let Some(covered) = stamp {
        write_stamp(data_dir, covered);
    }
    Ok(BackupRun::Written(latest))
}

/// Reads a collection's `col.mod` stamp without opening the collection.
fn collection_stamp(collection: &Path) -> Result<i64, FormatError> {
    let connection = Connection::open_with_flags(
        collection,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(db_error(format!(
        "cannot read collection {}",
        collection.display()
    )))?;
    connection
        .query_row("SELECT mod FROM col WHERE id = 1", [], |row| row.get(0))
        .map_err(db_error(format!(
            "cannot read the stamp of {}",
            collection.display()
        )))
}

fn read_stamp(data_dir: &Path) -> Option<i64> {
    fs::read_to_string(data_dir.join(STAMP_FILE))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Records the covered stamp. A failed write only costs one backup next
/// launch, so it is not reported.
fn write_stamp(data_dir: &Path, stamp: i64) {
    let _ = fs::write(data_dir.join(STAMP_FILE), stamp.to_string());
}

/// Moves the newest copy aside under a timestamp. The copy it is about to
/// replace survives a failed export this way.
fn rotate(
    latest: &Path,
    data_dir: &Path,
) -> Result<Option<PathBuf>, FormatError> {
    if !latest.is_file() {
        return Ok(None);
    }
    let rotated = free_rotation_path(data_dir);
    fs::rename(latest, &rotated)
        .map_err(io_error(format!("cannot rotate {}", latest.display())))?;
    Ok(Some(rotated))
}

/// A name that sorts after every rotated copy on disk.
///
/// Retention orders copies by name, and a rename keeps the older copy's
/// modification time, so the name is the only record of the rotation order.
fn free_rotation_path(data_dir: &Path) -> PathBuf {
    let mut seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let highest = rotated_copies(data_dir)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|name| rotation_seconds(&name))
        .max();
    if let Some(newest) = highest {
        seconds = seconds.max(newest.saturating_add(1));
    }
    loop {
        let candidate =
            data_dir.join(format!("{ROTATED_BACKUP_PREFIX}{seconds}.colpkg"));
        if !candidate.exists() {
            return candidate;
        }
        seconds = seconds.saturating_add(1);
    }
}

/// The timestamp a rotated copy's name carries.
fn rotation_seconds(name: &str) -> Option<u64> {
    name.strip_prefix(ROTATED_BACKUP_PREFIX)?
        .strip_suffix(".colpkg")?
        .parse()
        .ok()
}

/// Keeps the newest `retain` rotated copies and removes the rest.
fn prune(data_dir: &Path, retain: u32) -> Result<(), FormatError> {
    let mut rotated = rotated_copies(data_dir)?;
    rotated.sort();
    let keep = usize::try_from(retain).unwrap_or(usize::MAX);
    let excess = rotated.len().saturating_sub(keep);
    for name in rotated.into_iter().take(excess) {
        let path = data_dir.join(&name);
        fs::remove_file(&path).map_err(io_error(format!(
            "cannot remove the old backup {}",
            path.display()
        )))?;
    }
    Ok(())
}

/// Every rotated copy in `data_dir`, oldest name first once sorted.
fn rotated_copies(data_dir: &Path) -> Result<Vec<String>, FormatError> {
    let entries = fs::read_dir(data_dir)
        .map_err(io_error(format!("cannot list {}", data_dir.display())))?;
    let mut copies = Vec::new();
    for next in entries {
        let entry = next
            .map_err(io_error(format!("cannot list {}", data_dir.display())))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(ROTATED_BACKUP_PREFIX)
            || !name.ends_with(".colpkg")
        {
            continue;
        }
        copies.push(name);
    }
    Ok(copies)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::path::PathBuf;

    use ranki_model::NewNote;
    use ranki_model::Store as _;

    use super::{
        BackupRun, LATEST_BACKUP, ROTATED_BACKUP_PREFIX, STAGING_FILE,
        STAMP_FILE, backup, latest_backup, rotated_copies,
    };
    use crate::schema::open_or_create;

    /// A collection with one note, and the data directory that holds it.
    fn seeded() -> tempfile::TempDir {
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("collection.anki2");
        open_or_create(&path, None).expect("create collection");
        add_note(&path, "first");
        directory
    }

    fn add_note(collection: &Path, front: &str) {
        let mut store = ranki_storage::Collection::open(collection)
            .expect("open collection");
        store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec![front.to_owned(), String::from("back")],
                tags: Vec::new(),
            })
            .expect("add note");
    }

    fn media_dir(root: &Path) -> PathBuf {
        root.join("collection.media")
    }

    fn rotated_names(root: &Path) -> Vec<String> {
        let mut names = rotated_copies(root).expect("rotated copies");
        names.sort();
        names
    }

    /// The rotation a backup just added, if it added one.
    fn new_rotation(root: &Path, seen: &[String]) -> Option<String> {
        rotated_names(root)
            .into_iter()
            .find(|name| !seen.contains(name))
    }

    #[test]
    fn a_backup_writes_the_newest_copy_at_the_stable_path() {
        let directory = seeded();
        let root = directory.path();
        let collection = root.join("collection.anki2");

        let run =
            backup(&collection, &media_dir(root), root, 5).expect("backup");

        assert_eq!(run, BackupRun::Written(latest_backup(root)));
        assert!(latest_backup(root).is_file());
        assert_eq!(latest_backup(root), root.join(LATEST_BACKUP));
        assert_eq!(rotated_names(root), Vec::<String>::new());
    }

    #[test]
    fn an_unchanged_collection_is_not_copied_again() {
        let directory = seeded();
        let root = directory.path();
        let collection = root.join("collection.anki2");
        backup(&collection, &media_dir(root), root, 5).expect("first backup");
        let first = fs::metadata(latest_backup(root))
            .expect("first backup")
            .modified()
            .expect("mtime");

        let run =
            backup(&collection, &media_dir(root), root, 5).expect("second");

        assert_eq!(run, BackupRun::Skipped);
        assert!(read_stamp(root).is_some());
        assert_eq!(
            fs::metadata(latest_backup(root))
                .expect("second backup")
                .modified()
                .expect("mtime"),
            first
        );
        assert_eq!(rotated_names(root), Vec::<String>::new());
    }

    #[test]
    fn a_changed_collection_replaces_the_newest_copy_and_rotates_the_old_one() {
        let directory = seeded();
        let root = directory.path();
        let collection = root.join("collection.anki2");
        backup(&collection, &media_dir(root), root, 5).expect("first backup");
        add_note(&collection, "second");

        let run =
            backup(&collection, &media_dir(root), root, 5).expect("second");

        assert_eq!(run, BackupRun::Written(latest_backup(root)));
        let rotated = rotated_names(root);
        assert_eq!(rotated.len(), 1, "{rotated:?}");
        assert!(
            rotated
                .first()
                .is_some_and(|name| name.starts_with(ROTATED_BACKUP_PREFIX)),
            "{rotated:?}"
        );
    }

    #[test]
    fn only_the_newest_rotated_copies_are_kept() {
        let directory = seeded();
        let root = directory.path();
        let collection = root.join("collection.anki2");
        let mut rotated = Vec::new();
        for index in 0..5 {
            backup(&collection, &media_dir(root), root, 2).expect("backup");
            add_note(&collection, &format!("note {index}"));
            rotated.extend(new_rotation(root, &rotated));
        }

        let mut kept: Vec<String> =
            rotated.iter().rev().take(2).cloned().collect();
        kept.sort();
        assert_eq!(rotated_names(root), kept, "the oldest copies go first");
    }

    #[test]
    fn no_rotated_copies_are_kept_at_zero() {
        let directory = seeded();
        let root = directory.path();
        let collection = root.join("collection.anki2");
        backup(&collection, &media_dir(root), root, 0).expect("first");
        add_note(&collection, "second");

        backup(&collection, &media_dir(root), root, 0).expect("second");

        assert_eq!(rotated_names(root), Vec::<String>::new());
        assert!(latest_backup(root).is_file());
    }

    #[test]
    fn the_newest_copy_replaces_a_truncated_one_through_a_staging_file() {
        let directory = seeded();
        let root = directory.path();
        let collection = root.join("collection.anki2");
        fs::write(latest_backup(root), b"half a package")
            .expect("truncated copy");

        let run =
            backup(&collection, &media_dir(root), root, 5).expect("backup");

        assert_eq!(run, BackupRun::Written(latest_backup(root)));
        assert!(
            !root.join(STAGING_FILE).exists(),
            "staging file left behind"
        );
        let kind = crate::detect_package_kind(&latest_backup(root))
            .expect("read the new copy");
        assert_eq!(kind, crate::PackageKind::Colpkg);
        assert_eq!(rotated_names(root).len(), 1);
    }

    #[test]
    fn a_missing_collection_is_not_backed_up() {
        let directory = tempfile::tempdir().expect("temp dir");
        let root = directory.path();
        let collection = root.join("collection.anki2");

        let run =
            backup(&collection, &media_dir(root), root, 5).expect("backup");

        assert_eq!(run, BackupRun::Skipped);
        assert!(!latest_backup(root).exists());
    }

    /// The stamp file records what the newest copy covers.
    fn read_stamp(root: &Path) -> Option<i64> {
        fs::read_to_string(root.join(STAMP_FILE))
            .ok()?
            .trim()
            .parse()
            .ok()
    }
}
