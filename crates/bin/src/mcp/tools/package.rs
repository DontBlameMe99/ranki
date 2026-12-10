//! Package tools: importing and exporting Anki packages.

use std::fs;

use ranki_format::shared::package_state;
use ranki_format::shared::record_link;
use rmcp::Json;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::inputs::PackageInput;
use crate::mcp::inputs::require_confirm;
use crate::mcp::views::ExportResult;
use crate::mcp::views::ImportResult;

pub(super) fn import_apkg(
    server: &RankiMcp,
    input: PackageInput,
) -> Result<Json<ImportResult>, ToolError> {
    require_confirm(input.confirm)?;
    #[cfg(test)]
    if let Some(gate) = &server.package_gate {
        gate.wait();
    }
    let path = server.file(&input.path)?;
    if !path.is_file() {
        return Err(ToolError::call(format!(
            "package not found: {}",
            input.path
        )));
    }
    server.store().checkpoint()?;
    // The link records the file this import reads, so its state is taken first.
    let read = package_state(&path);
    let report = ranki_format::import_apkg(
        &path,
        &server.paths.collection,
        &server.paths.media_dir,
    )?;
    if let Some(state) = read
        && let Err(error) = record_link(&server.paths.collection, &path, state)
    {
        eprintln!("ranki: shared: {error}");
    }
    Ok(Json(ImportResult {
        path: input.path,
        notes_added: report.notes,
        cards_added: report.cards,
        media_count: report.media,
    }))
}

pub(super) fn export_apkg(
    server: &RankiMcp,
    input: PackageInput,
) -> Result<Json<ExportResult>, ToolError> {
    require_confirm(input.confirm)?;
    let path = server.file(&input.path)?;
    if path.exists() {
        return Err(ToolError::call(format!(
            "export target already exists: {}",
            input.path
        )));
    }
    {
        let store = server.store();
        store.checkpoint()?;
    }
    ranki_format::export_apkg_with_options(
        &server.paths.collection,
        &server.paths.media_dir,
        &path,
        ranki_format::ExportOptions {
            overwrite: false,
            ..ranki_format::ExportOptions::default()
        },
    )?;
    let bytes = fs::metadata(&path)
        .map_err(|error| ToolError::call(error.to_string()))?
        .len();
    Ok(Json(ExportResult {
        path: input.path,
        bytes,
    }))
}
