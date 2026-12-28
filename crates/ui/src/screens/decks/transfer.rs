use std::{
    cmp::Reverse,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, PoisonError},
    thread,
};

use ranki_core::Store;
use ranki_format::backup::data_dir;
use ranki_format::csv::{self, Csv, HtmlMode};
use ranki_format::shared::{PackageState, package_state, record_link};
use ranki_model::{Deck, Id, NewNote, NoteModel};
use rune::{
    Cursor, El, FileDialogOptions, ScrollSpec, TextStyle, Tx, col, row, text,
};
use rune_kit as kit;

use crate::app::{State as AppState, ToastKind};
use crate::components::{self, Tone};
use crate::icons;
use crate::save;
use crate::theme::{self, Bordered, Pad, Space, TEXT_CAPTION, TEXT_LABEL};

use super::state_colors;

use super::state::{ArchiveJob, ArchiveResult, CsvImport, Export, Import};

struct ImportReportJob<'a> {
    state: Option<PackageState>,
    collection: &'a Path,
    path: &'a Path,
    name: &'a str,
}
impl ImportReportJob<'_> {
    fn message(&self, report: &ranki_format::ImportReport) -> String {
        if let Some(read) = self.state
            && let Err(error) = record_link(self.collection, self.path, read)
        {
            eprintln!("ranki: shared: {error}");
        }
        format!(
            "Imported {} notes, {} cards, {} media from {}",
            report.notes, report.cards, report.media, self.name
        )
    }
}
fn run_archive(job: ArchiveJob) -> ArchiveResult {
    match job {
        ArchiveJob::Import {
            path,
            collection,
            media_dir,
            name,
            state,
            options,
        } => {
            let source =
                ranki_format::CollectionFiles::new(&collection, &media_dir);
            let context = ImportReportJob {
                state,
                collection: &collection,
                path: &path,
                name: &name,
            };
            let result =
                ranki_format::import_apkg_with_options(options, &path, &source)
                    .map(|report| context.message(&report))
                    .map_err(|error| error.to_string());
            ArchiveResult::Import { name, result }
        }
        ArchiveJob::Export {
            file,
            collection,
            media_dir,
            name,
            id,
            options,
        } => {
            let source =
                ranki_format::CollectionFiles::new(&collection, &media_dir);
            let exported =
                save::write_package(&file, &collection, |destination| {
                    ranki_format::DeckExportOptions::new(options, id)
                        .export(&source, destination)
                        .map_err(|error| error.to_string())
                });
            let result = exported
                .map(|()| {
                    format!("Exported {name} to {}", save::describe(&file))
                })
                .map_err(|error| format!("Could not export {name}: {error}"));
            ArchiveResult::Export { result }
        }
        ArchiveJob::ImportCsv {
            collection,
            notes,
            name,
        } => {
            let result = write_notes(&collection, &notes);
            ArchiveResult::ImportCsv { name, result }
        }
    }
}
pub(super) fn spawn_archive(state: &mut AppState, job: ArchiveJob) {
    let is_import = matches!(
        &job,
        ArchiveJob::Import { .. } | ArchiveJob::ImportCsv { .. }
    );
    let slot = Arc::clone(&state.decks_ui.job_result);
    state.decks_ui.archive_jobs = state.decks_ui.archive_jobs.saturating_add(1);
    let spawned = thread::Builder::new()
        .name(String::from("ranki-apkg"))
        .spawn(move || {
            let result = run_archive(job);
            slot.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push_back(result);
        });
    if let Err(error) = spawned {
        state.decks_ui.archive_jobs =
            state.decks_ui.archive_jobs.saturating_sub(1);
        if is_import {
            state.set_import_running(false);
        }
        state.toast(
            ToastKind::Error,
            format!("Could not start package job: {error}"),
        );
    }
}
pub(super) const fn open_export(state: &mut AppState, id: Id) {
    state.decks_ui.export = Some(Export::new(id));
}
pub(super) fn export_dialog(
    state: &AppState,
    kit: &kit::Kit,
    layer: &mut Vec<El>,
) {
    let Some(export) = state.decks_ui.export else {
        return;
    };
    let style = state_colors(state);
    let body = col()
        .w_full()
        .pad(Space::SECTION)
        .pad_t(Space::NONE)
        .gap_by(Space::BLOCK)
        .child(components::toggle_row(components::ToggleRow {
            kit,
            key: String::from("deck-export-scheduling"),
            label: "Include scheduling information",
            label_el: text("Include scheduling information")
                .font(TEXT_LABEL)
                .color(style.colors.text)
                .wrap(),
            help: "Keeps each card's due date and review history. Off starts the cards fresh in Anki.",
            on: export.options.scheduling(),
            toggle: Box::new(|state: &mut AppState, _tx: &mut Tx| {
                if let Some(export) = state.decks_ui.export.as_mut() {
                    export.options.toggle_scheduling();
                }
            }),
        }))
        .child(components::toggle_row(components::ToggleRow {
            kit,
            key: String::from("deck-export-media"),
            label: "Include media",
            label_el: text("Include media")
                .font(TEXT_LABEL)
                .color(style.colors.text)
                .wrap(),
            help: "Adds the images and sounds the cards use.",
            on: export.options.media(),
            toggle: Box::new(|state: &mut AppState, _tx: &mut Tx| {
                if let Some(export) = state.decks_ui.export.as_mut() {
                    export.options.toggle_media();
                }
            }),
        }))
        .child(
            row().w_full().justify_end().child(
                components::Button::new(
                    style,
                    Tone::Primary,
                    &icons::ARCHIVE,
                )
                .build::<AppState>("Export")
                .key("deck-export-submit")
                .on_press_tx(choose_destination),
            ),
        );
    kit::Dialog::new("deck-export", "Export deck")
        .preserve_focus_on_body_press(false)
        .width(420.0)
        .fit()
        .open(true)
        .on_close(|state: &mut AppState| state.decks_ui.export = None)
        .child(body)
        .build(kit, layer);
}
fn choose_destination(state: &mut AppState, tx: &mut Tx) {
    if state.import_running() {
        state.toast(
            ToastKind::Error,
            "An import is running. Wait for it to finish.",
        );
        return;
    }
    let Some(export) = state.decks_ui.export else {
        return;
    };
    let Some(deck) = state.decks.iter().find(|deck| deck.id == export.deck)
    else {
        state.decks_ui.export = None;
        state.toast(ToastKind::Error, "That deck no longer exists.");
        return;
    };
    let name = deck.name.clone();
    let collection = state.options.paths.collection.clone();
    let media_dir = state.options.paths.media_dir.clone();
    let options = package_options(export);
    let picker = FileDialogOptions {
        title: String::from("Export deck"),
        directory: Some(data_dir(&collection).to_path_buf()),
        file_name: Some(export_file_name(&name)),
        ..FileDialogOptions::default()
    };
    tx.pick_save_file(picker, move |state: &mut AppState, result, _tx| {
        let file = match result {
            Ok(Some(file)) => file,
            Ok(None) => return,
            Err(error) => {
                state.toast(
                    ToastKind::Error,
                    format!("Could not choose export path: {error}"),
                );
                return;
            }
        };
        state.decks_ui.export = None;
        state.toast(ToastKind::Success, format!("Exporting {name}..."));
        spawn_archive(
            state,
            ArchiveJob::Export {
                file,
                collection,
                media_dir,
                name,
                id: export.deck,
                options,
            },
        );
    });
}
fn package_options(export: Export) -> ranki_format::ExportOptions {
    ranki_format::ExportOptions {
        with_scheduling: export.options.scheduling(),
        with_media: export.options.media(),
        ..ranki_format::ExportOptions::default()
    }
}
pub fn seed_scene(state: &mut AppState) {
    let selected = state
        .decks
        .iter()
        .find(|deck| deck.name != "Default")
        .or_else(|| state.decks.first());
    if let Some(deck) = selected {
        state.decks_ui.export = Some(Export::new(deck.id));
    }
}
fn export_file_name(deck_name: &str) -> String {
    let safe = deck_name
        .trim()
        .replace("::", " - ")
        .chars()
        .map(|character| {
            if character.is_alphanumeric()
                || matches!(character, ' ' | '-' | '_' | '.')
            {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    let stem = safe
        .trim_matches(|character| matches!(character, '.' | ' ' | '-' | '_'));
    if stem.is_empty() {
        String::from("deck.apkg")
    } else {
        format!("{stem}.apkg")
    }
}
pub(super) fn import_deck(state: &mut AppState, tx: &mut Tx) {
    if state.import_running() {
        state.toast(
            ToastKind::Error,
            "An import is already running. Wait for it to finish.",
        );
        return;
    }
    let options = FileDialogOptions {
        title: String::from("Import deck"),
        ..FileDialogOptions::default()
    }
    .filter(
        "Deck or spreadsheet",
        &["apkg", "colpkg", "csv", "tsv", "txt"],
    );
    tx.pick_file(options, move |state: &mut AppState, result, _tx| {
        let handle = match result {
            Ok(Some(handle)) => handle,
            Ok(None) => return,
            Err(error) => {
                state.toast(
                    ToastKind::Error,
                    format!("Could not choose package: {error}"),
                );
                return;
            }
        };
        let Some(path) = handle.path().map(Path::to_path_buf) else {
            state.toast(
                ToastKind::Error,
                "Could not choose package: no local path",
            );
            return;
        };
        if is_csv(&path) {
            open(state, &path);
            return;
        }
        if !is_anki_package(&path) {
            state.toast(
                ToastKind::Error,
                format!("Not an Anki package or text file: {}", path.display()),
            );
            return;
        }
        let kind = ranki_format::detect_package_kind(&path).ok();
        if !merges(kind, &path) {
            state.toast(
                ToastKind::Error,
                "A .colpkg replaces the whole collection. Restore it from the command line instead.",
            );
            return;
        }
        state.decks_ui.import = Some(Import::new(path));
    });
}
pub(super) fn import_dialog(
    state: &AppState,
    kit: &kit::Kit,
    layer: &mut Vec<El>,
) {
    let Some(import) = state.decks_ui.import.as_ref() else {
        return;
    };
    let style = state_colors(state);
    let name = import.path.file_name().map_or_else(
        || import.path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let body = col()
        .w_full()
        .pad(Space::SECTION)
        .pad_t(Space::NONE)
        .gap_by(Space::BLOCK)
        .child(
            text(name)
                .font(TEXT_CAPTION)
                .color(style.colors.subtext)
                .wrap_anywhere(),
        )
        .child(components::toggle_row(components::ToggleRow {
            kit,
            key: String::from("deck-import-scheduling"),
            label: "Include scheduling information",
            label_el: text("Include scheduling information")
                .font(TEXT_LABEL)
                .color(style.colors.text)
                .wrap(),
            help: "Keeps each card's due date and review history from the package. Off starts the cards fresh.",
            on: import.options.scheduling(),
            toggle: Box::new(|state: &mut AppState, _tx: &mut Tx| {
                if let Some(import) = state.decks_ui.import.as_mut() {
                    import.options.toggle_scheduling();
                }
            }),
        }))
        .child(components::toggle_row(components::ToggleRow {
            kit,
            key: String::from("deck-import-media"),
            label: "Include media",
            label_el: text("Include media")
                .font(TEXT_LABEL)
                .color(style.colors.text)
                .wrap(),
            help: "Copies the images and sounds the cards use.",
            on: import.options.media(),
            toggle: Box::new(|state: &mut AppState, _tx: &mut Tx| {
                if let Some(import) = state.decks_ui.import.as_mut() {
                    import.options.toggle_media();
                }
            }),
        }))
        .child(
            row().w_full().justify_end().child(
                components::Button::new(
                    style,
                    Tone::Primary,
                    &icons::UPLOAD,
                )
                .build::<AppState>("Import")
                .key("deck-import-submit")
                .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                    start_import(state);
                }),
            ),
        );
    kit::Dialog::new("deck-import", "Import deck")
        .preserve_focus_on_body_press(false)
        .width(420.0)
        .fit()
        .open(true)
        .on_close(|state: &mut AppState| state.decks_ui.import = None)
        .child(body)
        .build(kit, layer);
}
fn start_import(state: &mut AppState) {
    let Some(import) = state.decks_ui.import.take() else {
        return;
    };
    let name = import.path.display().to_string();
    let collection = state.options.paths.collection.clone();
    let media_dir = state.options.paths.media_dir.clone();
    let options = import_options(&import);
    let state_before = package_state(&import.path);
    state.set_import_running(true);
    state.toast(ToastKind::Success, format!("Importing {name}..."));
    spawn_archive(
        state,
        ArchiveJob::Import {
            state: state_before,
            path: import.path,
            collection,
            media_dir,
            name,
            options,
        },
    );
}
fn import_options(import: &Import) -> ranki_format::ImportOptions {
    ranki_format::ImportOptions {
        with_scheduling: import.options.scheduling(),
        with_media: import.options.media(),
        ..ranki_format::ImportOptions::default()
    }
}
pub fn seed_import(state: &mut AppState) {
    state.decks_ui.import = Some(Import::new(PathBuf::from("shared.apkg")));
}
fn merges(kind: Option<ranki_format::PackageKind>, path: &Path) -> bool {
    match kind {
        Some(ranki_format::PackageKind::Apkg) => true,
        Some(ranki_format::PackageKind::Colpkg) => false,
        Some(ranki_format::PackageKind::Unknown) | None => !path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("colpkg")),
    }
}
fn is_csv(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("csv")
                || extension.eq_ignore_ascii_case("tsv")
                || extension.eq_ignore_ascii_case("txt")
        })
}
fn is_anki_package(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("apkg")
                || extension.eq_ignore_ascii_case("colpkg")
        })
}
#[cfg(test)]
mod tests {
    use super::merges;
    use std::path::Path;
    #[test]
    fn an_unmarked_colpkg_is_refused_like_a_marked_one() {
        use ranki_format::PackageKind;
        let colpkg = Path::new("backup.colpkg");
        assert!(!merges(Some(PackageKind::Colpkg), colpkg));
        assert!(!merges(Some(PackageKind::Unknown), colpkg));
        assert!(!merges(None, colpkg));
        let apkg = Path::new("shared.apkg");
        assert!(merges(Some(PackageKind::Apkg), apkg));
        assert!(merges(Some(PackageKind::Unknown), apkg));
    }
}

const PREVIEW_ROWS: usize = 3;
pub(super) fn open(state: &mut AppState, path: &Path) {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not read {}: {error}", path.display()),
            );
            return;
        }
    };
    let mut csv = match csv::parse(&bytes) {
        Ok(csv) => csv,
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not read {} as CSV: {error}", path.display()),
            );
            return;
        }
    };
    let named_model = csv.directives.notetype.as_ref().and_then(|name| {
        state
            .models
            .iter()
            .find(|model| model.name.eq_ignore_ascii_case(name))
    });
    let Some(model) = named_model
        .cloned()
        .or_else(|| matching_model(&state.models, &csv.header).cloned())
    else {
        state.toast(
            ToastKind::Error,
            "Add a note type before importing a spreadsheet.",
        );
        return;
    };
    if csv.has_header && !header_matches_fields(&csv.header, &model.fields) {
        let mut first = csv.header.clone();
        if csv.directives.html == HtmlMode::Escape {
            escape_header(&mut first);
        }
        csv.header = vec![String::new(); first.len()];
        csv.rows.insert(0, first);
        csv.has_header = false;
        if csv.directives.tags_column.inferred_from_header() {
            csv.directives.tags_column =
                csv.directives.tags_column.clear_header_inference();
        }
    }
    let named_deck = csv.directives.deck.as_ref().and_then(|name| {
        state
            .decks
            .iter()
            .find(|deck| deck.name.eq_ignore_ascii_case(name))
    });
    let candidate = named_deck
        .map(|deck| deck.id)
        .or_else(|| {
            state
                .selected
                .filter(|id| state.decks.iter().any(|deck| deck.id == *id))
        })
        .or_else(|| state.decks.first().map(|deck| deck.id));
    let Some(deck_id) = candidate else {
        state.toast(
            ToastKind::Error,
            "Create a deck before importing a spreadsheet.",
        );
        return;
    };
    let mapping = csv::initial_mapping(&csv.header, &model.fields);
    state.decks_ui.csv = Some(CsvImport {
        path: path.to_path_buf(),
        csv,
        deck_id,
        model_id: model.id,
        mapping,
    });
}
fn escape_header(fields: &mut [String]) {
    for field in fields {
        csv::escape_plain_text(field);
    }
}
fn header_matches_fields(header: &[String], fields: &[String]) -> bool {
    header.iter().any(|name| {
        fields
            .iter()
            .any(|field| name.trim().eq_ignore_ascii_case(field.trim()))
    })
}
fn field_in_header(field: &str, header: &[String]) -> bool {
    header
        .iter()
        .any(|name| name.trim().eq_ignore_ascii_case(field.trim()))
}
fn matching_model<'a>(
    models: &'a [NoteModel],
    header: &[String],
) -> Option<&'a NoteModel> {
    models
        .iter()
        .enumerate()
        .max_by_key(|(index, model)| {
            let matches = model
                .fields
                .iter()
                .filter(|field| field_in_header(field, header))
                .count();
            (matches, Reverse(*index))
        })
        .map(|(_, model)| model)
}
pub fn seed_csv_scene(state: &mut AppState) {
    let Ok(csv) = csv::parse(
        b"Front,Back\nCasa,House\nPerro,Dog\nGato,Cat\nLa ventana,The window\n",
    ) else {
        return;
    };
    let Some(model) = state.models.first() else {
        return;
    };
    let Some(deck) = state.decks.first() else {
        return;
    };
    let mapping = csv::initial_mapping(&csv.header, &model.fields);
    state.decks_ui.csv = Some(CsvImport {
        path: PathBuf::from("spanish.csv"),
        csv,
        deck_id: deck.id,
        model_id: model.id,
        mapping,
    });
}
const fn choose_deck(state: &mut AppState, id: Id) {
    if let Some(import) = state.decks_ui.csv.as_mut() {
        import.deck_id = id;
    }
}
fn choose_model(state: &mut AppState, model: &NoteModel) {
    let fields = model.fields.clone();
    let model_id = model.id;
    if let Some(import) = state.decks_ui.csv.as_mut() {
        import.model_id = model_id;
        import.mapping = csv::initial_mapping(&import.csv.header, &fields);
    }
}
fn choose_column(state: &mut AppState, field: usize, column: usize) {
    if let Some(import) = state.decks_ui.csv.as_mut()
        && let Some(slot) = import.mapping.get_mut(field)
    {
        *slot = Some(column);
    }
}
fn close(state: &mut AppState) {
    state.decks_ui.csv = None;
}
fn blocking(state: &AppState, import: &CsvImport) -> Option<String> {
    if !state.decks.iter().any(|deck| deck.id == import.deck_id) {
        return Some(String::from("Choose a deck"));
    }
    let Some(model) = state
        .models
        .iter()
        .find(|model| model.id == import.model_id)
    else {
        return Some(String::from("Choose a note type"));
    };
    csv::validate_mapping(
        &model.fields,
        &import.mapping,
        import.csv.header.len(),
    )
    .err()
    .map(|error| error.to_string())
}
fn row_note(
    state: &AppState,
    import: &CsvImport,
    columns: &[String],
) -> NewNote {
    let deck_id = import
        .csv
        .directives
        .deck_column
        .and_then(|column| columns.get(column))
        .and_then(|name| {
            state
                .decks
                .iter()
                .find(|deck| deck.name.eq_ignore_ascii_case(name.trim()))
                .map(|deck| deck.id)
        })
        .unwrap_or(import.deck_id);
    let row_model = import
        .csv
        .directives
        .notetype_column
        .and_then(|column| columns.get(column))
        .and_then(|name| {
            state
                .models
                .iter()
                .find(|model| model.name.eq_ignore_ascii_case(name.trim()))
        });
    let (model_id, fields) = match row_model {
        Some(model) if model.id != import.model_id => {
            let mapping =
                csv::initial_mapping(&import.csv.header, &model.fields);
            (model.id, csv::row_fields(columns, &mapping))
        }
        _ => (import.model_id, csv::row_fields(columns, &import.mapping)),
    };
    NewNote {
        model_id,
        deck_id,
        fields,
        tags: csv::row_tags(&import.csv, columns),
    }
}
fn submit(state: &mut AppState) {
    if state.import_running() {
        state.toast(
            ToastKind::Error,
            "An import is already running. Wait for it to finish.",
        );
        return;
    }
    let Some(import) = state.decks_ui.csv.as_ref() else {
        return;
    };
    if let Some(reason) = blocking(state, import) {
        state.toast(ToastKind::Error, reason);
        return;
    }
    if import.csv.rows.is_empty() {
        state.toast(ToastKind::Error, "The file has no rows to import.");
        return;
    }
    let notes = import
        .csv
        .rows
        .iter()
        .map(|columns| row_note(state, import, columns))
        .collect::<Vec<_>>();
    let name = import.path.display().to_string();
    let collection = state.options.paths.collection.clone();
    state.set_import_running(true);
    state.decks_ui.csv = None;
    state.toast(ToastKind::Success, format!("Importing {name}..."));
    spawn_archive(
        state,
        ArchiveJob::ImportCsv {
            collection,
            notes,
            name,
        },
    );
}
pub(super) fn write_notes(
    collection: &Path,
    notes: &[NewNote],
) -> Result<String, String> {
    let mut store = ranki_storage::Collection::open(collection)
        .map_err(|error| format!("Could not open the collection: {error}"))?;
    let mut stored = 0usize;
    let mut cards = 0usize;
    let mut skipped = 0usize;
    for note in notes {
        match store.add_note(note) {
            Ok(ids) => {
                stored = stored.saturating_add(1);
                cards = cards.saturating_add(ids.len());
            }
            Err(error) if is_row_problem(&error) => {
                skipped = skipped.saturating_add(1);
            }
            Err(error) => {
                return Err(format!(
                    "row {} failed: {error}",
                    stored.saturating_add(skipped).saturating_add(1)
                ));
            }
        }
    }
    if stored == 0 {
        return Err(format!(
            "nothing was imported: skipped {}",
            theme::counted(skipped, "row")
        ));
    }
    let mut message = format!(
        "Imported {}, {}",
        theme::counted(stored, "note"),
        theme::counted(cards, "card")
    );
    if skipped > 0 {
        message =
            format!("{message}, skipped {}", theme::counted(skipped, "row"));
    }
    Ok(message)
}
fn is_row_problem(error: &ranki_model::StoreError) -> bool {
    if let ranki_model::StoreError::InvalidData(message) = error {
        message.eq_ignore_ascii_case("duplicate")
            || message.eq_ignore_ascii_case("empty question")
    } else {
        false
    }
}
struct CsvImportView<'a> {
    state: &'a AppState,
    import: &'a CsvImport,
    colors: theme::Palette,
}
impl CsvImportView<'_> {
    fn fields_section(&self, model: &NoteModel) -> El {
        let mut fields = col().w_full().gap_by(Space::RELATED);
        for (index, field) in model.fields.iter().enumerate() {
            fields = fields.child(
                row()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap_by(Space::RELATED)
                    .child(
                        text(field.clone())
                            .font(TEXT_LABEL)
                            .color(self.colors.text)
                            .w(112.0),
                    )
                    .child(self.column_chips(index)),
            );
        }
        fields
    }
}
fn dialog_footer(style: theme::Style) -> El {
    row()
        .w_full()
        .justify_end()
        .gap_by(Space::RELATED)
        .pad_x(Space::SECTION)
        .pad_b(Space::SECTION)
        .child(
            components::Button::new(style, Tone::Primary, &icons::UPLOAD)
                .build::<AppState>("Import")
                .key("csv-import-submit")
                .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                    submit(state);
                }),
        )
}
pub(super) fn dialog(state: &AppState, kit: &kit::Kit, layer: &mut Vec<El>) {
    let Some(import) = state.decks_ui.csv.as_ref() else {
        return;
    };
    let colors = state.colors();
    let view = CsvImportView {
        state,
        import,
        colors,
    };
    let width = (state.width - 32.0).clamp(0.0, 560.0);
    let mut content = col()
        .w_full()
        .gap_by(Space::BLOCK)
        .pad_x(Space::SECTION)
        .pad_b(Space::BLOCK)
        .child(
            text(format!(
                "{}: {} rows, {} separated{}",
                file_name(&import.path),
                import.csv.rows.len(),
                delimiter_name(import.csv.delimiter),
                mode_suffix(&import.csv),
            ))
            .font(TEXT_CAPTION)
            .color(colors.subtext)
            .wrap(),
        )
        .child(section(colors, "Deck", view.deck_chips()))
        .child(section(colors, "Note type", view.model_chips()))
        .child(section(colors, "Preview", view.preview()));
    if let Some(model) = state
        .models
        .iter()
        .find(|model| model.id == import.model_id)
    {
        let fields = view.fields_section(model);
        content = content.child(section(colors, "Fields", fields));
    }
    if let Some(reason) = blocking(state, import) {
        content = content.child(
            text(reason)
                .key("csv-import-error")
                .font(TEXT_CAPTION)
                .color(colors.red)
                .wrap_anywhere(),
        );
    }
    let scroll = kit::ScrollBar::scroll_bar(
        col()
            .key("csv-import-scroll")
            .w_full()
            .shrink()
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(content),
        kit,
    )
    .shrink()
    .min_h(0.0);
    let footer = dialog_footer(state_colors(state));
    let mut built = Vec::new();
    kit::Dialog::new("csv-import", "Import CSV")
        .preserve_focus_on_body_press(false)
        .width(width)
        .fit()
        .open(true)
        .on_close(close)
        .child(scroll)
        .child(footer)
        .build(kit, &mut built);
    let inset = if theme::is_mobile_width(state.width) {
        Space::nearest(theme::MOBILE_NAV_HEIGHT)
    } else {
        Space::NONE
    };
    layer.extend(components::pad_layer_bottom(built, inset, 16.0));
}
fn section(colors: theme::Palette, label: &'static str, body: El) -> El {
    col()
        .w_full()
        .gap_by(Space::GROUP)
        .child(
            text(label)
                .font(TEXT_CAPTION)
                .color(colors.subtext)
                .text_case(rune::TextCase::Uppercase),
        )
        .child(body)
}
#[derive(Clone, Copy)]
enum CsvChipChoice {
    Deck,
    Model,
    Field(usize),
}
impl CsvChipChoice {
    fn prefix(self) -> String {
        match self {
            Self::Deck => String::from("csv-deck"),
            Self::Model => String::from("csv-model"),
            Self::Field(field) => format!("csv-map-{field}"),
        }
    }
    fn pick(self, state: &mut AppState, index: usize) {
        match self {
            Self::Deck => pick_deck_chip(state, index),
            Self::Model => pick_model_chip(state, index),
            Self::Field(field) => choose_column(state, field, index),
        }
    }
}
fn pick_deck_chip(state: &mut AppState, index: usize) {
    if let Some(id) = state.decks.get(index).map(|deck| deck.id) {
        choose_deck(state, id);
    }
}
fn pick_model_chip(state: &mut AppState, index: usize) {
    let Some(model) = state.models.get(index).cloned() else {
        return;
    };
    choose_model(state, &model);
}
impl CsvImportView<'_> {
    fn deck_chips(&self) -> El {
        let options = self
            .state
            .decks
            .iter()
            .map(|deck| (deck_label(deck), deck.id == self.import.deck_id))
            .collect::<Vec<_>>();
        render_chips(CsvChipChoice::Deck, &options, self.colors)
    }
    fn model_chips(&self) -> El {
        let options = self
            .state
            .models
            .iter()
            .map(|model| (model.name.clone(), model.id == self.import.model_id))
            .collect::<Vec<_>>();
        render_chips(CsvChipChoice::Model, &options, self.colors)
    }
    fn column_chips(&self, field: usize) -> El {
        let selected = self.import.mapping.get(field).copied().flatten();
        let options = (0..self.import.csv.header.len())
            .map(|column| {
                (
                    self.import.csv.column_label(column),
                    selected == Some(column),
                )
            })
            .collect::<Vec<_>>();
        render_chips(CsvChipChoice::Field(field), &options, self.colors)
    }
}
fn render_chips(
    target: CsvChipChoice,
    options: &[(String, bool)],
    colors: theme::Palette,
) -> El {
    let prefix = target.prefix();
    let mut group = row().w_full().flex_wrap().gap_by(Space::GROUP);
    for (index, (label, picked)) in options.iter().enumerate() {
        let ink = if *picked { colors.crust } else { colors.text };
        group = group.child(
            row()
                .key(format!("{prefix}-{index}"))
                .role("button")
                .label(label.clone())
                .checked(*picked)
                .focusable(true)
                .h(44.0)
                .min_w(0.0)
                .shrink()
                .pad_x(Space::RELATED)
                .rounded(theme::Rounding::Chip)
                .items_center()
                .justify_center()
                .cursor(Cursor::Pointer)
                .fill(if *picked {
                    colors.mauve
                } else {
                    colors.surface0
                })
                .focus_ring(2.0, 2.0, colors.mauve)
                .on_press_tx(move |state: &mut AppState, _tx: &mut Tx| {
                    target.pick(state, index);
                })
                .child(
                    text(label.clone())
                        .font(TextStyle::new(13.0, 500.0))
                        .color(ink)
                        .min_w(0.0)
                        .truncate()
                        .help_when_truncated(label.clone()),
                ),
        );
    }
    group
}
#[derive(Clone, Copy)]
enum PreviewLine {
    Header,
    Row(usize),
}
impl PreviewLine {
    const fn row_index(self) -> usize {
        match self {
            Self::Header => 0,
            Self::Row(index) => index.saturating_add(1),
        }
    }
    const fn ink(self, colors: theme::Palette) -> rune::Color {
        match self {
            Self::Header => colors.text,
            Self::Row(_) => colors.subtext,
        }
    }
}
impl CsvImportView<'_> {
    fn preview(&self) -> El {
        let columns = self.import.csv.header.len();
        let mut grid =
            col().w_full().equal_columns(columns).gap_by(Space::GROUP);
        grid = grid.children(
            self.preview_cells(&self.import.csv.header, PreviewLine::Header),
        );
        for (index, columns_row) in
            self.import.csv.rows.iter().take(PREVIEW_ROWS).enumerate()
        {
            grid = grid.children(
                self.preview_cells(columns_row, PreviewLine::Row(index)),
            );
        }
        col().w_full().gap_by(Space::GROUP).child(
            grid.pad_t(Space::INLINE)
                .pad_b(Space::INLINE)
                .rim_on(theme::Edge::TopAndBottom, self.colors.surface0)
                .border_layout(),
        )
    }
    fn preview_cells(&self, cells: &[String], line: PreviewLine) -> Vec<El> {
        let columns = self.import.csv.header.len();
        let ink = line.ink(self.colors);
        let row_index = line.row_index();
        (0..columns)
            .map(|column| {
                text(cells.get(column).cloned().unwrap_or_default())
                    .key(format!("csv-preview-{row_index}-{column}"))
                    .font(TEXT_CAPTION)
                    .color(ink)
                    .wrap_anywhere()
                    .w_full()
                    .min_w(0.0)
            })
            .collect()
    }
}
fn deck_label(deck: &Deck) -> String {
    deck.name.replace("::", " / ")
}
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}
fn mode_suffix(csv: &Csv) -> String {
    let mut suffix = String::new();
    if csv.directives.named_columns {
        suffix.push_str(", columns from file");
    } else if !csv.has_header {
        suffix.push_str(", no header row");
    }
    match csv.directives.html {
        HtmlMode::Escape => suffix.push_str(", plain text escaped"),
        HtmlMode::Html => suffix.push_str(", html"),
        HtmlMode::Plain => {}
    }
    if !csv.directives.tags.is_empty()
        || csv.directives.tags_column.index().is_some()
    {
        suffix.push_str(", tags from file");
    }
    if csv.directives.deck.is_some() {
        suffix.push_str(", deck from file");
    }
    if csv.directives.deck_column.is_some() {
        suffix.push_str(", deck per row");
    }
    if csv.directives.notetype.is_some() {
        suffix.push_str(", note type from file");
    }
    if csv.directives.notetype_column.is_some() {
        suffix.push_str(", note type per row");
    }
    suffix
}
const fn delimiter_name(delimiter: char) -> &'static str {
    match delimiter {
        ',' => "comma",
        ';' => "semicolon",
        '\t' => "tab",
        ' ' => "space",
        _ => "pipe",
    }
}
#[cfg(test)]
mod csv_tests {
    use super::write_notes;
    use crate::app::{Startup, State};
    use ranki_core::Store;
    use ranki_format::csv;
    use ranki_model::NewNote;
    use std::sync::Arc;
    fn launched() -> (tempfile::TempDir, State, ranki_model::Id) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("collection.anki2");
        let mut store = ranki_storage::Collection::create(&path).unwrap();
        let deck = store.create_deck("Spanish").unwrap();
        let options = crate::Options {
            paths: ranki_model::DataPaths::new(dir.path()),
            ..crate::Options::default()
        };
        let mut state = State::launch(Startup::new(
            Box::new(store),
            options,
            Arc::new(|_| Ok(())),
        ));
        state.selected = Some(deck.id);
        (dir, state, deck.id)
    }
    fn notes_from(csv: &csv::Csv, deck: ranki_model::Id) -> Vec<NewNote> {
        let model = ranki_model::DEFAULT_MODEL_ID;
        csv.rows
            .iter()
            .map(|columns| NewNote {
                model_id: model,
                deck_id: deck,
                fields: csv::row_fields(columns, &[Some(0), Some(1)]),
                tags: Vec::new(),
            })
            .collect()
    }
    #[test]
    fn the_import_writes_notes_and_their_cards_into_the_chosen_deck() {
        let (dir, state, deck) = launched();
        let csv =
            csv::parse(b"Front,Back\n\"uno, one\",one\ndos,two\n").unwrap();
        let notes = notes_from(&csv, deck);
        let message =
            write_notes(&state.options.paths.collection, &notes).unwrap();
        assert_eq!(message, "Imported 2 notes, 2 cards");
        let store =
            ranki_storage::Collection::open(&state.options.paths.collection)
                .unwrap();
        assert_eq!(store.stats(Some(deck), 0).unwrap().total_cards, 2);
        assert!(dir.path().join("collection.anki2").is_file());
        {
            use super::open;
            use super::row_note;
            use std::fs;
            let (dir, mut state, deck) = launched();
            let tagged = dir.path().join("tagged.txt");
            fs::write(
                &tagged,
                "#separator:tab\n#html:false\n#tags:spanish verbs\nFront\tBack\ngato\t<d>cat</d>\n",
            )
            .unwrap();
            open(&mut state, &tagged);
            let import = state.decks_ui.csv.as_ref().unwrap();
            assert!(import.csv.has_header);
            assert_eq!(import.csv.directives.html, csv::HtmlMode::Escape);
            let note = row_note(&state, import, &import.csv.rows[0].clone());
            assert_eq!(note.tags, ["spanish", "verbs"]);
            assert_eq!(note.fields[0], "gato");
            assert_eq!(note.fields[1], "&lt;d&gt;cat&lt;/d&gt;");
            let plain = dir.path().join("plain.csv");
            fs::write(&plain, "perro,dog\npez,fish\n").unwrap();
            open(&mut state, &plain);
            let import = state.decks_ui.csv.as_ref().unwrap();
            assert!(!import.csv.has_header);
            assert_eq!(import.csv.rows.len(), 2);
            let notes: Vec<NewNote> = import
                .csv
                .rows
                .iter()
                .map(|columns| row_note(&state, import, columns))
                .collect();
            let message =
                write_notes(&state.options.paths.collection, &notes).unwrap();
            assert_eq!(message, "Imported 2 notes, 2 cards");
            let store = ranki_storage::Collection::open(
                &state.options.paths.collection,
            )
            .unwrap();
            assert_eq!(store.stats(Some(deck), 0).unwrap().total_cards, 2);
            let card_id = store.find_cards("perro").unwrap()[0];
            let card = store.card(card_id).unwrap().unwrap();
            let saved = store.note(card.note_id).unwrap().unwrap();
            assert_eq!(saved.fields, ["perro", "dog"]);
            let raw = dir.path().join("raw.txt");
            fs::write(&raw, "#html:false\nx<y,plain\n").unwrap();
            open(&mut state, &raw);
            let import = state.decks_ui.csv.as_ref().unwrap();
            assert!(!import.csv.has_header);
            let note = row_note(&state, import, &import.csv.rows[0].clone());
            assert_eq!(note.fields[0], "x&lt;y");
        }
    }
}
