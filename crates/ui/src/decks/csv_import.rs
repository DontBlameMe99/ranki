//! CSV import: preview the rows, choose a deck and note type, map columns.

use std::{
    cmp::Reverse,
    path::{Path, PathBuf},
};

use ranki_format::csv::Csv;
use ranki_model::{Deck, Id, NewNote, NoteModel, Store};
use rune::{Cursor, El, ScrollSpec, TextStyle, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::{State as AppState, ToastKind},
    components::{self, Tone},
    icons,
    theme::{self, Bordered, TEXT_CAPTION, TEXT_LABEL},
};

use super::{archive::spawn_archive, state::ArchiveJob, style::state_colors};
use crate::theme::Pad;
use crate::theme::Space;

/// How many records the preview shows under the header.
const PREVIEW_ROWS: usize = 3;

/// A parsed note file waiting for a deck, a note type, and a column mapping.
pub struct Import {
    pub path: PathBuf,
    pub csv: Csv,
    pub deck_id: Id,
    pub model_id: Id,
    pub mapping: Vec<Option<usize>>,
}

/// Reads the file and opens the import dialog.
pub(super) fn open(state: &mut AppState, path: &Path) {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not read {}: {error}", path.display()),
            );
            return;
        }
    };
    let csv = match ranki_format::csv::parse(&bytes) {
        Ok(csv) => csv,
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not read {} as CSV: {error}", path.display()),
            );
            return;
        }
    };
    let Some(model) = matching_model(&state.models, &csv.header).cloned()
    else {
        state.toast(
            ToastKind::Error,
            "Add a note type before importing a spreadsheet.",
        );
        return;
    };
    let deck_id = state
        .selected
        .filter(|id| state.decks.iter().any(|deck| deck.id == *id))
        .or_else(|| state.decks.first().map(|deck| deck.id));
    let Some(deck_id) = deck_id else {
        state.toast(
            ToastKind::Error,
            "Create a deck before importing a spreadsheet.",
        );
        return;
    };
    let mapping =
        ranki_format::csv::initial_mapping(&csv.header, &model.fields);
    state.decks_ui.csv = Some(Import {
        path: path.to_path_buf(),
        csv,
        deck_id,
        model_id: model.id,
        mapping,
    });
}

/// The note type whose fields match the most header names, preferring the
/// earlier one on a tie.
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
                .filter(|field| {
                    header.iter().any(|name| {
                        name.trim().eq_ignore_ascii_case(field.trim())
                    })
                })
                .count();
            (matches, Reverse(*index))
        })
        .map(|(_, model)| model)
}

/// Seeds the dialog for the headless renderer, without touching the disk.
pub fn seed_scene(state: &mut AppState) {
    let Ok(csv) = ranki_format::csv::parse(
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
    let mapping =
        ranki_format::csv::initial_mapping(&csv.header, &model.fields);
    state.decks_ui.csv = Some(Import {
        path: PathBuf::from("spanish.csv"),
        csv,
        deck_id: deck.id,
        model_id: model.id,
        mapping,
    });
}

fn choose_deck(state: &mut AppState, id: Id) {
    if let Some(import) = state.decks_ui.csv.as_mut() {
        import.deck_id = id;
    }
}

fn choose_model(state: &mut AppState, model: &NoteModel) {
    let fields = model.fields.clone();
    let model_id = model.id;
    if let Some(import) = state.decks_ui.csv.as_mut() {
        import.model_id = model_id;
        import.mapping =
            ranki_format::csv::initial_mapping(&import.csv.header, &fields);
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

/// What keeps the import from running, in the order the dialog checks it.
fn blocking(state: &AppState, import: &Import) -> Option<String> {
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
    ranki_format::csv::validate_mapping(
        &model.fields,
        &import.mapping,
        import.csv.header.len(),
    )
    .err()
    .map(|error| error.to_string())
}

/// Writes the mapped rows into the collection on a worker thread.
fn submit(state: &mut AppState) {
    if state.import_running {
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
        .map(|columns| NewNote {
            model_id: import.model_id,
            deck_id: import.deck_id,
            fields: ranki_format::csv::row_fields(columns, &import.mapping),
            tags: Vec::new(),
        })
        .collect::<Vec<_>>();
    let name = import.path.display().to_string();
    let collection = state.options.paths.collection.clone();
    state.import_running = true;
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

/// Adds every note through the store, so the note type makes the cards.
///
/// A row that stores as a duplicate or without a first field is skipped. Any
/// other failure stops the import and says how far it got.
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
            counted(skipped, "row")
        ));
    }
    let mut message = format!(
        "Imported {}, {}",
        counted(stored, "note"),
        counted(cards, "card")
    );
    if skipped > 0 {
        message = format!("{message}, skipped {}", counted(skipped, "row"));
    }
    Ok(message)
}

/// One count with the word it counts, pluralized.
fn counted(count: usize, word: &str) -> String {
    if count == 1 {
        format!("{count} {word}")
    } else {
        format!("{count} {word}s")
    }
}

fn is_row_problem(error: &ranki_model::StoreError) -> bool {
    match error {
        ranki_model::StoreError::InvalidData(message) => {
            message.eq_ignore_ascii_case("duplicate")
                || message.eq_ignore_ascii_case("empty question")
        }
        _ => false,
    }
}

/// The import dialog, or nothing while it is closed.
pub(super) fn dialog(state: &AppState, kit: &kit::Kit, layer: &mut Vec<El>) {
    let Some(import) = state.decks_ui.csv.as_ref() else {
        return;
    };
    let colors = state.colors();
    let width = (state.width - 32.0).clamp(0.0, 560.0);
    let mut content = col()
        .w_full()
        .gap_by(Space::BLOCK)
        .pad_x(Space::SECTION)
        // A scroll viewport sizes its scrollable height to its last child, so
        // the space above the buttons sits on the content it scrolls.
        .pad_b(Space::BLOCK)
        .child(
            text(format!(
                "{}: {} rows, {} separated",
                file_name(&import.path),
                import.csv.rows.len(),
                delimiter_name(import.csv.delimiter)
            ))
            .font(TEXT_CAPTION)
            .color(colors.subtext)
            .wrap(),
        )
        .child(section(colors, "Deck", deck_chips(state, import, colors)))
        .child(section(
            colors,
            "Note type",
            model_chips(state, import, colors),
        ))
        .child(section(colors, "Preview", preview(import, colors)));
    if let Some(model) = state
        .models
        .iter()
        .find(|model| model.id == import.model_id)
    {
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
                            .color(colors.text)
                            .w(112.0),
                    )
                    .child(column_chips(index, import, colors)),
            );
        }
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

    let style = state_colors(state);
    let footer = row()
        .w_full()
        .justify_end()
        .gap_by(Space::RELATED)
        .pad_x(Space::SECTION)
        .pad_b(Space::SECTION)
        .child(
            components::button(style, Tone::Primary, &icons::UPLOAD, "Import")
                .key("csv-import-submit")
                .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                    submit(state)
                }),
        );
    kit::Dialog::new("csv-import", "Import CSV")
        .width(width)
        .fit()
        .open(true)
        .on_close(close)
        .child(scroll)
        .child(footer)
        .build(kit, layer);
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

fn deck_chips(state: &AppState, import: &Import, colors: theme::Palette) -> El {
    let ids = state.decks.iter().map(|deck| deck.id).collect::<Vec<Id>>();
    let options = state
        .decks
        .iter()
        .map(|deck| (deck_label(deck), deck.id == import.deck_id))
        .collect::<Vec<_>>();
    chips(
        "csv-deck",
        &options,
        move |state: &mut AppState, index, _tx| {
            if let Some(id) = ids.get(index) {
                choose_deck(state, *id);
            }
        },
        colors,
    )
}

fn model_chips(
    state: &AppState,
    import: &Import,
    colors: theme::Palette,
) -> El {
    let models = state.models.clone();
    let options = state
        .models
        .iter()
        .map(|model| (model.name.clone(), model.id == import.model_id))
        .collect::<Vec<_>>();
    chips(
        "csv-model",
        &options,
        move |state: &mut AppState, index, _tx| {
            if let Some(model) = models.get(index) {
                choose_model(state, model);
            }
        },
        colors,
    )
}

fn column_chips(field: usize, import: &Import, colors: theme::Palette) -> El {
    let selected = import.mapping.get(field).copied().flatten();
    let options = (0..import.csv.header.len())
        .map(|column| {
            (import.csv.column_label(column), selected == Some(column))
        })
        .collect::<Vec<_>>();
    chips(
        &format!("csv-map-{field}"),
        &options,
        move |state: &mut AppState, column, _tx| {
            choose_column(state, field, column);
        },
        colors,
    )
}

fn chips(
    prefix: &str,
    options: &[(String, bool)],
    on_pick: impl Fn(&mut AppState, usize, &mut Tx) + Clone + 'static,
    colors: theme::Palette,
) -> El {
    let mut group = row().w_full().flex_wrap().gap_by(Space::GROUP);
    for (index, (label, picked)) in options.iter().enumerate() {
        let pick = on_pick.clone();
        let ink = if *picked { colors.crust } else { colors.text };
        group = group.child(
            row()
                .key(format!("{prefix}-{index}"))
                .role("button")
                .label(label.clone())
                .checked(*picked)
                .focusable(true)
                .h(34.0)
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
                .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                    pick(state, index, tx)
                })
                .child(
                    text(label.clone())
                        .font(TextStyle::new(13.0, 500.0))
                        .color(ink)
                        .min_w(0.0)
                        .truncate(),
                ),
        );
    }
    group
}

fn preview(import: &Import, colors: theme::Palette) -> El {
    let columns = import.csv.header.len();
    let mut grid = col().w_full().equal_columns(columns).gap_by(Space::GROUP);
    grid = grid.children(preview_cells(
        &import.csv.header,
        columns,
        colors.text,
        0,
    ));
    for (index, columns_row) in
        import.csv.rows.iter().take(PREVIEW_ROWS).enumerate()
    {
        grid = grid.children(preview_cells(
            columns_row,
            columns,
            colors.subtext,
            index.saturating_add(1),
        ));
    }
    col().w_full().gap_by(Space::GROUP).child(
        grid.pad_t(Space::INLINE)
            .pad_b(Space::INLINE)
            .rim_on(theme::Edge::TopAndBottom, colors.surface0)
            .border_layout(),
    )
}

fn preview_cells(
    cells: &[String],
    columns: usize,
    ink: rune::Color,
    row_index: usize,
) -> Vec<El> {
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

fn deck_label(deck: &Deck) -> String {
    deck.name.replace("::", " / ")
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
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
mod tests {
    use std::sync::{Arc, Mutex};

    use ranki_model::{NewNote, Store};

    use super::{blocking, matching_model, open, submit, write_notes};
    use crate::app::{Launch, State};

    fn launched() -> (tempfile::TempDir, State, ranki_model::Id) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("collection.anki2");
        let mut store = ranki_storage::Collection::create(&path).unwrap();
        let deck = store.create_deck("Spanish").unwrap();
        let options = crate::Options {
            paths: ranki_model::DataPaths::new(dir.path()),
            ..crate::Options::default()
        };
        let mut state = State::launch(Launch {
            store: Box::new(store),
            options,
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
            shared_update: None,
        });
        state.selected = Some(deck.id);
        (dir, state, deck.id)
    }

    fn write_csv(dir: &tempfile::TempDir, name: &str, body: &str) -> String {
        let path = dir.path().join(name);
        std::fs::write(&path, body).unwrap();
        path.display().to_string()
    }

    fn notes_from(
        csv: &ranki_format::csv::Csv,
        deck: ranki_model::Id,
    ) -> Vec<NewNote> {
        let model = ranki_model::DEFAULT_MODEL_ID;
        csv.rows
            .iter()
            .map(|columns| NewNote {
                model_id: model,
                deck_id: deck,
                fields: ranki_format::csv::row_fields(
                    columns,
                    &[Some(0), Some(1)],
                ),
                tags: Vec::new(),
            })
            .collect()
    }

    #[test]
    fn opening_a_file_maps_the_matching_headers() {
        let (dir, mut state, deck) = launched();
        let path =
            write_csv(&dir, "notes.csv", "Front,Back\nuno,one\ndos,two\n");
        open(&mut state, std::path::Path::new(&path));

        let import = state.decks_ui.csv.as_ref().unwrap();
        assert_eq!(import.deck_id, deck);
        assert_eq!(import.mapping, vec![Some(0), Some(1)]);
        assert_eq!(import.csv.rows.len(), 2);
    }

    #[test]
    fn a_file_without_the_required_columns_blocks_the_import() {
        let (dir, mut state, _deck) = launched();
        let path = write_csv(&dir, "narrow.csv", "Front\nuno\n");
        open(&mut state, std::path::Path::new(&path));

        let import = state.decks_ui.csv.as_ref().unwrap();
        let reason = blocking(&state, import).unwrap();
        assert!(reason.contains("cannot fill Back"), "{reason}");
    }

    #[test]
    fn two_fields_on_one_column_still_block_the_import() {
        let (dir, mut state, _deck) = launched();
        let path = write_csv(&dir, "one.csv", "Only\nuno\n");
        open(&mut state, std::path::Path::new(&path));
        if let Some(import) = state.decks_ui.csv.as_mut() {
            import.mapping = vec![Some(0), Some(0)];
        }

        let import = state.decks_ui.csv.as_ref().unwrap();
        let reason = blocking(&state, import).unwrap();
        assert!(reason.contains("both use column 1"), "{reason}");
    }

    #[test]
    fn opening_a_missing_file_toasts_and_stays_closed() {
        let (_dir, mut state, _deck) = launched();
        open(&mut state, std::path::Path::new("/nonexistent/notes.csv"));
        assert!(state.decks_ui.csv.is_none());
        assert!(
            state
                .toasts
                .iter()
                .any(|toast| toast.text.contains("Could not read")),
        );
    }

    #[test]
    fn submit_closes_the_dialog_and_starts_the_import() {
        let (dir, mut state, _deck) = launched();
        let path =
            write_csv(&dir, "notes.csv", "Front,Back\nuno,one\ndos,two\n");
        open(&mut state, std::path::Path::new(&path));
        submit(&mut state);

        assert!(state.decks_ui.csv.is_none());
        assert!(state.import_running);
        assert!(
            state
                .toasts
                .iter()
                .any(|toast| toast.text.starts_with("Importing")),
        );
    }

    #[test]
    fn a_file_the_mapping_cannot_fill_keeps_the_dialog_open() {
        let (dir, mut state, _deck) = launched();
        let path = write_csv(&dir, "narrow.csv", "Front\nuno\n");
        open(&mut state, std::path::Path::new(&path));
        submit(&mut state);

        assert!(state.decks_ui.csv.is_some());
        assert!(!state.import_running);
    }

    #[test]
    fn the_import_writes_notes_and_their_cards_into_the_chosen_deck() {
        let (dir, state, deck) = launched();
        let csv = ranki_format::csv::parse(
            b"Front,Back\n\"uno, one\",one\ndos,two\n",
        )
        .unwrap();
        let notes = notes_from(&csv, deck);
        let message =
            write_notes(&state.options.paths.collection, &notes).unwrap();
        assert_eq!(message, "Imported 2 notes, 2 cards");

        let store =
            ranki_storage::Collection::open(&state.options.paths.collection)
                .unwrap();
        assert_eq!(store.stats(Some(deck), 0).unwrap().total_cards, 2);
        assert!(dir.path().join("collection.anki2").is_file());
    }

    #[test]
    fn duplicate_and_empty_rows_are_skipped_instead_of_failing_the_import() {
        let (_dir, state, deck) = launched();
        let csv =
            ranki_format::csv::parse(b"Front,Back\nuno,one\nuno,one\n,dos\n")
                .unwrap();
        let notes = notes_from(&csv, deck);
        let message =
            write_notes(&state.options.paths.collection, &notes).unwrap();
        assert!(message.contains("Imported 1 note, 1 card,"), "{message}");
        assert!(message.contains("skipped 2 rows"), "{message}");
    }

    #[test]
    fn a_failed_import_still_catches_the_screen_up() {
        let (_dir, mut state, _deck) = launched();
        state.decks_ui.stale = true;
        *state.decks_ui.job_result.lock().unwrap() =
            Some(super::super::state::ArchiveResult::ImportCsv {
                name: String::from("notes.csv"),
                result: Err(String::from("row 7 failed: disk full")),
            });
        state.import_running = true;

        assert!(super::super::poll(&mut state));
        assert!(!state.import_running);
        assert!(!state.decks_ui.stale, "the deck counts were not refreshed");
        let toast = state.toasts.last().unwrap();
        assert_eq!(toast.kind, crate::app::ToastKind::Error);
        assert_eq!(
            toast.text,
            "Could not import notes.csv: row 7 failed: disk full"
        );
    }

    #[test]
    fn a_finished_import_reloads_the_decks_and_reports_its_counts() {
        let (_dir, mut state, _deck) = launched();
        *state.decks_ui.job_result.lock().unwrap() =
            Some(super::super::state::ArchiveResult::ImportCsv {
                name: String::from("notes.csv"),
                result: Ok(String::from("Imported 2 notes, 2 cards")),
            });
        state.import_running = true;

        assert!(super::super::poll(&mut state));
        assert!(!state.import_running);
        let toast = state.toasts.last().unwrap();
        assert_eq!(toast.kind, crate::app::ToastKind::Success);
        assert_eq!(toast.text, "Imported 2 notes, 2 cards from notes.csv");
    }

    #[test]
    fn a_file_of_only_duplicates_reports_a_failure() {
        let (_dir, state, deck) = launched();
        let csv = ranki_format::csv::parse(b"Front,Back\nuno,one\nuno,one\n")
            .unwrap();
        let notes = notes_from(&csv, deck);
        let message =
            write_notes(&state.options.paths.collection, &notes).unwrap();
        assert_eq!(message, "Imported 1 note, 1 card, skipped 1 row");

        let again = notes_from(&csv, deck);
        let error =
            write_notes(&state.options.paths.collection, &again).unwrap_err();
        assert_eq!(error, "nothing was imported: skipped 2 rows");
    }

    #[test]
    fn the_note_type_with_the_most_matching_headers_wins() {
        let (_dir, state, _deck) = launched();
        let header = vec![String::from("Front"), String::from("Back")];
        let model = matching_model(&state.models, &header).unwrap();
        assert_eq!(
            model.fields,
            vec![String::from("Front"), String::from("Back")]
        );
    }
}
