//! Anki package import, export, and colpkg restore.
//!
//! Imports read a staged private copy of the package, and a colpkg restore
//! publishes its sync state invalidation before the collection changes.

use ranki_format::ExportOptions;
use ranki_format::export_apkg_with_options;
use ranki_format::export_colpkg_with_options;
use ranki_format::restore_colpkg;
use serde_json::Value;
use serde_json::json;
use std::env;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;

use crate::CliError;
use crate::CliResult;
use crate::output::emit_status;
use crate::output::write_line;
use crate::store::open_or_create;

/// A private copy of the package an `import` command reads.
///
/// Classification and extraction both use the copy, so neither replacing the
/// package path nor rewriting it in place can change which archive is merged
/// or restored. The copy is independent bytes, not a link, because a link
/// shares the original contents.
pub struct ImportSnapshot {
    _directory: tempfile::TempDir,
    path: PathBuf,
}

impl ImportSnapshot {
    pub fn stage(package: &Path) -> CliResult<Self> {
        // Staging beside the package keeps the copy on the package's
        // filesystem. A read-only package directory falls back to the system
        // temporary directory.
        let beside = package
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let directory = tempfile::Builder::new()
            .prefix(".ranki-import-")
            .tempdir_in(beside)
            .or_else(|_| {
                tempfile::Builder::new().prefix(".ranki-import-").tempdir()
            })
            .map_err(|error| {
                CliError::Message(format!(
                    "import: cannot stage {}: {error}",
                    package.display()
                ))
            })?;
        let name = package
            .file_name()
            .unwrap_or_else(|| OsStr::new("package.apkg"));
        let path = directory.path().join(name);
        copy_package(package, &path)?;
        Ok(Self {
            _directory: directory,
            path,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn copy_package(package: &Path, path: &Path) -> CliResult<()> {
    fs::copy(package, path).map_err(|error| {
        CliError::Message(format!(
            "import: cannot read {}: {error}",
            package.display()
        ))
    })?;
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "CLI import takes collection, media, package, and options"
)]
pub fn import_package(
    path: &Path,
    media_dir: &Path,
    package: &Path,
    options: ranki_format::ImportOptions,
    json: bool,
) -> CliResult<()> {
    let report = ranki_format::import_apkg_with_options(
        package, path, media_dir, options,
    )?;
    emit_status(
        json,
        &json!({
            "action": "import",
            "notes": report.notes,
            "new": report.note_outcomes.new,
            "updated": report.note_outcomes.updated,
            "duplicate": report.note_outcomes.duplicate,
            "conflicting": report.note_outcomes.conflicting,
            "cards": report.cards,
            "media": report.media,
        }),
        &format!(
            "imported notes={} (new={} updated={} duplicate={} conflicting={}) cards={} media={}",
            report.notes,
            report.note_outcomes.new,
            report.note_outcomes.updated,
            report.note_outcomes.duplicate,
            report.note_outcomes.conflicting,
            report.cards,
            report.media
        ),
    )
}

pub fn has_colpkg_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("colpkg"))
}

#[expect(
    clippy::too_many_arguments,
    reason = "collection, media, sync state, package, and output mode are separate inputs"
)]
pub fn restore_package(
    path: &Path,
    media_dir: &Path,
    sync_state: &Path,
    package: &Path,
    json: bool,
) -> CliResult<()> {
    restore_package_to(
        &mut io::stdout().lock(),
        path,
        media_dir,
        sync_state,
        package,
        json,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "collection, media, sync state, package, report writer, and output mode are separate inputs"
)]
fn restore_package_to(
    output: &mut dyn Write,
    path: &Path,
    media_dir: &Path,
    sync_state: &Path,
    package: &Path,
    json: bool,
) -> CliResult<()> {
    let mut staged_sync = stage_sync_state_invalidation(sync_state)?;
    // The invalidation is durable before the collection is replaced. An
    // interruption therefore leaves a state that blocks a sync of the
    // restored collection instead of uploading it over the server copy.
    if let Some(sync_state_file) = &mut staged_sync
        && let Err(error) = commit_sync_state_invalidation(sync_state_file)
    {
        return Err(error);
    }
    let report = match restore_colpkg(package, path, media_dir) {
        Ok(report) => report,
        Err(error) => {
            if let Some(sync_state_file) = &staged_sync {
                rollback_sync_state_invalidation(sync_state_file);
            }
            return Err(error.into());
        }
    };
    let backup = report.backup.clone();
    let line = if json {
        restore_json_status(report.media, backup.as_deref()).to_string()
    } else if let Some(backup_path) = &backup {
        format!(
            "restored media={} backup={}",
            report.media,
            backup_path.display()
        )
    } else {
        format!("restored media={}", report.media)
    };
    let written = writeln!(output, "{line}");
    if let Err(error) = written {
        return Err(CliError::Message(format!(
            "restore committed; report could not be written: {error}; do not retry the restore{}",
            backup.map_or_else(String::new, |path| format!(
                ", the backup is at {}",
                path.display()
            ))
        )));
    }
    Ok(())
}

fn restore_json_status(media: usize, backup: Option<&Path>) -> Value {
    let mut status = serde_json::Map::new();
    let _ = status.insert(String::from("action"), json!("import"));
    let _ = status.insert(String::from("media"), json!(media));
    if let Some(path) = backup {
        let _ = status
            .insert(String::from("backup"), json!(path.display().to_string()));
        // A non-UTF-8 name has no faithful string form, so scripts also get
        // the exact bytes that locate the file on disk.
        #[cfg(unix)]
        if path.to_str().is_none() {
            use std::os::unix::ffi::OsStrExt;

            let _ = status.insert(
                String::from("backup_unix_bytes"),
                json!(path.as_os_str().as_bytes()),
            );
        }
    }
    Value::Object(status)
}

struct StagedSyncState {
    /// Held until the commit renames it into place. Dropping it deletes the
    /// staged file, which is what a failed stage or commit leaves behind.
    file: Option<tempfile::NamedTempFile>,
    path: PathBuf,
    original: Vec<u8>,
    permissions: Option<fs::Permissions>,
}

/// Creates the staging file beside the sync state.
///
/// The prefix is the one the leftover checks look for. The file is opened with
/// the source permissions, so the invalidation stamps are never readable by
/// anyone who could not read the original state.
#[cfg(unix)]
fn sync_state_temp(
    parent: &Path,
    permissions: Option<&fs::Permissions>,
) -> io::Result<tempfile::NamedTempFile> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".ranki-sync-").suffix(".tmp");
    if let Some(saved) = permissions {
        builder.permissions(fs::Permissions::from_mode(saved.mode() & 0o7777));
    }
    builder.tempfile_in(parent)
}

#[cfg(not(unix))]
fn sync_state_temp(
    parent: &Path,
    _permissions: Option<&fs::Permissions>,
) -> io::Result<tempfile::NamedTempFile> {
    tempfile::Builder::new()
        .prefix(".ranki-sync-")
        .suffix(".tmp")
        .tempfile_in(parent)
}

fn sync_state_preflight_error(
    path: &Path,
    error: impl fmt::Display,
) -> CliError {
    CliError::Message(format!(
        "sync state preflight failed for {}: {error}",
        path.display()
    ))
}

fn stage_sync_state_invalidation(
    path: &Path,
) -> CliResult<Option<StagedSyncState>> {
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(path)
        .map_err(|error| sync_state_preflight_error(path, error))?;
    let Ok(mut state) = serde_json::from_slice::<serde_json::Value>(&bytes)
    else {
        return Ok(None);
    };
    if let Some(object) = state.as_object_mut() {
        let _ = object.insert("last_scm".to_owned(), serde_json::json!(0));
        let _ =
            object.insert("last_local_mod".to_owned(), serde_json::json!(0));
        // A state without a remote stamp would otherwise take the
        // unstamped path, which can download over a restored collection.
        // A saved `None` is written as `null`, so both forms need the stamp.
        if object
            .get("last_mod")
            .is_none_or(serde_json::Value::is_null)
        {
            let _ = object.insert("last_mod".to_owned(), serde_json::json!(0));
        }
    }
    let permissions = fs::metadata(path)
        .map(|metadata| metadata.permissions())
        .ok();
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut file = sync_state_temp(parent, permissions.as_ref())
        .map_err(|error| sync_state_preflight_error(path, error))?;
    let encoded = serde_json::to_vec(&state)
        .map_err(|error| sync_state_preflight_error(path, error))?;
    {
        let staged = file.as_file_mut();
        staged
            .write_all(&encoded)
            .map_err(|error| sync_state_preflight_error(path, error))?;
        staged
            .flush()
            .map_err(|error| sync_state_preflight_error(path, error))?;
        staged
            .sync_all()
            .map_err(|error| sync_state_preflight_error(path, error))?;
    }
    if let Some(saved_permissions) = permissions.clone() {
        fs::set_permissions(file.path(), saved_permissions)
            .map_err(|error| sync_state_preflight_error(path, error))?;
    }
    Ok(Some(StagedSyncState {
        file: Some(file),
        path: path.to_owned(),
        original: bytes,
        permissions,
    }))
}

fn commit_sync_state_invalidation(
    staged: &mut StagedSyncState,
) -> CliResult<()> {
    // The staged file is already flushed and synced, so the rename is what
    // publishes the invalidation. A failed rename drops the staged file.
    if let Some(file) = staged.file.take()
        && let Err(error) = file.persist(&staged.path)
    {
        return Err(error.error.into());
    }
    // The rename must survive a crash, otherwise the collection can be
    // replaced while the pre-restore stamps are still what a sync reads.
    // The staged file is already flushed, so a directory that cannot be
    // synced is reported instead of blocking the restore.
    let parent = staged
        .path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if let Err(error) = sync_directory(parent) {
        eprintln!(
            "ranki: sync state directory {} could not be synced: {error}; the restore continues",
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

    // A directory needs FILE_FLAG_BACKUP_SEMANTICS to be opened as a handle;
    // its flush is what makes the rename durable.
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
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

/// Puts the sync state back when a restore failed before replacing anything.
///
/// The invalidation is published before the collection changes, so a restore
/// that fails cleanly would otherwise leave the collection with sync stamps
/// that no longer describe it.
fn rollback_sync_state_invalidation(staged: &StagedSyncState) {
    let parent = staged
        .path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let result = (|| -> io::Result<()> {
        let mut file = sync_state_temp(parent, staged.permissions.as_ref())?;
        {
            let restored = file.as_file_mut();
            restored.write_all(&staged.original)?;
            restored.flush()?;
            restored.sync_all()?;
        }
        file.persist(&staged.path).map_err(|error| error.error)?;
        Ok(())
    })();
    if result.is_err() {
        eprintln!(
            "ranki: sync state could not be restored at {}; the next sync asks you to reconcile the collection",
            staged.path.display()
        );
    }
}

type Exporter = fn(
    &Path,
    &Path,
    &Path,
    ExportOptions,
) -> Result<(), ranki_format::FormatError>;

#[expect(
    clippy::too_many_arguments,
    reason = "the export helper takes collection, media, package, options, and exporter"
)]
fn export_with_checkpoint(
    path: &Path,
    media_dir: &Path,
    package: &Path,
    options: ExportOptions,
    exporter: Exporter,
) -> CliResult<()> {
    if resolved_path(package) == resolved_path(path) {
        return Err(CliError::Message(format!(
            "export destination is the active collection: {}",
            package.display()
        )));
    }
    if fs::symlink_metadata(package).is_ok() && !options.overwrite {
        return Err(existing_export_error(package));
    }
    let collection = open_or_create(path)?;
    collection.checkpoint()?;
    collection.close()?;
    if let Err(error) = exporter(path, media_dir, package, options) {
        if !options.overwrite && fs::symlink_metadata(package).is_ok() {
            return Err(existing_export_error(package));
        }
        return Err(CliError::Message(error.to_string()));
    }
    write_line(format_args!("exported\t{}", package.display()))
}

fn existing_export_error(package: &Path) -> CliError {
    CliError::Message(format!(
        "export destination already exists: {}; pass --force to overwrite",
        package.display()
    ))
}

fn resolved_path(path: &Path) -> PathBuf {
    if let Ok(resolved) = fs::canonicalize(path) {
        return resolved;
    }
    let ancestor = path
        .ancestors()
        .find(|candidate| {
            candidate.as_os_str().is_empty()
                || fs::canonicalize(candidate).is_ok()
        })
        .unwrap_or_else(|| Path::new("."));
    let base = if ancestor.as_os_str().is_empty() {
        env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    } else {
        fs::canonicalize(ancestor).unwrap_or_else(|_| ancestor.to_path_buf())
    };
    let suffix = path.strip_prefix(ancestor).unwrap_or(path);
    let mut resolved = base;
    for component in suffix.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(part) => resolved.push(part),
            Component::RootDir | Component::Prefix(_) => {
                resolved.push(component.as_os_str());
            }
        }
    }
    resolved
}

#[expect(
    clippy::too_many_arguments,
    reason = "collection, media, package, and options are separate inputs"
)]
pub fn export_package(
    path: &Path,
    media_dir: &Path,
    package: &Path,
    options: ExportOptions,
) -> CliResult<()> {
    export_with_checkpoint(
        path,
        media_dir,
        package,
        options,
        export_apkg_with_options,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "collection, media, package, and options are separate inputs"
)]
pub fn export_colpkg_package(
    path: &Path,
    media_dir: &Path,
    package: &Path,
    options: ExportOptions,
) -> CliResult<()> {
    export_with_checkpoint(
        path,
        media_dir,
        package,
        options,
        export_colpkg_with_options,
    )
}

#[cfg(test)]
mod tests {
    use ranki_format::export_colpkg;
    use ranki_model::NewNote;
    use ranki_model::Store as _;
    use ranki_storage::Collection;
    #[cfg(unix)]
    use std::ffi::OsString;
    use std::fs;
    use std::io;
    #[cfg(unix)]
    use std::os::unix::ffi::OsStringExt;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::path::PathBuf;

    #[derive(Default)]
    struct FailingWriter {
        write_failed: bool,
    }

    impl io::Write for FailingWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            self.write_failed = true;
            Err(io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn seeded_package_source(path: &Path) {
        let mut store = Collection::create(path).unwrap();
        store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["package front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
    }

    #[test]
    fn staged_sync_state_invalidation_replaces_the_file_without_temporaries() {
        let directory = tempfile::tempdir().unwrap();
        let state_path = directory.path().join("ranki-sync.json");
        fs::write(
            &state_path,
            serde_json::json!({
                "last_scm": 42,
                "last_local_mod": 7,
                "kept": true
            })
            .to_string(),
        )
        .unwrap();

        let mut staged = super::stage_sync_state_invalidation(&state_path)
            .unwrap()
            .unwrap();
        super::commit_sync_state_invalidation(&mut staged).unwrap();

        let state: serde_json::Value =
            serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
        assert_eq!(state["last_scm"], 0);
        assert_eq!(state["last_local_mod"], 0);
        assert_eq!(state["kept"], true);
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn failed_restore_removes_staged_sync_state() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        fs::write(
            &paths.sync_state,
            serde_json::json!({"last_scm": 42, "kept": true}).to_string(),
        )
        .unwrap();
        let package = directory.path().join("invalid.colpkg");
        fs::write(&package, b"not a package").unwrap();
        let mut output = io::sink();

        assert!(
            super::restore_package_to(
                &mut output,
                &paths.collection,
                &paths.media_dir,
                &paths.sync_state,
                &package,
                false,
            )
            .is_err()
        );

        let state: serde_json::Value =
            serde_json::from_slice(&fs::read(&paths.sync_state).unwrap())
                .unwrap();
        assert_eq!(state["last_scm"], 42);
        assert!(fs::read_dir(directory.path()).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".ranki-sync-")
        }));
    }

    #[cfg(unix)]
    #[test]
    fn sync_state_preflight_failure_leaves_collection_untouched() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        {
            let mut store = Collection::create(&paths.collection).unwrap();
            store
                .add_note(&NewNote {
                    model_id: ranki_model::DEFAULT_MODEL_ID,
                    deck_id: ranki_model::DEFAULT_DECK_ID,
                    fields: vec!["front".to_owned(), "back".to_owned()],
                    tags: Vec::new(),
                })
                .unwrap();
        }
        let before = fs::read(&paths.collection).unwrap();
        let source = directory.path().join("source.anki2");
        seeded_package_source(&source);
        let package = directory.path().join("backup.colpkg");
        export_colpkg(&source, &paths.media_dir, &package).unwrap();
        fs::write(
            &paths.sync_state,
            serde_json::json!({"last_scm": 42, "kept": true}).to_string(),
        )
        .unwrap();

        let permissions = fs::metadata(directory.path()).unwrap().permissions();
        fs::set_permissions(
            directory.path(),
            fs::Permissions::from_mode(0o500),
        )
        .unwrap();
        let probe = directory.path().join(".ranki-preflight-probe");
        if fs::write(&probe, b"").is_ok() {
            let _ = fs::remove_file(&probe);
            fs::set_permissions(directory.path(), permissions).unwrap();
            return;
        }
        let mut output = io::sink();
        let error = super::restore_package_to(
            &mut output,
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
            &package,
            false,
        )
        .unwrap_err();
        fs::set_permissions(directory.path(), permissions).unwrap();

        assert!(matches!(
            error,
            super::CliError::Io(_) | super::CliError::Message(_)
        ));
        assert_eq!(fs::read(&paths.collection).unwrap(), before);
        assert!(
            !directory
                .path()
                .join("collection.pre-restore.anki2")
                .exists()
        );
    }

    #[test]
    fn colpkg_restore_invalidates_sync_state_when_report_write_fails() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        let source = directory.path().join("source.anki2");
        seeded_package_source(&source);
        let package = directory.path().join("backup.colpkg");
        export_colpkg(&source, &paths.media_dir, &package).unwrap();
        fs::write(
            &paths.sync_state,
            serde_json::json!({
                "version": 1,
                "last_scm": 42,
                "last_local_mod": 7,
                "kept": true
            })
            .to_string(),
        )
        .unwrap();
        let mut output = FailingWriter::default();

        let error = super::restore_package_to(
            &mut output,
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
            &package,
            false,
        )
        .expect_err("a report that cannot be written fails the command");
        assert!(output.write_failed, "report write failure was not reached");
        let message = error.to_string();
        assert!(message.contains("restore committed"), "{message}");
        assert!(message.contains("do not retry"), "{message}");

        let state: serde_json::Value =
            serde_json::from_slice(&fs::read(&paths.sync_state).unwrap())
                .unwrap();
        assert_eq!(state["last_scm"], 0);
        assert_eq!(state["last_local_mod"], 0);
        // Without a remote stamp the sync would take the unstamped path and
        // could download over the restored collection.
        assert_eq!(state["last_mod"], 0);
        assert_eq!(state["kept"], true);
        let store = Collection::open(&paths.collection).unwrap();
        assert_eq!(store.find_cards("package front").unwrap().len(), 1);
    }

    #[test]
    fn import_snapshot_pins_the_archive_content() {
        let directory = tempfile::tempdir().unwrap();
        let package = directory.path().join("notes.apkg");
        fs::write(&package, b"original").unwrap();

        let snapshot = super::ImportSnapshot::stage(&package).unwrap();
        let staged = snapshot.path().to_path_buf();
        assert_eq!(
            staged.file_name().unwrap(),
            package.file_name().unwrap(),
            "the staged copy keeps the package name"
        );

        // Rewriting the package in place cannot change what the import reads.
        fs::write(&package, b"rewritten in place").unwrap();
        assert_eq!(fs::read(&staged).unwrap(), b"original");
        // Nor can replacing the path with a different file.
        let replacement = directory.path().join("replacement.apkg");
        fs::write(&replacement, b"replacement").unwrap();
        fs::rename(&replacement, &package).unwrap();
        assert_eq!(fs::read(&staged).unwrap(), b"original");

        drop(snapshot);
        assert!(!staged.exists(), "the staged copy is removed");
    }

    #[test]
    fn staged_invalidation_stamps_both_unstamped_forms() {
        for saved in [
            // A state that never synced omits the key.
            serde_json::json!({"last_scm": 42, "last_local_mod": 7}),
            // A saved `None` is written as null.
            serde_json::json!({"last_scm": 42, "last_local_mod": 7, "last_mod": null}),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let state_path = directory.path().join("ranki-sync.json");
            fs::write(&state_path, saved.to_string()).unwrap();

            let mut staged = super::stage_sync_state_invalidation(&state_path)
                .unwrap()
                .expect("staged state");
            super::commit_sync_state_invalidation(&mut staged).unwrap();

            let state: serde_json::Value =
                serde_json::from_slice(&fs::read(&state_path).unwrap())
                    .unwrap();
            assert_eq!(state["last_mod"], 0, "saved as {saved}");
        }
    }

    #[test]
    fn failed_restore_puts_the_sync_state_back() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        let package = directory.path().join("broken.colpkg");
        // Not a ZIP, so the restore fails before the collection changes.
        fs::write(&package, b"not a package").unwrap();
        let original = serde_json::json!({
            "version": 1,
            "last_scm": 42,
            "last_local_mod": 7,
            "kept": true
        })
        .to_string();
        fs::write(&paths.sync_state, &original).unwrap();

        let mut output = Vec::new();
        super::restore_package_to(
            &mut output,
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
            &package,
            true,
        )
        .expect_err("a broken package fails the restore");

        assert_eq!(fs::read_to_string(&paths.sync_state).unwrap(), original);
        assert_eq!(output, [] as [u8; 0], "no report for a failed restore");
        assert!(!paths.collection.exists());
        let leftovers: Vec<_> =
            fs::read_dir(paths.sync_state.parent().unwrap())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|name| name.starts_with(".ranki-sync-"))
                .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn failed_restore_leaves_the_collection_usable() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        {
            let mut store = Collection::create(&paths.collection).unwrap();
            store
                .add_note(&NewNote {
                    model_id: ranki_model::DEFAULT_MODEL_ID,
                    deck_id: ranki_model::DEFAULT_DECK_ID,
                    fields: vec!["kept front".to_owned(), "back".to_owned()],
                    tags: Vec::new(),
                })
                .unwrap();
        }
        let untouched = fs::read(&paths.collection).unwrap();
        fs::write(
            &paths.sync_state,
            serde_json::json!({"last_scm": 42, "kept": true}).to_string(),
        )
        .unwrap();
        let package = directory.path().join("broken.colpkg");
        // Not a ZIP, so the restore fails after the invalidation is staged
        // and committed.
        fs::write(&package, b"not a package").unwrap();
        let mut output = Vec::new();

        super::restore_package_to(
            &mut output,
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
            &package,
            false,
        )
        .expect_err("a broken package fails the restore");

        assert_eq!(
            fs::read(&paths.collection).unwrap(),
            untouched,
            "the failed restore leaves the collection bytes alone"
        );
        let store = Collection::open(&paths.collection).unwrap();
        assert_eq!(store.find_cards("kept front").unwrap().len(), 1);
        let state: serde_json::Value =
            serde_json::from_slice(&fs::read(&paths.sync_state).unwrap())
                .unwrap();
        assert_eq!(state["last_scm"], 42, "the stamps are put back");
        let leftovers: Vec<_> = fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with(".ranki-sync-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn failed_invalidation_commit_keeps_the_collection_usable() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        {
            let mut store = Collection::create(&paths.collection).unwrap();
            store
                .add_note(&NewNote {
                    model_id: ranki_model::DEFAULT_MODEL_ID,
                    deck_id: ranki_model::DEFAULT_DECK_ID,
                    fields: vec!["kept front".to_owned(), "back".to_owned()],
                    tags: Vec::new(),
                })
                .unwrap();
        }
        let untouched = fs::read(&paths.collection).unwrap();
        fs::write(
            &paths.sync_state,
            serde_json::json!({"last_scm": 42, "kept": true}).to_string(),
        )
        .unwrap();

        let mut staged =
            super::stage_sync_state_invalidation(&paths.sync_state)
                .unwrap()
                .expect("staged state");
        let temporary =
            staged.file.as_ref().expect("staged file").path().to_owned();

        // A directory cannot be replaced by a rename, so the commit fails the
        // way a full disk would, between staging and the collection swap.
        fs::remove_file(&paths.sync_state).unwrap();
        fs::create_dir(&paths.sync_state).unwrap();
        super::commit_sync_state_invalidation(&mut staged)
            .expect_err("the commit cannot replace a directory");

        assert!(!temporary.exists(), "the staged file is removed");
        assert_eq!(fs::read(&paths.collection).unwrap(), untouched);
        let store = Collection::open(&paths.collection).unwrap();
        assert_eq!(store.find_cards("kept front").unwrap().len(), 1);
        let leftovers: Vec<_> = fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with(".ranki-sync-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[cfg(unix)]
    #[test]
    fn sync_state_temp_uses_source_permissions_before_writing() {
        let directory = tempfile::tempdir().unwrap();
        let state_path = directory.path().join("ranki-sync.json");
        fs::write(&state_path, "{}").unwrap();
        fs::set_permissions(&state_path, fs::Permissions::from_mode(0o400))
            .unwrap();
        let permissions = fs::metadata(&state_path).unwrap().permissions();

        let temporary =
            super::sync_state_temp(directory.path(), Some(&permissions))
                .unwrap();
        assert_eq!(
            temporary.path().parent(),
            Some(directory.path()),
            "the staging file sits beside the sync state"
        );
        assert!(
            temporary
                .path()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".ranki-sync-"),
            "{}",
            temporary.path().display()
        );

        let mode = fs::metadata(temporary.path()).unwrap().permissions().mode()
            & 0o777;
        assert_eq!(mode & 0o004, 0, "staged sync state is world readable");
        assert_eq!(mode, 0o400);
    }

    #[test]
    fn colpkg_restore_json_reports_media_and_backup() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        let source = directory.path().join("source.anki2");
        seeded_package_source(&source);
        let package = directory.path().join("backup.colpkg");
        export_colpkg(&source, &paths.media_dir, &package).unwrap();
        {
            let mut store = Collection::create(&paths.collection).unwrap();
            store
                .add_note(&NewNote {
                    model_id: ranki_model::DEFAULT_MODEL_ID,
                    deck_id: ranki_model::DEFAULT_DECK_ID,
                    fields: vec!["old front".to_owned(), "back".to_owned()],
                    tags: Vec::new(),
                })
                .unwrap();
        }

        let mut output = Vec::new();
        super::restore_package_to(
            &mut output,
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
            &package,
            true,
        )
        .unwrap();
        let rendered = String::from_utf8(output).unwrap();
        assert_eq!(rendered.lines().count(), 1, "{rendered}");
        let status: serde_json::Value =
            serde_json::from_str(rendered.trim()).unwrap();
        assert_eq!(status["action"], "import");
        assert_eq!(status["media"], 0);
        assert_eq!(
            status["backup"],
            paths
                .collection
                .with_extension("pre-restore.anki2")
                .to_str()
                .unwrap()
        );

        let mut text_output = Vec::new();
        super::restore_package_to(
            &mut text_output,
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
            &package,
            false,
        )
        .unwrap();
        let text = String::from_utf8(text_output).unwrap();
        assert!(text.starts_with("restored media=0 backup="), "{text}");
    }

    #[cfg(unix)]
    #[test]
    fn colpkg_restore_json_handles_non_utf8_backup_path() {
        let directory = tempfile::tempdir().unwrap();
        let mut name = OsString::from("bad-");
        name.push(OsString::from_vec(vec![0xff, 0xfe]));
        let non_utf8 = directory.path().join(name);
        fs::create_dir(&non_utf8).unwrap();
        let paths = ranki_model::DataPaths::new(&non_utf8);
        let source = non_utf8.join("source.anki2");
        seeded_package_source(&source);
        let package = non_utf8.join("backup.colpkg");
        export_colpkg(&source, &paths.media_dir, &package).unwrap();
        {
            let mut store = Collection::create(&paths.collection).unwrap();
            store
                .add_note(&NewNote {
                    model_id: ranki_model::DEFAULT_MODEL_ID,
                    deck_id: ranki_model::DEFAULT_DECK_ID,
                    fields: vec!["old front".to_owned(), "back".to_owned()],
                    tags: Vec::new(),
                })
                .unwrap();
        }

        let mut output = Vec::new();
        super::restore_package_to(
            &mut output,
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
            &package,
            true,
        )
        .unwrap();
        let rendered = String::from_utf8(output).unwrap();
        let status: serde_json::Value =
            serde_json::from_str(rendered.trim()).unwrap();
        assert_eq!(status["action"], "import");
        assert_eq!(status["media"], 0);
        let expected = paths.collection.with_extension("pre-restore.anki2");
        // The plain string cannot round-trip these bytes, so the status also
        // carries them exactly.
        let bytes = status["backup_unix_bytes"]
            .as_array()
            .expect("backup bytes")
            .iter()
            .map(|value| {
                u8::try_from(value.as_u64().expect("byte value")).expect("byte")
            })
            .collect::<Vec<u8>>();
        let located = PathBuf::from(OsString::from_vec(bytes));
        assert_eq!(located, expected);
        assert!(located.is_file(), "{}", located.display());
    }

    #[cfg(unix)]
    #[test]
    fn sync_state_preflight_error_names_the_state_file() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().unwrap();
        let state_path = directory.path().join("ranki-sync.json");
        fs::write(&state_path, "{}").unwrap();
        fs::set_permissions(&state_path, fs::Permissions::from_mode(0o000))
            .unwrap();
        if fs::read(&state_path).is_ok() {
            return;
        }
        let error = super::stage_sync_state_invalidation(&state_path)
            .err()
            .expect("expected sync state preflight failure")
            .to_string();
        assert!(error.contains("sync state"), "{error}");
        assert!(error.contains(&state_path.display().to_string()), "{error}");
    }
}
