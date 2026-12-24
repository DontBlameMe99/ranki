use ranki_format::CollectionFiles;
use ranki_format::CsvExportOptions;
use ranki_format::ExportOptions;
use ranki_format::ImportOptions;
use ranki_format::PackageKind;
use ranki_format::UpdateCondition;
use ranki_format::detect_package_kind;
use ranki_format::restore_colpkg;
use ranki_format::shared::PackageState;
use ranki_format::shared::package_state;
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
use crate::output::OutputFormat;
use crate::output::write_line;
use crate::store::open_or_create;

pub struct ImportSnapshot {
    _directory: tempfile::TempDir,
    path: PathBuf,
}

impl ImportSnapshot {
    pub fn stage(package: &Path) -> CliResult<Self> {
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

pub enum ImportPlan {
    Merge {
        snapshot: ImportSnapshot,
        source: PathBuf,
        state: Option<PackageState>,
    },
    Restore {
        snapshot: ImportSnapshot,
    },
}

impl ImportPlan {
    pub fn stage(
        package: &Path,
        collection: &Path,
        allow_restore: bool,
    ) -> CliResult<Self> {
        let state = package_state(package);
        let snapshot = ImportSnapshot::stage(package)?;
        let detected = detect_package_kind(snapshot.path())?;
        let kind = match detected {
            PackageKind::Colpkg if !allow_restore => {
                return Err(CliError::Message(format!(
                    "import: replacing {} requires --yes; a backup of the previous collection is created automatically",
                    collection.display()
                )));
            }
            PackageKind::Unknown
                if has_colpkg_extension(package) && allow_restore =>
            {
                PackageKind::Colpkg
            }
            PackageKind::Unknown if has_colpkg_extension(package) => {
                return Err(CliError::Message(format!(
                    "import: cannot determine the kind of {}; use --yes to restore it as a colpkg backup",
                    package.display()
                )));
            }
            PackageKind::Apkg | PackageKind::Colpkg | PackageKind::Unknown => {
                detected
            }
        };
        if kind == PackageKind::Colpkg {
            Ok(Self::Restore { snapshot })
        } else {
            Ok(Self::Merge {
                snapshot,
                source: package.to_path_buf(),
                state,
            })
        }
    }

    pub fn path(&self) -> &Path {
        match self {
            Self::Merge { snapshot, .. } | Self::Restore { snapshot } => {
                snapshot.path()
            }
        }
    }

    pub const fn is_restore(&self) -> bool {
        matches!(self, Self::Restore { .. })
    }
}

#[derive(Debug, clap::Args)]
pub struct ImportArgs {
    /// Anki `.apkg` or `.colpkg` package to read.
    pub package: PathBuf,
    /// Confirm a colpkg restore; the previous collection is backed up automatically.
    #[arg(long)]
    pub yes: bool,
    /// Update matching notes: if-newer, always, or never.
    #[arg(
        long,
        value_name = "WHEN",
        default_value = "if-newer",
        value_parser = parse_update_condition
    )]
    update_notes: UpdateCondition,
    /// Update matching note types: if-newer, always, or never.
    #[arg(
        long,
        value_name = "WHEN",
        default_value = "if-newer",
        value_parser = parse_update_condition
    )]
    update_notetypes: UpdateCondition,
    /// Merge fields and templates of incompatible same-id note types.
    #[arg(long)]
    pub merge_notetypes: bool,
    /// Skip imported card scheduling and review history.
    #[arg(long)]
    pub no_scheduling: bool,
    /// Keep the target's deck presets instead of importing new ones.
    #[arg(long)]
    pub no_deck_configs: bool,
    /// Do not copy the package's media files.
    #[arg(long)]
    pub no_media: bool,
}

impl ImportArgs {
    pub const fn options(&self) -> ImportOptions {
        ImportOptions {
            update_notes: self.update_notes,
            update_notetypes: self.update_notetypes,
            merge_notetypes: self.merge_notetypes,
            with_scheduling: !self.no_scheduling,
            with_deck_configs: !self.no_deck_configs,
            with_media: !self.no_media,
        }
    }

    pub const fn allows_restore(&self) -> bool {
        self.yes
    }

    pub const fn skips_media(&self) -> bool {
        self.no_media
    }
}

fn parse_update_condition(value: &str) -> Result<UpdateCondition, String> {
    value.parse()
}

pub struct ImportJob<'a> {
    pub collection: &'a Path,
    pub media_dir: &'a Path,
    pub package: &'a Path,
    pub options: ImportOptions,
    pub output: OutputFormat,
}

impl ImportJob<'_> {
    pub fn run(self) -> CliResult<()> {
        let target = CollectionFiles::new(self.collection, self.media_dir);
        let report = ranki_format::import_apkg_with_options(
            self.options,
            self.package,
            &target,
        )?;
        self.output.emit_status(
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
}

pub fn has_colpkg_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("colpkg"))
}

pub struct RestoreJob<'a> {
    pub collection: &'a Path,
    pub media_dir: &'a Path,
    pub sync_state: &'a Path,
    pub package: &'a Path,
    pub output: OutputFormat,
}

impl RestoreJob<'_> {
    pub fn run(self) -> CliResult<()> {
        let mut stdout = io::stdout().lock();
        self.run_to(&mut stdout)
    }

    fn run_to(self, writer: &mut dyn Write) -> CliResult<()> {
        let mut staged_sync = stage_sync_state_invalidation(self.sync_state)?;
        // Durable before the collection is replaced: an interruption then blocks sync of the restored copy instead of uploading it over the server copy.
        if let Some(sync_state_file) = &mut staged_sync
            && let Err(error) = commit_sync_state_invalidation(sync_state_file)
        {
            return Err(error);
        }
        let report =
            match restore_colpkg(self.package, self.collection, self.media_dir)
            {
                Ok(report) => report,
                Err(error) => {
                    rollback_staged_sync(staged_sync.as_ref());
                    return Err(error.into());
                }
            };
        let backup = report.backup.clone();
        let line = if matches!(self.output, OutputFormat::Json) {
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
        let written = writeln!(writer, "{line}");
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
}

fn rollback_staged_sync(staged: Option<&StagedSyncState>) {
    if let Some(sync_state_file) = staged {
        rollback_sync_state_invalidation(sync_state_file);
    }
}

fn restore_json_status(media: usize, backup: Option<&Path>) -> Value {
    let mut status = serde_json::Map::new();
    let _ = status.insert(String::from("action"), json!("import"));
    let _ = status.insert(String::from("media"), json!(media));
    if let Some(path) = backup {
        let _ = status
            .insert(String::from("backup"), json!(path.display().to_string()));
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
    file: Option<tempfile::NamedTempFile>,
    path: PathBuf,
    original: Vec<u8>,
    permissions: Option<fs::Permissions>,
}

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
        let _ =
            object.insert("last_local_mod".to_owned(), serde_json::json!(0));
        let _ = object.remove("last_scm");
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
    if let Some(file) = staged.file.take()
        && let Err(error) = file.persist(&staged.path)
    {
        return Err(error.error.into());
    }
    // The rename must survive a crash, or the collection is replaced while sync still reads the pre-restore stamps.
    // A directory that cannot be synced is reported, not fatal to the restore.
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

    // Windows needs FILE_FLAG_BACKUP_SEMANTICS to open a directory as a handle.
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

#[derive(Debug, clap::Args)]
pub struct PackageExportArgs {
    /// Destination Anki package path.
    pub package: PathBuf,
    /// Write a legacy package instead of the latest format.
    #[arg(long)]
    pub legacy: bool,
    /// Do not include scheduling information.
    #[arg(long)]
    pub no_scheduling: bool,
    /// Do not include deck configurations.
    #[arg(long)]
    pub no_deck_configs: bool,
    /// Do not include media files.
    #[arg(long)]
    pub no_media: bool,
    /// Overwrite an existing package.
    #[arg(long)]
    pub force: bool,
}

impl PackageExportArgs {
    pub const fn options(&self) -> ExportOptions {
        ExportOptions {
            with_scheduling: !self.no_scheduling,
            with_deck_configs: !self.no_deck_configs,
            with_media: !self.no_media,
            legacy: self.legacy,
            overwrite: self.force,
        }
    }
}

#[derive(Debug, clap::Args)]
pub struct CsvExportArgs {
    /// Destination `.csv`, `.tsv`, or `.txt` path.
    pub package: PathBuf,
    /// Overwrite an existing file.
    #[arg(long)]
    pub force: bool,
}

impl CsvExportArgs {
    pub fn options(&self) -> ExportOptions {
        ExportOptions {
            overwrite: self.force,
            ..ExportOptions::default()
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportKind {
    Apkg,
    Colpkg,
    Csv,
}

pub struct ExportJob<'a> {
    pub collection: &'a Path,
    pub media_dir: &'a Path,
    pub package: &'a Path,
    pub kind: ExportKind,
    pub options: ExportOptions,
}

impl ExportJob<'_> {
    pub fn run(self) -> CliResult<()> {
        if resolved_path(self.package) == resolved_path(self.collection) {
            return Err(CliError::Message(format!(
                "export destination is the active collection: {}",
                self.package.display()
            )));
        }
        let create_new = !self.options.overwrite;
        if create_new && fs::symlink_metadata(self.package).is_ok() {
            return Err(existing_export_error(self.package));
        }
        let collection = open_or_create(self.collection)?;
        collection.checkpoint()?;
        collection.close()?;
        if let Err(error) = self.export() {
            return Err(self.export_failure(&error));
        }
        write_line(format_args!("exported\t{}", self.package.display()))
    }

    fn export_failure(&self, error: &ranki_format::FormatError) -> CliError {
        if !self.options.overwrite && fs::symlink_metadata(self.package).is_ok()
        {
            existing_export_error(self.package)
        } else {
            CliError::Message(error.to_string())
        }
    }

    fn export(&self) -> Result<(), ranki_format::FormatError> {
        let source = CollectionFiles::new(self.collection, self.media_dir);
        match self.kind {
            ExportKind::Apkg => self.options.export_apkg(&source, self.package),
            ExportKind::Colpkg => {
                self.options.export_colpkg(&source, self.package)
            }
            ExportKind::Csv => {
                let options = CsvExportOptions::new(
                    csv_delimiter(self.package),
                    self.options.overwrite,
                );
                options.export(self.collection, self.package)
            }
        }
    }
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

fn csv_delimiter(package: &Path) -> char {
    let extension = package
        .extension()
        .and_then(|extension| extension.to_str())
        .map_or_else(String::new, str::to_ascii_lowercase);
    match extension.as_str() {
        "tsv" | "txt" => '\t',
        _ => ',',
    }
}

#[cfg(test)]
mod tests {

    use ranki_core::Store as _;
    use ranki_model::NewNote;
    use ranki_storage::Collection;

    use std::fs;
    use std::io;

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
    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "rollback and committed-restore failure paths are one restore scenario"
    )]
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
            serde_json::json!({"last_local_mod": 7, "kept": true}).to_string(),
        )
        .unwrap();
        let package = directory.path().join("broken.colpkg");
        fs::write(&package, b"not a package").unwrap();
        let mut output = Vec::new();

        super::RestoreJob {
            collection: &paths.collection,
            media_dir: &paths.media_dir,
            sync_state: &paths.sync_state,
            package: &package,
            output: super::OutputFormat::Text,
        }
        .run_to(&mut output)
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
        assert_eq!(state["last_local_mod"], 7, "the state file is put back");
        let leftovers: Vec<_> = fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with(".ranki-sync-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        {
            use crate::test_cli::seeded_package_source;
            use ranki_format::export_colpkg;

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
                    "last_local_mod": 7,
                    "kept": true
                })
                .to_string(),
            )
            .unwrap();
            let mut output = FailingWriter::default();
            let error = super::RestoreJob {
                collection: &paths.collection,
                media_dir: &paths.media_dir,
                sync_state: &paths.sync_state,
                package: &package,
                output: super::OutputFormat::Text,
            }
            .run_to(&mut output)
            .expect_err("a report that cannot be written fails the command");
            assert!(
                output.write_failed,
                "report write failure was not reached"
            );
            let message = error.to_string();
            assert!(message.contains("restore committed"), "{message}");
            assert!(message.contains("do not retry"), "{message}");
            let state: serde_json::Value =
                serde_json::from_slice(&fs::read(&paths.sync_state).unwrap())
                    .unwrap();
            assert_eq!(state["last_local_mod"], 0);
            assert!(state["last_mod"].is_null(), "a restore invents no stamp");
            assert_eq!(state["kept"], true);
            let store = Collection::open(&paths.collection).unwrap();
            assert_eq!(store.find_cards("package front").unwrap().len(), 1);
        }
    }
}
