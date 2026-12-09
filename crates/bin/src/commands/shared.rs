//! Linked packages: the shared decks an import came from.
//!
//! An `.apkg` import records the file it read. A newer copy of that file at the
//! same path applies itself the next time Ranki opens, so a shared deck the
//! author republished keeps up with notes the user has already studied.

use std::path::Path;

use ranki_storage::Collection;

use ranki_format::shared::LinkedSource;
use ranki_format::shared::UpdateSummary;
use ranki_format::shared::forget_links;
use ranki_format::shared::is_pending;
use ranki_format::shared::load_links;
use ranki_format::shared::update_linked;
use ranki_model::Settings;
use serde_json::Value;
use serde_json::json;

use crate::CliError;
use crate::CliResult;
use crate::output::emit_status;
use crate::output::write_json;
use crate::output::write_line;

/// Removes the media a deleted note named and nothing names any more.
///
/// The next media sync uploads the removals, so `AnkiWeb` drops them too. The
/// files wait in `media.trash` beside the media folder. A collection that
/// cannot be read or a file that cannot be moved is reported instead of
/// failing the delete, which already landed.
pub fn prune_media(
    collection: &Collection,
    media_dir: &Path,
    fields: &[String],
) {
    match ranki_format::remove_unused_media(
        collection.path(),
        media_dir,
        fields,
    ) {
        Ok(removed) if !removed.is_empty() => {
            eprintln!(
                "ranki: media: removed {} unused {}",
                removed.len(),
                if removed.len() == 1 { "file" } else { "files" }
            );
        }
        Ok(_) => {}
        Err(error) => eprintln!("ranki: media: {error}"),
    }
}

/// Merges newer copies of every linked package.
///
/// Prints what it applied to stderr, where commands report work they did not
/// ask for, and returns the line the window shows after it opens. `None` means
/// nothing changed.
pub fn update_once(settings: &Settings) -> Option<String> {
    match update_linked(&settings.paths.collection, &settings.paths.media_dir) {
        Ok(summary) => {
            for line in summary_lines(&summary) {
                eprintln!("ranki: shared: {line}");
            }
            summary.message()
        }
        Err(error) => {
            eprintln!("ranki: shared: {error}");
            None
        }
    }
}

/// What `ranki shared` was asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedAction {
    List,
    Update,
    Forget,
}

/// Lists the linked packages, applies their newer copies, or forgets them.
///
/// # Errors
/// Returns an error when the links or the collection cannot be read or written,
/// or when an update is requested without a collection.
pub fn run_shared(
    settings: &Settings,
    action: SharedAction,
    json: bool,
) -> CliResult<()> {
    let collection = settings.paths.collection.as_path();
    match action {
        SharedAction::Forget => {
            forget_links(collection)?;
            emit_status(
                json,
                &json!({"action": "shared", "forgot": true}),
                "forgot every linked package",
            )
        }
        SharedAction::Update => {
            if !collection.is_file() {
                return Err(CliError::Message(String::from(
                    "shared: no collection to update; import a package first",
                )));
            }
            let summary = update_linked(collection, &settings.paths.media_dir)?;
            if json {
                return write_json(&summary_json(&summary));
            }
            for line in summary_lines(&summary) {
                write_line(format_args!("{line}"))?;
            }
            if summary.updated.is_empty() && summary.skipped.is_empty() {
                write_line(format_args!("no linked package changed"))?;
            }
            Ok(())
        }
        SharedAction::List => {
            let links = load_links(collection)?;
            if json {
                return write_json(&links_json(&links));
            }
            if links.is_empty() {
                return write_line(format_args!("no linked packages"));
            }
            for link in &links {
                write_line(format_args!(
                    "{}\t{}",
                    link.path.display(),
                    state_text(link)
                ))?;
            }
            Ok(())
        }
    }
}

fn state_text(link: &LinkedSource) -> &'static str {
    if is_pending(link) {
        "newer file waiting"
    } else {
        "up to date"
    }
}

fn links_json(links: &[LinkedSource]) -> Value {
    json!({
        "action": "shared",
        "sources": links
            .iter()
            .map(|link| json!({
                "path": link.path.display().to_string(),
                "pending": is_pending(link),
            }))
            .collect::<Vec<_>>(),
    })
}

fn summary_json(summary: &UpdateSummary) -> Value {
    json!({
        "action": "shared",
        "updated": summary
            .updated
            .iter()
            .map(|source| json!({
                "path": source.path.display().to_string(),
                "notes": source.report.notes,
                "cards": source.report.cards,
                "media": source.report.media,
            }))
            .collect::<Vec<_>>(),
        "skipped": summary
            .skipped
            .iter()
            .map(|source| json!({
                "path": source.path.display().to_string(),
                "reason": source.reason,
            }))
            .collect::<Vec<_>>(),
        "dropped": summary.dropped,
    })
}

fn summary_lines(summary: &UpdateSummary) -> Vec<String> {
    let mut lines = Vec::with_capacity(
        summary.updated.len().saturating_add(summary.skipped.len()),
    );
    for source in &summary.updated {
        lines.push(format!(
            "applied {} from {}",
            notes_text(source.report.notes),
            file_name(&source.path)
        ));
    }
    for source in &summary.skipped {
        lines.push(format!(
            "left {} alone: {}",
            file_name(&source.path),
            source.reason
        ));
    }
    if summary.dropped > 0 {
        lines.push(format!(
            "dropped {} missing {}",
            summary.dropped,
            if summary.dropped == 1 {
                "package"
            } else {
                "packages"
            }
        ));
    }
    lines
}

fn notes_text(notes: usize) -> String {
    if notes == 1 {
        String::from("1 note")
    } else {
        format!("{notes} notes")
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}
