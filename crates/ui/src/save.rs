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
