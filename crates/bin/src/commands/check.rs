use ranki_format::MediaCheck;
use ranki_storage::{CheckFix, CheckReport};
use serde_json::{Value, json};
use std::path::Path;

use crate::CliError;
use crate::CliResult;
use crate::output::OutputFormat;
use crate::output::write_json;
use crate::output::write_line;

pub struct CheckOutcome {
    report: CheckReport,
    media: Option<MediaCheck>,
    fix: Option<CheckFix>,
}

impl CheckOutcome {
    fn is_ok(&self) -> bool {
        self.report.is_ok() && self.media.as_ref().is_none_or(MediaCheck::is_ok)
    }

    fn json(&self) -> Value {
        let mut value = json!({
            "ok": self.is_ok(),
            "integrity_errors": self.report.integrity_errors,
            "orphan_cards": self.report.orphan_cards,
            "orphan_notes": self.report.orphan_notes,
            "notes_missing_model": self.report.notes_missing_model,
            "orphan_revlog": self.report.orphan_revlog,
            "duplicate_guids": self.report.duplicate_guids.iter().map(|(guid, ids)| json!({"guid": guid, "note_ids": ids})).collect::<Vec<_>>(),
            "empty_cards": self.report.empty_cards,
        });
        let Some(object) = value.as_object_mut() else {
            return value;
        };
        if let Some(outcome) = self.fix {
            let _ = object.insert(
                "fixed".to_owned(),
                json!({
                    "removed_revlog": outcome.removed_revlog,
                    "removed_empty_cards": outcome.removed_empty_cards,
                }),
            );
        }
        if let Some(found) = &self.media {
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

    fn print(&self) -> CliResult<()> {
        let report = &self.report;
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
        if let Some(found) = &self.media {
            named_names("missing media", &found.missing)?;
            named_names("unreferenced media", &found.unreferenced)?;
            named_names(
                "media checksum mismatches",
                &found.checksum_mismatches,
            )?;
        }
        if let Some(outcome) = self.fix {
            write_line(format_args!(
                "fixed\trevlog\t{}\tempty cards\t{}",
                outcome.removed_revlog, outcome.removed_empty_cards
            ))?;
        }
        Ok(())
    }
}

impl CheckOutcome {
    pub const fn new(
        report: CheckReport,
        media: Option<MediaCheck>,
        fix: Option<CheckFix>,
    ) -> Self {
        Self { report, media, fix }
    }

    pub fn finish(self, output: OutputFormat) -> CliResult<()> {
        let ok = self.is_ok();
        if matches!(output, OutputFormat::Json) {
            write_json(&self.json())?;
        } else {
            report_check(&self)?;
        }
        if ok {
            return Ok(());
        }
        Err(CliError::Message(String::from(
            "check found problems in the collection",
        )))
    }
}

fn report_check(outcome: &CheckOutcome) -> CliResult<()> {
    if outcome.is_ok() && outcome.fix.is_none() {
        return write_line(format_args!("ok"));
    }
    outcome.print()?;
    if outcome.is_ok() {
        write_line(format_args!("ok"))?;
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

pub fn list_unused_media(
    path: &Path,
    media_dir: &Path,
    output: OutputFormat,
) -> CliResult<()> {
    let before = ranki_format::check_media(path, media_dir)?;
    if matches!(output, OutputFormat::Json) {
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
    write_line(format_args!(
        "run with --yes to move these files to the trash"
    ))
}

pub fn purge_unused_media(
    path: &Path,
    media_dir: &Path,
    output: OutputFormat,
) -> CliResult<()> {
    let removed = ranki_format::purge_unused_media(path, media_dir)?;
    let names: Vec<String> = removed
        .iter()
        .filter_map(|file| {
            file.original
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .collect();
    if matches!(output, OutputFormat::Json) {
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
