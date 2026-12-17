use std::fs;
use std::path::Path;
use std::path::PathBuf;

use crate::CollectionFiles;
use crate::ExportOptions;
use crate::FormatError;
use crate::error::db_error;
use crate::error::io_error;
use crate::schema;

pub const LATEST_BACKUP: &str = "ranki_latest.colpkg";
pub const ROTATED_BACKUP_PREFIX: &str = "ranki_backup_";
const STAMP_FILE: &str = "ranki-backup.stamp";
const STAGING_FILE: &str = "ranki-backup-staging.colpkg";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackupRun {
    Skipped,
    Written(PathBuf),
}

#[must_use]
pub fn data_dir(collection: &Path) -> &Path {
    match collection.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

#[must_use]
pub fn latest_backup(data_dir: &Path) -> PathBuf {
    data_dir.join(LATEST_BACKUP)
}

pub struct BackupStore<'a> {
    data_dir: &'a Path,
    keep: u32,
    include_media: bool,
}

impl<'a> BackupStore<'a> {
    #[must_use]
    pub const fn new(
        data_dir: &'a Path,
        keep: u32,
        include_media: bool,
    ) -> Self {
        Self {
            data_dir,
            keep,
            include_media,
        }
    }

    pub fn run(
        &self,
        source: &CollectionFiles<'_>,
    ) -> Result<BackupRun, FormatError> {
        let collection = source.collection();
        if !collection.is_file() {
            return Ok(BackupRun::Skipped);
        }
        let latest = latest_backup(self.data_dir);
        let stamp = collection_stamp(collection)
            .ok()
            .map(|value| (value, self.include_media));
        if latest.is_file()
            && stamp
                .is_some_and(|value| read_stamp(self.data_dir) == Some(value))
        {
            return Ok(BackupRun::Skipped);
        }
        fs::create_dir_all(self.data_dir).map_err(io_error(format!(
            "cannot create {}",
            self.data_dir.display()
        )))?;
        let staging = self.data_dir.join(STAGING_FILE);
        let options = ExportOptions {
            with_media: self.include_media,
            ..ExportOptions::default()
        };
        options.export_colpkg(source, &staging)?;
        rotate(&latest, self.data_dir)?;
        fs::rename(&staging, &latest).map_err(io_error(format!(
            "cannot replace {}",
            latest.display()
        )))?;
        prune(self.data_dir, self.keep)?;
        if let Some((covered, with_media)) = stamp {
            write_stamp(self.data_dir, covered, with_media);
        }
        Ok(BackupRun::Written(latest))
    }
}

fn collection_stamp(collection: &Path) -> Result<i64, FormatError> {
    let connection = schema::open_collection_read_only(collection)?;
    connection
        .query_row("SELECT mod FROM col WHERE id = 1", [], |row| row.get(0))
        .map_err(db_error(format!(
            "cannot read the stamp of {}",
            collection.display()
        )))
}

fn read_stamp(data_dir: &Path) -> Option<(i64, bool)> {
    let text = fs::read_to_string(data_dir.join(STAMP_FILE)).ok()?;
    let trimmed = text.trim();
    let (stamp, include_media) = match trimmed.split_once(':') {
        Some((stamp, flag)) => (stamp, flag == "true"),
        None => (trimmed, false),
    };
    Some((stamp.parse().ok()?, include_media))
}

fn write_stamp(data_dir: &Path, stamp: i64, include_media: bool) {
    let _ = fs::write(
        data_dir.join(STAMP_FILE),
        format!("{stamp}:{include_media}"),
    );
}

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

/// Retention orders by name and rename keeps mtime, so the name must sort after every older copy.
fn free_rotation_path(data_dir: &Path) -> PathBuf {
    let mut seconds =
        ranki_model::unix_duration().unwrap_or_default().as_secs();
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

fn rotation_seconds(name: &str) -> Option<u64> {
    name.strip_prefix(ROTATED_BACKUP_PREFIX)?
        .strip_suffix(".colpkg")?
        .parse()
        .ok()
}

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
        BackupRun, BackupStore, STAGING_FILE, latest_backup, rotated_copies,
    };
    use crate::schema::open_or_create;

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

    #[test]
    fn the_newest_copy_replaces_a_truncated_one_through_a_staging_file() {
        let directory = seeded();
        let root = directory.path();
        let collection = root.join("collection.anki2");
        fs::write(latest_backup(root), b"half a package")
            .expect("truncated copy");

        let media_dir = media_dir(root);
        let source = crate::CollectionFiles::new(&collection, &media_dir);
        let run = BackupStore::new(root, 5, false)
            .run(&source)
            .expect("backup");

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
    fn include_media_controls_package_media_and_changing_it_rewrites() {
        let directory = seeded();
        let root = directory.path();
        let collection = root.join("collection.anki2");
        let media = media_dir(root);
        fs::create_dir_all(&media).expect("create media dir");
        fs::write(media.join("pic.png"), b"image").expect("media file");

        let source = crate::CollectionFiles::new(&collection, &media);
        let run = BackupStore::new(root, 5, false)
            .run(&source)
            .expect("backup");
        assert_eq!(run, BackupRun::Written(latest_backup(root)));
        let plain = root.join("plain");
        crate::import_colpkg(&latest_backup(root), &plain)
            .expect("extract plain backup");
        assert!(!plain.join("media").join("pic.png").exists());

        let run = BackupStore::new(root, 5, false)
            .run(&source)
            .expect("backup");
        assert_eq!(run, BackupRun::Skipped);

        let run = BackupStore::new(root, 5, true)
            .run(&source)
            .expect("backup");
        assert_eq!(run, BackupRun::Written(latest_backup(root)));
        let with_media = root.join("with-media");
        crate::import_colpkg(&latest_backup(root), &with_media)
            .expect("extract media backup");
        assert_eq!(
            fs::read(with_media.join("media").join("pic.png")).expect("media"),
            b"image"
        );

        let run = BackupStore::new(root, 5, true)
            .run(&source)
            .expect("backup");
        assert_eq!(run, BackupRun::Skipped);
        assert_eq!(rotated_names(root).len(), 1);
    }
}
