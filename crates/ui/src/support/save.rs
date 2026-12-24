use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ranki_format::backup::data_dir;
use rune::FileHandle;

const STAGED_PREFIX: &str = ".ranki-save-";
static STAGED_COUNT: AtomicU64 = AtomicU64::new(0);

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

fn staging(collection: &Path) -> PathBuf {
    let count = STAGED_COUNT.fetch_add(1, Ordering::Relaxed);
    data_dir(collection).join(format!("{STAGED_PREFIX}{count}.colpkg"))
}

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
