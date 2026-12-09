//! Note types screen: the entry point, the editor, and the dialogs.

use std::sync::{Arc, Mutex};

use ranki_model::{Id, NewNote, Note, NoteKind, StockModelKind};
use rune::{Color, ElementInfo, Key, Mods};

use super::{
    EPS, Fixture, Rt, STEP, assert_menu_rows, assert_near, by_key, click_key,
    click_key_with, click_label, create_collection, field_box, menu_labels,
    no_save, press, runtime_at, seed, style, text, text_in,
};
use crate::{
    Options,
    app::{Confirmation, Launch, State, UiAction, View, dispatch},
    components::TOOLTIP_DELAY,
    note_types as note_types_ui, theme,
};

/// Opens the screen the way the rail does, and lets the frame settle.
fn open_screen(rt: &mut Rt) {
    rt.update(|state, tx| dispatch(state, UiAction::OpenNoteTypes, tx));
    rt.frame(STEP);
    rt.frame(STEP);
}

/// Scrolls the page until `key` is on screen, then clicks it.
fn click_scrolled(rt: &mut Rt, key: &str) -> Result<(), String> {
    let bottom = rt.state.height - 48.0;
    for _ in 0..40 {
        let (x, y) = rt
            .find(key)
            .ok_or_else(|| format!("no element with key {key}"))?;
        if y > 64.0 && y < bottom {
            break;
        }
        let dy = if y >= bottom { -140.0 } else { 140.0 };
        rt.wheel(x, rt.state.height * 0.5, dy);
        rt.frame(0.05);
    }
    click_key(rt, key)
}

/// Selects everything in the focused field, so the next text replaces it.
fn select_all(rt: &mut Rt) {
    press(
        rt,
        Key::Command('a'),
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
}

fn element_with_text(rt: &Rt, value: &str) -> Option<ElementInfo> {
    rt.elements().into_iter().find(|element| {
        !element.exiting
            && element.role == "text"
            && element.text.as_deref() == Some(value)
    })
}

fn stored(f: &Fixture) -> Vec<ranki_model::NoteModel> {
    f.rt.state.store.models().expect("models")
}

fn stored_names(f: &Fixture) -> Vec<String> {
    stored(f).into_iter().map(|model| model.name).collect()
}

fn first_note(f: &Fixture) -> Result<Note, String> {
    let card =
        f.rt.state
            .store
            .card(f.cards[0])
            .map_err(|error| error.to_string())?
            .ok_or("the seeded card")?;
    f.rt.state
        .store
        .note(card.note_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| String::from("the seeded note"))
}

/// A stored note type `name`, which the screen shows beside the seeded Basic.
fn add_stored_type(f: &mut Fixture, name: &str) -> Result<Id, String> {
    let mut model = StockModelKind::Basic.definition();
    model.name = name.to_owned();
    model.original_stock_kind = None;
    f.rt.state
        .store
        .create_model(&model)
        .map(|stored| stored.id)
        .map_err(|error| error.to_string())
}

/// A phone-shaped window with one seeded note type.
fn phone_seeded() -> Result<(tempfile::TempDir, Rt), String> {
    let (dir, store, _deck, _cards) = create_collection(1)?;
    let mut options = Options::default();
    options.paths.collection = dir.path().join("collection.anki2");
    let state = State::launch(Launch {
        store: Box::new(store),
        options,
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
        shared_update: None,
    });
    let mut rt = runtime_at(state, (390.0, 844.0));
    // The first frame still reads the width the window launched with, so the
    // phone shell only appears on the next ones.
    for _ in 0..4 {
        rt.frame(STEP);
    }
    Ok((dir, rt))
}

/// A phone window at the note types screen.
fn phone_screen() -> Result<(tempfile::TempDir, Rt), String> {
    let (dir, mut rt) = phone_seeded()?;
    open_screen(&mut rt);
    Ok((dir, rt))
}

#[test]
fn the_note_types_screen_opens_from_the_rail() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    click_key(&mut f.rt, "nav-Note types")?;
    f.rt.frame(STEP);

    assert_eq!(f.rt.state.view, View::NoteTypes);
    assert!(
        by_key(&f.rt, "note-types-list").rect[2] > 0.0,
        "the list draws"
    );
    assert!(
        by_key(&f.rt, "note-type-editor").rect[2] > 0.0,
        "the editor draws"
    );
    assert!(
        !by_key(&f.rt, "note-type-name").focused,
        "the screen opens with nothing focused"
    );

    let colors = f.rt.state.colors();
    let button = by_key(&f.rt, "note-types-new");
    assert_near(button.rect[3], 44.0, "the header button height");
    assert_near(button.radius, 12.0, "the header button radius");
    assert_eq!(
        button.fill, colors.mauve,
        "the page leads with one filled accent action"
    );
    assert_eq!(
        button.border_color.map_or(0.0, |edge| edge.a),
        0.0,
        "a filled action draws no painted rim of its own"
    );
    let label_element = text_in(&f.rt, "New note type", &button);
    let label = style(&label_element);
    assert_near(label.size, 14.0, "the header button label size");
    assert_near(
        label.weight,
        600.0,
        "the filled action label keeps its weight",
    );
    Ok(())
}

#[test]
fn a_long_note_type_name_truncates_inside_its_row() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let name = String::from("Medical terminology of the second year programme");
    let id = add_stored_type(&mut f, &name)?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    let row = by_key(&f.rt, &format!("note-types-row-{id}"));
    let list = by_key(&f.rt, "note-types-list");
    let label =
        element_with_text(&f.rt, &name).ok_or("the row shows the name")?;
    assert!(label.truncate, "the name truncates: {label:?}");
    assert!(
        label.rect[0] + label.rect[2] <= row.rect[0] + row.rect[2] + EPS,
        "the name stays inside its row: {:?} in {:?}",
        label.rect,
        row.rect
    );
    assert!(
        label.rect[0] + label.rect[2] <= list.rect[0] + list.rect[2] + EPS,
        "the name stays inside the list panel: {:?} in {:?}",
        label.rect,
        list.rect
    );
    assert_eq!(
        label.help.as_deref(),
        Some(name.as_str()),
        "the tooltip carries the whole name"
    );
    Ok(())
}

/// The line under a name says how many notes carry that type, so each row
/// keeps its own count rather than the collection's.
#[test]
fn a_row_counts_notes() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let basic =
        f.rt.state
            .models
            .iter()
            .find(|model| model.name == "Basic")
            .map(|model| model.id)
            .ok_or("the stock basic type")?;
    let cloze =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Cloze)
            .map_err(|error| error.to_string())?;
    for (model, fields) in [
        (
            basic,
            vec![String::from("Question 1?"), String::from("Answer 1!")],
        ),
        (
            cloze.id,
            vec![
                String::from("The {{c1::capital}} is Paris."),
                String::from("Remember it"),
            ],
        ),
    ] {
        f.rt.state
            .store
            .add_note(&NewNote {
                model_id: model,
                deck_id: f.deck,
                fields,
                tags: Vec::new(),
            })
            .map_err(|error| error.to_string())?;
    }
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    assert!(
        element_with_text(&f.rt, "2 notes").is_some(),
        "the two Basic notes count on the Basic row"
    );
    assert!(
        element_with_text(&f.rt, "1 note").is_some(),
        "the Cloze note counts on the Cloze row"
    );
    assert!(
        element_with_text(&f.rt, "0 notes").is_some(),
        "a stock type with no notes says so"
    );
    Ok(())
}

#[test]
fn creating_a_note_type_through_the_dialog() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    open_screen(&mut f.rt);
    click_key(&mut f.rt, "note-types-new")?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, "note-types-create-name")?;
    text(&mut f.rt, "Vocab");
    click_key(&mut f.rt, "note-types-create-submit")?;
    f.rt.frame(STEP);

    assert!(f.rt.state.note_types.create.is_none(), "the dialog closes");
    let models = stored(&f);
    let created = models
        .iter()
        .find(|model| model.name == "Vocab")
        .ok_or("the note type is stored")?;
    assert_eq!(created.fields, ["Front", "Back"]);
    assert_eq!(created.templates.len(), 1);
    assert_eq!(created.original_stock_kind, None);
    assert_eq!(
        f.rt.state.note_types.selection.primary().copied(),
        Some(created.id),
        "the new type is selected"
    );
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| toast.text == "Note type created")
    );
    by_key(&f.rt, "note-card-0");
    Ok(())
}

#[test]
fn a_note_type_that_already_exists_stays_in_the_dialog_as_an_error()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    open_screen(&mut f.rt);
    let before = stored_names(&f);
    click_key(&mut f.rt, "note-types-new")?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, "note-types-create-name")?;
    text(&mut f.rt, "basic");
    click_key(&mut f.rt, "note-types-create-submit")?;
    // The refused box fades to red, so the color settles over a few frames.
    for _ in 0..4 {
        f.rt.frame(STEP);
    }
    let create = f.rt.state.note_types.create.as_ref().ok_or("still open")?;
    assert_eq!(
        create.error.as_deref(),
        Some("A note type named Basic already exists"),
        "the dialog names the type that is already there"
    );
    assert_eq!(
        field_box(&f.rt, "note-types-create-name").border_color,
        Some(f.rt.state.colors().red),
        "the name box draws in red"
    );
    assert_eq!(stored_names(&f), before, "no note type is added");
    assert!(
        !f.rt
            .state
            .toasts
            .iter()
            .any(|toast| toast.text == "Note type created"),
        "a refused note type does not report a write"
    );
    Ok(())
}

#[test]
fn a_new_note_type_can_start_from_the_cloze_shape() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    open_screen(&mut f.rt);
    click_key(&mut f.rt, "note-types-new")?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, "note-types-create-cloze")?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, "note-types-create-name")?;
    text(&mut f.rt, "Blanks");
    click_key(&mut f.rt, "note-types-create-submit")?;
    f.rt.frame(STEP);

    let models = stored(&f);
    let created = models
        .iter()
        .find(|model| model.name == "Blanks")
        .ok_or("the cloze type is stored")?;
    assert_eq!(created.kind, NoteKind::Cloze);
    assert_eq!(created.fields.first().map(String::as_str), Some("Text"));
    assert_eq!(created.templates.len(), 1, "a cloze type has one template");
    assert!(
        created.templates.first().is_some_and(|template| template
            .question_format
            .contains("cloze:Text")),
        "{:?}",
        created.templates
    );
    // One cloze template makes every card, so there is nothing to add.
    assert!(f.rt.find("note-card-add").is_none());
    Ok(())
}

#[test]
fn the_create_dialog_asks_for_a_name() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let before = stored_names(&f);
    open_screen(&mut f.rt);
    click_key(&mut f.rt, "note-types-new")?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, "note-types-create-submit")?;
    f.rt.frame(STEP);

    let create = f.rt.state.note_types.create.as_ref().ok_or("still open")?;
    assert_eq!(
        create.error.as_deref(),
        Some("A note type needs a name"),
        "the error shows inside the dialog"
    );
    assert_eq!(stored_names(&f), before, "nothing was renamed");
    Ok(())
}

#[test]
fn renaming_a_note_type_keeps_its_notes() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    open_screen(&mut f.rt);
    click_key(&mut f.rt, "note-type-name")?;
    select_all(&mut f.rt);
    text(&mut f.rt, "Geography");
    click_key(&mut f.rt, "note-type-save")?;
    f.rt.frame(STEP);

    assert!(
        stored(&f).iter().any(|model| model.name == "Geography"),
        "{:?}",
        stored(&f)
            .iter()
            .map(|model| model.name.clone())
            .collect::<Vec<_>>()
    );
    let note = first_note(&f)?;
    assert_eq!(
        note.fields,
        ["Question 0?", "Answer 0!"],
        "the note keeps its text"
    );
    Ok(())
}

#[test]
fn saving_an_empty_name_shows_an_error_inside_the_screen() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    open_screen(&mut f.rt);
    click_key(&mut f.rt, "note-type-name")?;
    select_all(&mut f.rt);
    press(&mut f.rt, Key::Backspace, Mods::default());
    click_key(&mut f.rt, "note-type-save")?;
    f.rt.frame(STEP);

    assert_eq!(
        f.rt.state.note_types.error.as_deref(),
        Some("A note type needs a name")
    );
    assert_eq!(f.rt.state.view, View::NoteTypes);
    assert_eq!(
        stored_names(&f),
        [
            "Basic",
            "Basic (and reversed card)",
            "Basic (optional reversed card)",
            "Basic (type in the answer)",
            "Cloze",
            "Image Occlusion",
        ]
    );
    Ok(())
}

#[test]
fn adding_a_field_starts_it_empty_on_existing_notes() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    open_screen(&mut f.rt);
    click_key(&mut f.rt, "note-field-add")?;
    f.rt.frame(STEP);
    assert!(by_key(&f.rt, "note-field-2").rect[2] > 0.0, "a third field");
    click_key(&mut f.rt, "note-type-save")?;
    f.rt.frame(STEP);

    let models = stored(&f);
    assert_eq!(models[0].fields, ["Front", "Back", "Field 3"]);
    let note = first_note(&f)?;
    assert_eq!(note.fields.len(), 3);
    assert_eq!(note.fields[2], "", "the new field starts empty");
    Ok(())
}

#[test]
fn removing_a_field_deletes_its_text() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    open_screen(&mut f.rt);
    click_key(&mut f.rt, "note-field-remove-1")?;
    f.rt.frame(STEP);
    assert!(
        f.rt.find("note-field-remove-0").is_none(),
        "the last field cannot be removed"
    );
    click_key(&mut f.rt, "note-type-save")?;
    f.rt.frame(STEP);

    assert_eq!(stored(&f)[0].fields, ["Front"]);
    let note = first_note(&f)?;
    assert_eq!(note.fields, ["Question 0?"], "the field's text is gone");
    Ok(())
}

#[test]
fn adding_a_card_fills_in_the_cards_of_existing_notes() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    open_screen(&mut f.rt);
    click_scrolled(&mut f.rt, "note-card-add")?;
    f.rt.frame(STEP);
    assert!(by_key(&f.rt, "note-card-front-1").rect[2] > 0.0);
    click_scrolled(&mut f.rt, "note-type-save")?;
    f.rt.frame(STEP);

    assert_eq!(stored(&f)[0].templates.len(), 2);
    let cards =
        f.rt.state
            .store
            .find_cards("deck:Seeded")
            .map_err(|error| error.to_string())?;
    assert_eq!(cards.len(), 2, "the existing note gained its second card");
    Ok(())
}

#[test]
fn the_delete_button_is_hidden_with_one_note_type() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    for model in stored(&f).into_iter().skip(1) {
        f.rt.state
            .store
            .remove_model(model.id)
            .map_err(|error| error.to_string())?;
    }
    f.rt.update(|state, _tx| state.reload_collection());
    assert_eq!(stored(&f).len(), 1);
    open_screen(&mut f.rt);
    assert!(
        f.rt.find("note-type-delete").is_none(),
        "the last note type cannot be removed"
    );

    let _ = add_stored_type(&mut f, "Spare")?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);
    by_key(&f.rt, "note-type-delete");
    Ok(())
}

#[test]
fn deleting_a_note_type_through_the_confirmation() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let spare = add_stored_type(&mut f, "Spare")?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);
    click_key(&mut f.rt, &format!("note-types-row-{spare}"))?;
    f.rt.frame(STEP);
    click_scrolled(&mut f.rt, "note-type-delete")?;
    f.rt.frame(STEP);
    assert!(
        matches!(
            f.rt.state.confirmation,
            Some(Confirmation::RemoveNoteType { ref ids, .. })
                if ids.as_slice() == [spare]
        ),
        "{:?}",
        f.rt.state.confirmation
    );

    click_key(&mut f.rt, "confirm-primary")?;
    f.rt.frame(STEP);
    let models = stored(&f);
    assert!(models.iter().all(|model| model.id != spare));
    assert_eq!(
        f.rt.state.note_types.selection.primary().copied(),
        models.first().map(|model| model.id),
        "another type is selected"
    );
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| toast.text == "Note type removed")
    );
    assert!(f.rt.state.confirmation.is_none());
    Ok(())
}

#[test]
fn escape_closes_the_new_note_type_dialog_without_leaving_the_screen()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    open_screen(&mut f.rt);
    click_key(&mut f.rt, "note-types-new")?;
    f.rt.frame(STEP);
    press(&mut f.rt, Key::Escape, Mods::default());

    assert!(
        f.rt.state.note_types.create.is_none(),
        "escape closes the dialog"
    );
    assert_eq!(
        f.rt.state.view,
        View::NoteTypes,
        "the escape does not leak out of the dialog"
    );
    Ok(())
}

/// The ink a bottom tab draws its label in: the accent when it is selected.
fn tab_ink(rt: &Rt, label: &str) -> Color {
    let tab = by_key(rt, &format!("bottom-nav-{label}"));
    let prefix = format!("{}/", tab.path);
    rt.elements()
        .into_iter()
        .find(|element| {
            !element.exiting
                && element.path.starts_with(&prefix)
                && element.text.as_deref() == Some(label)
        })
        .and_then(|element| element.text_color)
        .unwrap_or_else(|| panic!("the {label} tab draws its label"))
}

#[test]
fn the_more_tab_reaches_note_types_on_a_phone() -> Result<(), String> {
    let (_dir, mut rt) = phone_seeded()?;
    click_key(&mut rt, "bottom-nav-More")?;
    rt.frame(STEP);
    for key in ["more-note-types", "more-tags", "more-settings"] {
        by_key(&rt, key);
    }
    assert!(
        rt.find("more-shortcuts").is_none(),
        "the sheet offers no shortcuts on a phone"
    );
    click_key(&mut rt, "more-note-types")?;
    rt.frame(STEP);

    assert_eq!(rt.state.view, View::NoteTypes);
    assert!(!rt.state.nav.more_open, "a pick closes the sheet");
    assert!(rt.find("more-sheet").is_none());
    let colors = rt.state.colors();
    assert_eq!(
        tab_ink(&rt, "More"),
        colors.mauve,
        "More reads as the current destination"
    );
    assert_eq!(tab_ink(&rt, "Decks"), colors.subtext);
    Ok(())
}

#[test]
fn the_more_sheet_dismisses_on_escape_and_on_a_backdrop_tap()
-> Result<(), String> {
    let (_dir, mut rt) = phone_seeded()?;
    click_key(&mut rt, "bottom-nav-More")?;
    rt.frame(STEP);
    press(&mut rt, Key::Escape, Mods::default());
    assert!(!rt.state.nav.more_open, "escape closes the sheet");
    assert!(rt.find("more-sheet").is_none());

    click_key(&mut rt, "bottom-nav-More")?;
    rt.frame(STEP);
    click_key(&mut rt, "more-scrim")?;
    rt.frame(STEP);
    assert!(!rt.state.nav.more_open, "a backdrop tap closes the sheet");
    assert_eq!(rt.state.view, View::Decks, "the tap goes nowhere else");
    Ok(())
}

#[test]
fn the_screen_stacks_the_list_above_the_editor_on_a_phone() -> Result<(), String>
{
    let (_dir, rt) = phone_screen()?;
    let list = by_key(&rt, "note-types-list");
    let editor = by_key(&rt, "note-type-editor");
    assert!(
        list.rect[1] + list.rect[3] <= editor.rect[1] + EPS,
        "the list stacks above the editor: {:?} then {:?}",
        list.rect,
        editor.rect
    );
    assert!(
        (list.rect[2] - editor.rect[2]).abs() <= EPS,
        "both take the page width: {:?} and {:?}",
        list.rect,
        editor.rect
    );

    let model = rt.state.models.first().ok_or("a stored type")?;
    let row = by_key(&rt, &format!("note-types-row-{}", model.id));
    assert!(
        row.rect[3] >= theme::MOBILE_TOUCH_TARGET - EPS,
        "the row is a touch target: {:?}",
        row.rect
    );

    let field = by_key(&rt, "note-field-0");
    let remove = by_key(&rt, "note-field-remove-0");
    assert!(
        remove.rect[3] >= theme::MOBILE_TOUCH_TARGET - EPS,
        "the row action is a touch target: {:?}",
        remove.rect
    );
    assert!(
        field.rect[2] > editor.rect[2] * 0.5,
        "the field keeps its width: {:?} in {:?}",
        field.rect,
        editor.rect
    );
    assert!(
        remove.rect[0] >= field.rect[0] + field.rect[2],
        "the small actions sit at the right edge: {:?} after {:?}",
        remove.rect,
        field.rect
    );
    assert!(
        remove.rect[0] + remove.rect[2]
            <= editor.rect[0] + editor.rect[2] + EPS,
        "the actions stay inside the editor panel: {:?} in {:?}",
        remove.rect,
        editor.rect
    );
    Ok(())
}

#[test]
fn the_heading_keeps_the_save_button_on_the_screen_on_a_phone()
-> Result<(), String> {
    let (_dir, rt) = phone_screen()?;
    let save = by_key(&rt, "note-type-save");
    let width = rt.state.width;
    assert!(
        save.rect[0] + save.rect[2] <= width + EPS,
        "Save stays on screen: {:?} in {width}",
        save.rect
    );
    assert!(
        save.rect[3] >= theme::MOBILE_TOUCH_TARGET - EPS,
        "Save is a touch target: {:?}",
        save.rect
    );
    Ok(())
}

/// A typical phone keyboard, in points.
const KEYBOARD: f32 = 320.0;

#[test]
fn a_focused_field_keeps_above_the_soft_keyboard_on_a_phone()
-> Result<(), String> {
    let (_dir, mut rt) = phone_screen()?;
    click_scrolled(&mut rt, "note-css")?;
    rt.set_keyboard_inset(KEYBOARD);
    for _ in 0..6 {
        rt.frame(STEP);
    }

    let band = 844.0 - KEYBOARD;
    let caret = rt
        .elements()
        .into_iter()
        .find(|element| element.focused && !element.exiting)
        .and_then(|element| element.caret)
        .ok_or("the stylesheet keeps its caret")?;
    assert!(
        caret[1] + caret[3] <= band + 1.0,
        "the caret stays above the keyboard: {caret:?} in a {band} band"
    );
    let nav = by_key(&rt, "mobile-nav");
    assert!(
        nav.rect[1] + nav.rect[3] <= band + 1.0,
        "the tab bar rises above the keyboard: {:?}",
        nav.rect
    );
    Ok(())
}

/// A required field, the one its cards read, keeps its text and offers no
/// remove button, as Anki's fields dialog does.
#[test]
fn a_required_field_cannot_be_removed() -> Result<(), String> {
    let (_dir, mut rt) = phone_screen()?;
    let cloze = rt
        .state
        .store
        .ensure_model(StockModelKind::Cloze)
        .map_err(|error| error.to_string())?;
    rt.state.reload_collection();
    rt.update(|state, _| {
        state.note_types.selection.select(cloze.id);
        note_types_ui::refresh(state);
    });
    rt.frame(STEP);

    assert!(
        rt.find("note-field-0").is_some(),
        "the cloze field stays editable"
    );
    assert!(
        rt.find("note-field-remove-0").is_none(),
        "the cloze field offers no remove button"
    );
    assert!(
        rt.find("note-field-remove-1").is_none(),
        "the back extra offers no remove button"
    );
    Ok(())
}

#[test]
fn one_click_browses_the_cards_of_the_note_type() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let vocab = add_stored_type(&mut f, "Vocab words")?;
    f.rt.state
        .store
        .add_note(&NewNote {
            model_id: vocab,
            deck_id: f.deck,
            fields: vec![String::from("Front side"), String::from("Back side")],
            tags: Vec::new(),
        })
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);
    click_key(&mut f.rt, &format!("note-types-row-{vocab}"))?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, "note-type-browse")?;
    f.rt.frame(STEP);

    assert_eq!(f.rt.state.view, View::Browse, "the button opens browse");
    assert_eq!(
        f.rt.state.browse.search.text, "note:\"Vocab words\"",
        "the search names the type, quoted, so it matches the whole name"
    );
    assert_eq!(
        f.rt.state.browse.hits.len(),
        1,
        "the search finds the type's cards: {:?}",
        f.rt.state.browse.hits
    );
    Ok(())
}

#[test]
fn the_delete_control_sits_at_the_top_right_of_the_editor() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    let _ = add_stored_type(&mut f, "Spare")?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    let editor = by_key(&f.rt, "note-type-editor");
    let name = by_key(&f.rt, "note-type-name");
    let delete = by_key(&f.rt, "note-type-delete");
    assert!(
        delete.rect[1] + delete.rect[3] <= name.rect[1] + EPS,
        "delete sits above the name field: {:?} then {:?}",
        delete.rect,
        name.rect
    );
    assert!(
        delete.rect[0] > editor.rect[0] + editor.rect[2] * 0.5,
        "delete sits on the right half: {:?} in {:?}",
        delete.rect,
        editor.rect
    );
    Ok(())
}

/// Right-clicks the list row of the type named `name` and returns its id.
fn right_click_row(f: &mut Fixture, name: &str) -> Result<Id, String> {
    open_screen(&mut f.rt);
    let id =
        f.rt.state
            .models
            .iter()
            .find(|model| model.name == name)
            .map(|model| model.id)
            .ok_or_else(|| format!("no type named {name}"))?;
    let row = by_key(&f.rt, &format!("note-types-row-{id}")).rect;
    let (x, y) = (row[0] + 40.0, row[1] + row[3] * 0.5);
    f.rt.secondary_down(x, y);
    f.rt.secondary_up(x, y);
    f.rt.frame(STEP);
    Ok(id)
}

#[test]
fn a_right_click_opens_the_menu_of_the_row_under_it() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let id = right_click_row(&mut f, "Cloze")?;

    assert_eq!(
        f.rt.state.note_types.selection.primary(),
        Some(&id),
        "the editor shows the type the press landed on"
    );
    let menu = f.rt.state.note_types.menu.as_ref().ok_or("a menu")?;
    assert_eq!(menu.id, id, "the menu acts on that row");
    assert_menu_rows(&f.rt, &format!("note-types-menu-{id}"));

    click_key(&mut f.rt, "note-type-name")?;
    assert!(
        f.rt.state.note_types.menu.is_none(),
        "a press outside the menu closes it"
    );
    Ok(())
}

#[test]
fn the_row_menu_removes_the_type_it_was_opened_on() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let id = right_click_row(&mut f, "Cloze")?;
    click_label(&mut f.rt, "Remove")?;

    assert!(
        f.rt.state.note_types.menu.is_none(),
        "the menu closes on its choice"
    );
    match f.rt.state.confirmation.as_ref() {
        Some(Confirmation::RemoveNoteType { ids, .. }) => {
            assert_eq!(ids, &[id], "the confirmation names that type");
        }
        _ => {
            return Err(String::from("the menu asks before removing the type"));
        }
    }
    Ok(())
}

#[test]
fn the_row_menu_browses_the_cards_of_its_type() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let _ = right_click_row(&mut f, "Cloze")?;
    click_label(&mut f.rt, "Browse cards")?;

    assert_eq!(f.rt.state.view, View::Browse, "the choice opens Browse");
    assert_eq!(f.rt.state.browse.search.text, "note:\"Cloze\"");
    Ok(())
}

#[test]
fn the_row_menu_renames_the_type_in_the_editor() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let id = right_click_row(&mut f, "Cloze")?;
    click_label(&mut f.rt, "Rename")?;
    f.rt.frame(STEP);

    assert!(
        f.rt.state.note_types.menu.is_none(),
        "the menu closes on its choice"
    );
    assert_eq!(
        f.rt.state.note_types.selection.primary(),
        Some(&id),
        "the editor shows the type"
    );
    assert!(
        by_key(&f.rt, "note-type-name").focused,
        "the name field takes the keyboard"
    );
    Ok(())
}

#[test]
fn the_row_menu_hides_remove_with_one_note_type() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    for model in stored(&f).into_iter().skip(1) {
        f.rt.state
            .store
            .remove_model(model.id)
            .map_err(|error| error.to_string())?;
    }
    f.rt.update(|state, _tx| state.reload_collection());
    let id = right_click_row(&mut f, "Basic")?;

    let menu = format!("note-types-menu-{id}");
    assert_eq!(
        menu_labels(&f.rt, &menu),
        ["Browse cards", "Rename"],
        "the last note type can be renamed but cannot be removed"
    );
    Ok(())
}

#[test]
fn every_action_explains_itself_on_hover() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let _ = add_stored_type(&mut f, "Spare")?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);
    for key in [
        "note-types-new",
        "note-type-save",
        "note-type-browse",
        "note-type-delete",
        "note-field-add",
        "note-field-remove-0",
        "note-card-add",
    ] {
        let tip = by_key(&f.rt, key).help;
        assert!(
            tip.as_ref().is_some_and(|text| !text.is_empty()),
            "{key} shows a tooltip"
        );
    }
    let save = by_key(&f.rt, "note-type-save");
    f.rt.pointer_move(
        save.rect[0] + save.rect[2] * 0.5,
        save.rect[1] + save.rect[3] * 0.5,
    );
    f.rt.frame(0.05);
    f.rt.frame(TOOLTIP_DELAY + 0.05);
    let (tip, _) = f.rt.help_tooltip().expect("a tooltip on Save");
    assert_eq!(tip, "Save this note type", "Save explains what it saves");
    Ok(())
}

/// The rows the list builds are the ones its window shows, so a collection
/// with hundreds of types keeps the frame light.
#[test]
fn a_long_type_list_builds_only_the_rows_it_shows() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    for index in 0..200 {
        let _ = add_stored_type(&mut f, &format!("Type {index:03}"))?;
    }
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    assert_eq!(f.rt.state.models.len(), 206, "the list holds every type");
    let drawn =
        f.rt.elements()
            .into_iter()
            .filter(|element| {
                !element.exiting
                    && element
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("note-types-row-"))
            })
            .count();
    assert!(drawn > 0, "the rows in the window draw");
    assert!(
        drawn < 80,
        "only the rows in the window draw: {drawn} of 206"
    );
    Ok(())
}

#[test]
fn ctrl_click_selects_note_types_and_one_delete_takes_them_all()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let spare = add_stored_type(&mut f, "Spare")?;
    let other = add_stored_type(&mut f, "Other")?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    click_key(&mut f.rt, &format!("note-types-row-{spare}"))?;
    click_key_with(
        &mut f.rt,
        &format!("note-types-row-{other}"),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    )?;
    f.rt.frame(STEP);

    assert_eq!(
        f.rt.state.note_types.selection.items(),
        [spare, other],
        "both rows are selected"
    );
    right_click_row(&mut f, "Other")?;
    assert_eq!(
        menu_labels(&f.rt, "note-types-menu"),
        ["Remove 2 note types"],
        "a menu on several picks offers only the removal"
    );

    click_label(&mut f.rt, "Remove 2 note types")?;
    f.rt.frame(STEP);
    assert!(
        element_with_text(&f.rt, "Remove 2 note types?").is_some(),
        "the dialog counts the types going"
    );
    assert!(
        matches!(
            f.rt.state.confirmation,
            Some(Confirmation::RemoveNoteType { ref ids, .. })
                if ids.as_slice() == [spare, other]
        ),
        "{:?}",
        f.rt.state.confirmation
    );
    click_key(&mut f.rt, "confirm-primary")?;
    f.rt.frame(STEP);

    let names = stored_names(&f);
    assert!(
        names.iter().all(|name| name != "Spare" && name != "Other"),
        "both types left the collection: {names:?}"
    );
    assert!(
        f.rt.find(&format!("note-types-row-{spare}")).is_none(),
        "the first row is gone"
    );
    assert!(
        f.rt.find(&format!("note-types-row-{other}")).is_none(),
        "the second row is gone"
    );
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| toast.text == "2 note types removed")
    );
    Ok(())
}

#[test]
fn a_bulk_delete_keeps_the_last_note_type() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    let ids = stored(&f).iter().map(|model| model.id).collect::<Vec<_>>();
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    // The screen opens on the first type, so the rest are added to it.
    for id in ids.iter().skip(1) {
        click_key_with(&mut f.rt, &format!("note-types-row-{id}"), ctrl)?;
    }
    f.rt.frame(STEP);
    assert_eq!(
        f.rt.state.note_types.selection.items().len(),
        ids.len(),
        "every type is selected"
    );

    right_click_row(&mut f, "Basic")?;
    assert_eq!(
        menu_labels(&f.rt, "note-types-menu"),
        ["A collection keeps at least one note type"],
        "the menu says why nothing can go"
    );
    Ok(())
}

#[test]
fn a_plain_click_collapses_the_selection() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let spare = add_stored_type(&mut f, "Spare")?;
    let other = add_stored_type(&mut f, "Other")?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    click_key(&mut f.rt, &format!("note-types-row-{spare}"))?;
    click_key_with(
        &mut f.rt,
        &format!("note-types-row-{other}"),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    )?;
    f.rt.frame(STEP);

    click_key(&mut f.rt, &format!("note-types-row-{other}"))?;
    f.rt.frame(STEP);

    assert_eq!(
        f.rt.state.note_types.selection.items(),
        [other],
        "a plain click keeps that type alone"
    );
    assert!(
        f.rt.state.note_types.draft.is_some(),
        "the editor keeps a draft"
    );
    by_key(&f.rt, "note-type-name");
    Ok(())
}

#[test]
fn a_ctrl_click_on_the_only_pick_keeps_the_editor() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    let basic = stored(&f)
        .iter()
        .find(|model| model.name == "Basic")
        .map(|model| model.id)
        .ok_or("the seeded note type")?;
    click_key_with(
        &mut f.rt,
        &format!("note-types-row-{basic}"),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    )?;
    f.rt.frame(STEP);

    assert_eq!(
        f.rt.state.note_types.selection.items(),
        [basic],
        "the screen keeps one type picked"
    );
    assert!(
        f.rt.state.note_types.draft.is_some(),
        "the editor keeps its draft"
    );
    by_key(&f.rt, "note-type-name");
    Ok(())
}

#[test]
fn the_menu_key_opens_the_row_menu_on_the_focused_type() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    let cloze = stored(&f)
        .iter()
        .find(|model| model.name == "Cloze")
        .map(|model| model.id)
        .ok_or("the seeded note type")?;
    click_key(&mut f.rt, &format!("note-types-row-{cloze}"))?;
    f.rt.frame(STEP);
    assert!(
        by_key(&f.rt, &format!("note-types-row-{cloze}")).focused,
        "the click focuses the row"
    );

    press(&mut f.rt, Key::ContextMenu, Mods::default());

    let menu = f.rt.state.note_types.menu.as_ref().ok_or("a menu")?;
    assert_eq!(menu.id, cloze, "the menu acts on the focused row");
    Ok(())
}

#[test]
fn deleting_unused_note_types_keeps_core_types_and_used_ones()
-> Result<(), String> {
    let mut f = seed(0, no_save())?;
    let history = add_stored_type(&mut f, "History")?;
    add_stored_type(&mut f, "Vocab")?;
    // Anki leaves a type cloned from a stock one marked with its stock kind.
    let mut clone = StockModelKind::Basic.definition();
    clone.name = String::from("Vocab+");
    f.rt.state
        .store
        .create_model(&clone)
        .map_err(|error| error.to_string())?;
    f.rt.state
        .store
        .add_note(&NewNote {
            model_id: history,
            deck_id: f.deck,
            fields: vec![String::from("1066?"), String::from("Normans")],
            tags: Vec::new(),
        })
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    click_key(&mut f.rt, "note-types-delete-unused")?;
    f.rt.frame(STEP);
    assert!(
        matches!(
            f.rt.state.confirmation,
            Some(Confirmation::RemoveUnusedNoteTypes { ref ids }) if ids.len() == 1
        ),
        "{:?}",
        f.rt.state.confirmation
    );
    click_key(&mut f.rt, "confirm-primary")?;
    f.rt.frame(STEP);

    let models = stored(&f);
    let names: Vec<&str> =
        models.iter().map(|model| model.name.as_str()).collect();
    assert!(
        !names.contains(&"Vocab"),
        "the unused type is deleted: {names:?}"
    );
    assert!(
        names.contains(&"History"),
        "the type with a card stays: {names:?}"
    );
    for kind in StockModelKind::ALL {
        assert!(
            names.contains(&kind.name()),
            "{kind:?} stays even when no card uses it: {names:?}"
        );
    }
    assert!(
        names.contains(&"Vocab+"),
        "a type cloned from a stock one stays: {names:?}"
    );
    assert_eq!(
        f.rt.state
            .store
            .find_cards("")
            .map_err(|error| error.to_string())?
            .len(),
        1,
        "the card on the used type"
    );
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| toast.text == "Note type removed")
    );
    Ok(())
}

#[test]
fn deleting_unused_note_types_keeps_one_when_none_has_cards()
-> Result<(), String> {
    let mut f = seed(0, no_save())?;
    let vocab = add_stored_type(&mut f, "Vocab")?;
    // Deleting the stock types by hand leaves only custom types, which is
    // when the keep-one guard fires.
    for model in stored(&f) {
        if model.id != vocab {
            f.rt.state
                .store
                .remove_model(model.id)
                .map_err(|error| error.to_string())?;
        }
    }
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    click_key(&mut f.rt, "note-types-delete-unused")?;
    f.rt.frame(STEP);

    assert!(
        f.rt.state.confirmation.is_none(),
        "nothing is safe to delete"
    );
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| toast.text == "No unused note types")
    );
    assert_eq!(
        stored_names(&f),
        [String::from("Vocab")],
        "the collection keeps one note type"
    );
    Ok(())
}

#[test]
fn a_type_that_gains_a_card_while_the_dialog_is_open_stays()
-> Result<(), String> {
    let mut f = seed(0, no_save())?;
    let vocab = add_stored_type(&mut f, "Vocab")?;
    add_stored_type(&mut f, "History")?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    click_key(&mut f.rt, "note-types-delete-unused")?;
    f.rt.frame(STEP);
    assert!(
        matches!(
            f.rt.state.confirmation,
            Some(Confirmation::RemoveUnusedNoteTypes { ref ids })
                if ids.len() == 2 && ids.contains(&vocab)
        ),
        "{:?}",
        f.rt.state.confirmation
    );

    f.rt.state
        .store
        .add_note(&NewNote {
            model_id: vocab,
            deck_id: f.deck,
            fields: vec![String::from("hola"), String::from("hello")],
            tags: Vec::new(),
        })
        .map_err(|error| error.to_string())?;

    click_key(&mut f.rt, "confirm-primary")?;
    f.rt.frame(STEP);

    let names = stored_names(&f);
    assert!(
        names.contains(&String::from("Vocab")),
        "the type that gained a card stays: {names:?}"
    );
    assert!(
        !names.contains(&String::from("History")),
        "the still unused type is deleted: {names:?}"
    );
    Ok(())
}
