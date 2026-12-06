//! Writing a package to the file the user picked.
//!
//! A desktop save dialog hands back a path, so the package is written there.
//! Android hands back a `content://` document with no path, so the package is
//! built beside the collection and streamed into the document.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ranki_format::backup::data_dir;
use rune::FileHandle;

/// What a document's package is called before it is streamed into it. Each
/// job takes its own number, so two exports at once cannot read or delete
/// each other's copy.
const STAGED_PREFIX: &str = ".ranki-save-";
static STAGED_COUNT: AtomicU64 = AtomicU64::new(0);

/// Writes a package to `file`, building it at a path with `export`.
///
/// # Errors
/// Returns the export failure, or the failure to fill the document.
pub fn write_package(
    file: &FileHandle,
    collection: &Path,
    export: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    if let Some(path) = file.path() {
        return export(path);
    }
    let staged = staging(collection);
    let copied = export(&staged).and_then(|()| fill(&staged, file));
    let _ = fs::remove_file(&staged);
    copied
}

/// The path this job builds its package at.
fn staging(collection: &Path) -> PathBuf {
    let count = STAGED_COUNT.fetch_add(1, Ordering::Relaxed);
    data_dir(collection).join(format!("{STAGED_PREFIX}{count}.colpkg"))
}

/// What a toast calls the chosen file. A toast does not wrap a long path, so
/// a document without one is named by its file name.
pub fn describe(file: &FileHandle) -> String {
    file.path().map_or_else(
        || file.name().to_owned(),
        |path| path.display().to_string(),
    )
}

fn fill(staged: &Path, file: &FileHandle) -> Result<(), String> {
    let cannot =
        |error: io::Error| format!("cannot write {}: {error}", file.name());
    let mut source = File::open(staged).map_err(|error| {
        format!("cannot read {}: {error}", staged.display())
    })?;
    let mut sink = file.writer().map_err(cannot)?;
    io::copy(&mut source, &mut sink).map_err(cannot)?;
    sink.flush().map_err(cannot)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use ranki_model::{DataPaths, NewNote, Store};
    use rune::FileHandle;

    use super::{STAGED_PREFIX, describe, staging, write_package};

    /// Every package left staged in `root`.
    fn staged(root: &Path) -> Vec<String> {
        fs::read_dir(root)
            .unwrap()
            .filter_map(|entry| {
                let name =
                    entry.ok()?.file_name().to_string_lossy().into_owned();
                name.starts_with(STAGED_PREFIX).then_some(name)
            })
            .collect()
    }

    /// A collection on disk, and the data directory that holds it.
    fn seeded() -> (tempfile::TempDir, DataPaths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = DataPaths::new(dir.path());
        let mut store =
            ranki_storage::Collection::create(&paths.collection).unwrap();
        store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        (dir, paths)
    }

    fn export(paths: &DataPaths, destination: &Path) -> Result<(), String> {
        ranki_format::export_colpkg(
            &paths.collection,
            &paths.media_dir,
            destination,
        )
        .map_err(|error| error.to_string())
    }

    #[test]
    fn a_path_handle_is_written_directly() {
        let (dir, paths) = seeded();
        let destination = dir.path().join("chosen.colpkg");

        write_package(
            &FileHandle::from_path(&destination),
            &paths.collection,
            |path| export(&paths, path),
        )
        .unwrap();

        let bytes = fs::read(&destination).unwrap();
        assert_eq!(bytes.get(..2), Some(&b"PK"[..]), "not a zip archive");
        assert_eq!(staged(dir.path()), Vec::<String>::new());
    }

    #[test]
    fn a_document_handle_receives_the_package_and_the_staged_copy_goes() {
        let (dir, paths) = seeded();
        let file = FileHandle::from_bytes("chosen.colpkg", Vec::new());

        write_package(&file, &paths.collection, |path| export(&paths, path))
            .unwrap();

        let bytes = file.read_bytes().unwrap();
        assert_eq!(bytes.get(..2), Some(&b"PK"[..]), "not a zip archive");
        assert_eq!(staged(dir.path()), Vec::<String>::new(), "staged copy");
        assert_eq!(describe(&file), "chosen.colpkg");
    }

    #[test]
    fn a_failed_export_leaves_no_staged_copy() {
        let (dir, paths) = seeded();
        let file = FileHandle::from_bytes("chosen.colpkg", Vec::new());

        let error = write_package(&file, &paths.collection, |_| {
            Err(String::from("cannot write the package"))
        })
        .unwrap_err();

        assert_eq!(error, "cannot write the package");
        assert_eq!(staged(dir.path()), Vec::<String>::new(), "staged copy");
        assert_eq!(file.read_bytes().unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn two_jobs_stage_their_packages_apart() {
        let (_dir, paths) = seeded();

        let first = staging(&paths.collection);
        let second = staging(&paths.collection);

        assert_ne!(first, second, "two exports would share one staged file");
    }

    #[test]
    fn a_path_handle_is_described_by_its_path() {
        let path = Path::new("/fixtures/ranki/collection.colpkg");

        assert_eq!(
            describe(&FileHandle::from_path(path)),
            "/fixtures/ranki/collection.colpkg"
        );
    }
}
