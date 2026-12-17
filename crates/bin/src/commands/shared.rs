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
use crate::output::OutputFormat;
use crate::output::write_json;
use crate::output::write_line;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedAction {
    List,
    Update,
    Forget,
}

pub fn run_shared(
    settings: &Settings,
    action: SharedAction,
    output: OutputFormat,
) -> CliResult<()> {
    let collection = settings.paths.collection.as_path();
    match action {
        SharedAction::Forget => {
            forget_links(collection)?;
            output.emit_status(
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
            if matches!(output, OutputFormat::Json) {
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
            if matches!(output, OutputFormat::Json) {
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
