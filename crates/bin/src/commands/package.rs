//! Anki package import, export, and colpkg restore.

use ranki_format::ExportOptions;
use ranki_format::export_apkg_with_options;
use ranki_format::export_colpkg_with_options;
use ranki_format::restore_colpkg;
use std::env;
use std::fs;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;

use crate::CliError;
use crate::CliResult;
use crate::output::write_line;
use crate::store::open_or_create;

#[expect(
    clippy::too_many_arguments,
    reason = "CLI import takes collection, media, package, and options"
)]
pub fn import_package(
    path: &Path,
    media_dir: &Path,
    package: &Path,
    options: ranki_format::ImportOptions,
) -> CliResult<()> {
    let report = ranki_format::import_apkg_with_options(
        package, path, media_dir, options,
    )?;
    write_line(format_args!(
        "imported notes={} (new={} updated={} duplicate={} conflicting={}) cards={} media={}",
        report.notes,
        report.note_outcomes.new,
        report.note_outcomes.updated,
        report.note_outcomes.duplicate,
        report.note_outcomes.conflicting,
        report.cards,
        report.media
    ))
}

pub fn is_colpkg(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("colpkg"))
}

#[expect(
    clippy::too_many_arguments,
    reason = "collection, media, sync state, and package are separate inputs"
)]
pub fn restore_package(
    path: &Path,
    media_dir: &Path,
    sync_state: &Path,
    package: &Path,
) -> CliResult<()> {
    let report = restore_colpkg(package, path, media_dir)?;
    let backup = report.backup.clone();
    match &backup {
        Some(path) => write_line(format_args!(
            "restored media={} backup={}",
            report.media,
            path.display()
        )),
        None => write_line(format_args!("restored media={}", report.media)),
    }?;
    if let Err(error) = invalidate_sync_state(sync_state) {
        eprintln!(
            "ranki: restore committed; sync state could not be invalidated: {error}"
        );
        if backup.is_some() {
            eprintln!(
                "ranki: do not retry the restore; the backup above holds the previous collection"
            );
        } else {
            eprintln!(
                "ranki: do not retry the restore; no previous collection was backed up"
            );
        }
        return Err(error);
    }
    Ok(())
}

fn invalidate_sync_state(path: &Path) -> CliResult<()> {
    if !path.is_file() {
        return Ok(());
    }
    let bytes = fs::read(path)?;
    let Ok(mut state) = serde_json::from_slice::<serde_json::Value>(&bytes)
    else {
        return Ok(());
    };
    if let Some(object) = state.as_object_mut() {
        let _ = object.insert("last_scm".to_owned(), serde_json::json!(0));
        let _ =
            object.insert("last_local_mod".to_owned(), serde_json::json!(0));
    }
    fs::write(path, serde_json::to_string(&state)?)?;
    Ok(())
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
