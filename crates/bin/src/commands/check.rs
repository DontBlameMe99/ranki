//! The collection self-check and media purge subcommands.

use ranki_format::MediaCheck;
use ranki_model::Store;
use ranki_storage::{CheckFix, CheckReport};
use serde_json::{Value, json};
use std::path::Path;

use crate::CliError;
use crate::CliResult;
use crate::output::write_json;
use crate::output::write_line;
use crate::store::{now_secs, open_or_create};

#[expect(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "check takes the paths, output mode, and report switches"
)]
pub fn check(
    path: &Path,
    media_dir: &Path,
    json: bool,
    fix: bool,
    media: bool,
) -> CliResult<()> {
    let mut collection = open_or_create(path)?;
    let fixed = fix.then(|| collection.fix_database()).transpose()?;
    // Report what a repair left behind, not what it found first.
    let report = collection.check_database()?;
    collection.decks()?;
    collection.models()?;
    collection.stats(None, now_secs()?)?;
    collection.collection_modified()?;
    collection.checkpoint()?;
    let found_media = media
        .then(|| ranki_format::check_media(path, media_dir))
        .transpose()?;
    let ok =
        report.is_ok() && found_media.as_ref().is_none_or(MediaCheck::is_ok);
    collection.close()?;
    if json {
        write_json(&report_json(&report, found_media.as_ref(), fixed, ok))?;
        if ok {
            return Ok(());
        }
        return Err(CliError::Message(String::from(
            "check found problems in the collection",
        )));
    }
    if ok && fixed.is_none() {
        return write_line(format_args!("ok"));
    }
    print_report(&report, found_media.as_ref(), fixed)?;
    if !ok {
        return Err(CliError::Message(String::from(
            "check found problems in the collection",
        )));
    }
    write_line(format_args!("ok"))
}

#[expect(
    clippy::too_many_arguments,
    reason = "the report names its three parts and the verdict"
)]
fn report_json(
    report: &CheckReport,
    found_media: Option<&MediaCheck>,
    fixed: Option<CheckFix>,
    ok: bool,
) -> Value {
    let mut value = json!({
        "ok": ok,
        "integrity_errors": report.integrity_errors,
        "orphan_cards": report.orphan_cards,
        "orphan_notes": report.orphan_notes,
        "notes_missing_model": report.notes_missing_model,
        "orphan_revlog": report.orphan_revlog,
        "duplicate_guids": report.duplicate_guids.iter().map(|(guid, ids)| json!({"guid": guid, "note_ids": ids})).collect::<Vec<_>>(),
        "empty_cards": report.empty_cards,
    });
    let Some(object) = value.as_object_mut() else {
        return value;
    };
    if let Some(outcome) = fixed {
        let _ = object.insert(
            "fixed".to_owned(),
            json!({
                "removed_revlog": outcome.removed_revlog,
                "removed_empty_cards": outcome.removed_empty_cards,
            }),
        );
    }
    if let Some(found) = found_media {
        let _ = object.insert(
            "media".to_owned(),
            json!({
                "missing": found.missing,
                "unreferenced": found.unreferenced,
                "checksum_mismatches": found.checksum_mismatches,
            }),
        );
    }
    value
}

fn print_report(
    report: &CheckReport,
    found_media: Option<&MediaCheck>,
    fixed: Option<CheckFix>,
) -> CliResult<()> {
    if !report.integrity_errors.is_empty() {
        write_line(format_args!(
            "integrity\t{}\t{}",
            report.integrity_errors.len(),
            report.integrity_errors.join(", ")
        ))?;
    }
    named_ids("orphan cards", &report.orphan_cards)?;
    named_ids("orphan notes", &report.orphan_notes)?;
    named_ids("notes missing model", &report.notes_missing_model)?;
    named_ids("orphan revlog", &report.orphan_revlog)?;
    named_ids("empty cards", &report.empty_cards)?;
    if !report.duplicate_guids.is_empty() {
        let count: usize = report
            .duplicate_guids
            .iter()
            .map(|(_, ids)| ids.len())
            .sum();
        let detail = report
            .duplicate_guids
            .iter()
            .map(|(guid, ids)| format!("{guid}:{ids:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        write_line(format_args!("duplicate guids\t{count}\t{detail}"))?;
    }
    if let Some(found) = found_media {
        named_names("missing media", &found.missing)?;
        named_names("unreferenced media", &found.unreferenced)?;
        named_names("media checksum mismatches", &found.checksum_mismatches)?;
    }
    if let Some(outcome) = fixed {
        write_line(format_args!(
            "fixed\trevlog\t{}\tempty cards\t{}",
            outcome.removed_revlog, outcome.removed_empty_cards
        ))?;
    }
    Ok(())
}

fn named_ids(label: &str, ids: &[ranki_model::Id]) -> CliResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let detail = ids
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    write_line(format_args!("{label}\t{}\t{detail}", ids.len()))
}

fn named_names(label: &str, names: &[String]) -> CliResult<()> {
    if names.is_empty() {
        return Ok(());
    }
    write_line(format_args!(
        "{label}\t{}\t{}",
        names.len(),
        names.join(", ")
    ))
}

/// Reports the unreferenced media count, and trashes those files only when
/// `yes` confirms the purge.
#[expect(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "the purge takes its paths and two switches directly"
)]
pub fn media_purge(
    path: &Path,
    media_dir: &Path,
    yes: bool,
    json: bool,
) -> CliResult<()> {
    let collection = open_or_create(path)?;
    collection.close()?;
    if !yes {
        let before = ranki_format::check_media(path, media_dir)?;
        if json {
            return write_json(&json!({
                "action": "media-purge",
                "unreferenced": before.unreferenced,
                "count": before.unreferenced.len(),
                "purged": false,
            }));
        }
        write_line(format_args!(
            "unreferenced media\t{}\t{}",
            before.unreferenced.len(),
            before.unreferenced.join(", ")
        ))?;
        return write_line(format_args!(
            "run with --yes to move these files to the trash"
        ));
    }
    let removed = ranki_format::purge_unused_media(path, media_dir)?;
    let names: Vec<String> = removed
        .iter()
        .filter_map(|file| {
            file.original
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .collect();
    if json {
        return write_json(&json!({
            "action": "media-purge",
            "unreferenced": names,
            "count": names.len(),
            "purged": true,
        }));
    }
    write_line(format_args!(
        "purged\t{}\t{}",
        names.len(),
        names.join(", ")
    ))
}
