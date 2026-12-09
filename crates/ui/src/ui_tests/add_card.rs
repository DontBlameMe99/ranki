//! Add and edit card screen: note types, math toolbar, occlusion modes
//! and the edit session.

use super::{
    Fixture, Rt, STEP, assert_border, assert_fill, by_key, click_center,
    click_key, click_label, counting_seed, counting_seed_with, descendants,
    field_editor, hand_over, near, no_save, press, runtime_at, seed, text,
    text_in,
};
use crate::{
    SettingsSaver, add_card,
    app::{self, ToastKind, UiAction, View, dispatch},
    theme,
};
use ranki_model::occlusion::{
    MaskShape, NormalizedRect, OcclusionMask, image_occlusion_fields,
    label_rect,
};
use ranki_model::{Id, MathSyntax, NewNote, Note, Settings, StockModelKind};
use rune::{ElementInfo, Key, Mods};
use std::sync::{Arc, Mutex};

fn field_text(rt: &Rt, label: &str) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|element| element.label.as_deref() == Some(label))
        .and_then(|element| element.text)
}

#[test]
fn ctrl_enter_saves_the_add_card_form() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);

    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "A new front");
    click_key(&mut f.rt, "add-field-1")?;
    text(&mut f.rt, "A new back");
    click_key(&mut f.rt, "add-tags-input")?;
    text(&mut f.rt, "geography ");
    assert_eq!(field_text(&f.rt, "Front").as_deref(), Some("A new front"));
    assert_eq!(field_text(&f.rt, "Back").as_deref(), Some("A new back"));
    assert_eq!(f.rt.state.add.tag_chips, ["geography"]);

    press(
        &mut f.rt,
        Key::Enter,
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    let hits =
        f.rt.state
            .store
            .browse_cards("A new front")
            .map_err(|e| e.to_string())?;
    assert_eq!(hits.len(), 1, "the note and its card were written");
    let draft = &f.rt.state.add;
    assert!(
        draft.fields.iter().all(|field| field.text.is_empty()),
        "the saved fields are cleared"
    );
    assert!(draft.tags.text.is_empty(), "the saved tags are cleared");
    assert!(draft.tag_chips.is_empty(), "the saved chips are cleared");
    let texts: Vec<String> =
        f.rt.elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
    assert!(
        !texts
            .iter()
            .any(|value| value == "A new front" || value == "A new back"),
        "the form shows empty fields"
    );
    assert!(
        texts.iter().any(|value| value == "Added 1 card"),
        "the save reports what was written"
    );
    Ok(())
}

#[test]
fn enter_in_a_note_field_starts_a_new_line() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    for field in ["add-field-0", "add-field-1"] {
        click_key(&mut f.rt, field)?;
        text(&mut f.rt, "first");
        press(&mut f.rt, Key::Enter, Mods::default());
        text(&mut f.rt, "second");
        press(
            &mut f.rt,
            Key::Enter,
            Mods {
                shift: true,
                ..Mods::default()
            },
        );
        text(&mut f.rt, "third");
    }
    assert_eq!(
        f.rt.state
            .add
            .fields
            .iter()
            .map(|field| field.text.as_str())
            .collect::<Vec<_>>(),
        ["first\nsecond\nthird", "first\nsecond\nthird"],
        "Enter and Shift+Enter both break the line in every field"
    );
    press(
        &mut f.rt,
        Key::Enter,
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    let hits =
        f.rt.state
            .store
            .browse_cards("first")
            .map_err(|e| e.to_string())?;
    assert_eq!(hits.len(), 1, "the primary Enter still saves from a field");
    Ok(())
}

#[test]
fn a_bare_save_note_binding_keeps_typing_in_the_field() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| {
        state.options.shortcuts.insert("save_note", "q");
        dispatch(state, UiAction::OpenAdd, tx);
    });
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "q");
    assert_eq!(
        field_text(&f.rt, "Front").as_deref(),
        Some("q"),
        "the bare key still types in the field"
    );
    assert_eq!(f.rt.state.view, View::AddCard, "no note was saved");
    assert_eq!(
        f.rt.state
            .add
            .fields
            .first()
            .map(|field| field.text.as_str()),
        Some("q"),
        "a save would have cleared the draft"
    );
    Ok(())
}

#[test]
fn opening_add_card_starts_one_session() -> Result<(), String> {
    let (mut f, _, sessions) = counting_seed(1)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    assert_eq!(sessions.begins(), 1, "opening the form starts a session");
    assert_eq!(sessions.ends(), 0, "the form holds the session open");
    assert_eq!(f.rt.state.view, View::AddCard);
    Ok(())
}

#[test]
fn the_add_form_opens_on_the_deck_the_last_card_went_to() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    let child =
        f.rt.state
            .store
            .create_deck("Parent::Child")
            .map_err(|error| error.to_string())?
            .id;
    f.rt.state.reload_collection();
    f.rt.update(|state, _| state.options.ui_state.add_card_deck = Some(child));
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    assert_eq!(
        f.rt.state.add.deck_id,
        Some(child),
        "the form adds to the remembered deck, not the one on the decks screen"
    );
    Ok(())
}

#[test]
fn a_remembered_deck_that_is_gone_falls_back_to_the_selected_one()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let deck = f.deck;
    f.rt.update(|state, _| {
        state.options.ui_state.add_card_deck = Some(Id::MAX);
        state.selected = Some(deck);
    });
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.add.deck_id, Some(deck));
    Ok(())
}

#[test]
fn editing_a_note_starts_a_session() -> Result<(), String> {
    let (mut f, _, sessions) = counting_seed(1)?;
    let card =
        f.rt.state
            .store
            .card(f.cards[0])
            .map_err(|error| error.to_string())?
            .ok_or("no seeded card")?;
    let card_id = card.id;
    let note_id = card.note_id;
    f.rt.update(|state, tx| {
        add_card::edit_note(state, card_id, note_id, tx);
    });
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.view, View::AddCard);
    assert_eq!(sessions.begins(), 1, "editing starts one session");
    assert_eq!(sessions.ends(), 0);
    Ok(())
}

#[test]
fn the_edit_form_offers_every_type_and_keeps_the_note_type_selected()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    let card =
        f.rt.state
            .store
            .card(f.cards[0])
            .map_err(|error| error.to_string())?
            .ok_or("no seeded card")?;
    let card_id = card.id;
    let note_id = card.note_id;
    f.rt.update(|state, tx| {
        add_card::edit_note(state, card_id, note_id, tx);
    });
    f.rt.frame(STEP);

    let types: Vec<_> =
        f.rt.elements()
            .into_iter()
            .filter(|element| !element.exiting && element.role == "radio")
            .collect();
    let labels: Vec<_> = types
        .iter()
        .filter_map(|element| element.label.as_deref())
        .collect();
    assert_eq!(
        labels,
        [
            "Basic",
            "Basic (and reversed card)",
            "Basic (optional reversed card)",
            "Basic (type in the answer)",
            "Cloze",
            "Image Occlusion",
        ],
        "the edit form offers every type it can switch the note to"
    );
    let selected: Vec<_> = types
        .iter()
        .filter(|element| element.item_selected)
        .filter_map(|element| element.label.as_deref())
        .collect();
    assert_eq!(
        selected,
        ["Basic"],
        "the card opens on the type it was written with"
    );
    Ok(())
}

#[test]
fn changing_the_type_of_an_edited_card_keeps_its_text_and_adds_the_new_one()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let card =
        f.rt.state
            .store
            .card(f.cards[0])
            .map_err(|error| error.to_string())?
            .ok_or("no seeded card")?;
    let card_id = card.id;
    let note_id = card.note_id;
    f.rt.update(|state, tx| {
        add_card::edit_note(state, card_id, note_id, tx);
    });
    f.rt.frame(STEP);

    let reversed = f
        .rt
        .state
        .models
        .iter()
        .position(|model| {
            StockModelKind::of(model) == Some(StockModelKind::BasicAndReversed)
        })
        .ok_or("the form lists no reversed type")?;
    click_key(&mut f.rt, &format!("add-model-tab-{reversed}"))?;

    assert_eq!(
        field_text(&f.rt, "Front").as_deref(),
        Some("Question 0?"),
        "the front keeps the text it had"
    );
    assert_eq!(
        field_text(&f.rt, "Back").as_deref(),
        Some("Answer 0!"),
        "the back keeps the text it had"
    );

    press(
        &mut f.rt,
        Key::Enter,
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    assert_eq!(f.rt.state.view, View::Browse, "the save leaves the form");
    let saved =
        f.rt.state
            .store
            .note(note_id)
            .map_err(|error| error.to_string())?
            .ok_or("the edited note is gone")?;
    assert_eq!(
        saved.model_id, f.rt.state.models[reversed].id,
        "the note takes the new type"
    );
    let cards =
        f.rt.state
            .store
            .find_cards("")
            .map_err(|error| error.to_string())?;
    assert_eq!(
        cards.len(),
        2,
        "the reversed type adds the card it asks for"
    );
    assert!(
        cards.contains(&card_id),
        "the card the note had keeps its id"
    );
    Ok(())
}

/// Writes a note under the typing type and opens its card in the form.
fn open_a_typing_card(f: &mut Fixture) -> Result<(Id, Id), String> {
    let model_id =
        f.rt.state
            .store
            .ensure_model(StockModelKind::BasicTyping)
            .map_err(|error| error.to_string())?
            .id;
    let cards =
        f.rt.state
            .store
            .add_note(&NewNote {
                model_id,
                deck_id: f.deck,
                fields: vec![
                    String::from("Capital of France"),
                    String::from("Paris"),
                ],
                tags: Vec::new(),
            })
            .map_err(|error| error.to_string())?;
    let card_id = *cards.first().ok_or("new note has no card")?;
    f.rt.state.reload_collection();
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    let note_id =
        f.rt.state
            .store
            .card(card_id)
            .map_err(|error| error.to_string())?
            .ok_or("no typed card")?
            .note_id;
    f.rt.update(|state, tx| {
        add_card::edit_note(state, card_id, note_id, tx);
    });
    f.rt.frame(STEP);
    Ok((model_id, note_id))
}

#[test]
fn editing_a_typing_card_names_its_type() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    let (model_id, note_id) = open_a_typing_card(&mut f)?;

    let types: Vec<_> =
        f.rt.elements()
            .into_iter()
            .filter(|element| !element.exiting && element.role == "radio")
            .collect();
    let typing = types
        .iter()
        .find(|element| {
            element.label.as_deref() == Some("Basic (type in the answer)")
        })
        .ok_or("the edit form does not name the typing type")?;
    assert!(
        typing.item_selected,
        "the edit form selects the type the note was written with"
    );
    assert_eq!(
        typing.help.as_deref(),
        Some(
            "Basic (type in the answer): You type the answer and see what you got right."
        ),
        "the type explains itself"
    );
    assert!(
        f.rt.elements()
            .iter()
            .any(|element| element.key.as_deref() == Some("typeans-box")),
        "the preview shows the answer box the card asks for"
    );
    assert_eq!(
        by_key(&f.rt, "typeans-expected").text.as_deref(),
        Some("Paris"),
        "the preview shows what the answer compares against"
    );

    press(
        &mut f.rt,
        Key::Enter,
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    assert_eq!(f.rt.state.view, View::Browse, "the save leaves the form");
    let saved =
        f.rt.state
            .store
            .note(note_id)
            .map_err(|error| error.to_string())?
            .ok_or("the edited note is gone")?;
    assert_eq!(
        saved.model_id, model_id,
        "saving the card writes the type it was written with"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one flow from the picker to the saved note"
)]
fn the_picker_offers_the_typing_type_and_creates_one() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);

    let index =
        f.rt.state
            .models
            .iter()
            .position(|model| {
                StockModelKind::of(model) == Some(StockModelKind::BasicTyping)
            })
            .ok_or("the form lists no typing type")?;
    let key = format!("add-model-tab-{index}");
    let tab = by_key(&f.rt, &key);
    assert_eq!(
        tab.label.as_deref(),
        Some("Basic (type in the answer)"),
        "the picker offers the typing type"
    );

    click_key(&mut f.rt, &key)?;
    let model =
        f.rt.state
            .models
            .get(f.rt.state.add.model_index)
            .cloned()
            .ok_or("the form lost its model")?;
    assert_eq!(
        StockModelKind::of(&model),
        Some(StockModelKind::BasicTyping),
        "picking the type selects it"
    );
    assert!(
        model.id > 0,
        "picking the type installs it in the collection"
    );

    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "Capital of France");
    click_key(&mut f.rt, "add-field-1")?;
    text(&mut f.rt, "Paris");
    assert!(
        f.rt.elements()
            .iter()
            .any(|element| element.key.as_deref() == Some("typeans-box")),
        "the preview shows the answer box the type asks for"
    );
    assert_eq!(
        by_key(&f.rt, "typeans-expected").text.as_deref(),
        Some("Paris"),
        "the preview shows what the answer compares against"
    );
    press(
        &mut f.rt,
        Key::Enter,
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );

    let hits =
        f.rt.state
            .store
            .browse_cards("Capital of France")
            .map_err(|error| error.to_string())?;
    let card_id = hits.first().ok_or("the note was not saved")?.card_id;
    let card =
        f.rt.state
            .store
            .card(card_id)
            .map_err(|error| error.to_string())?
            .ok_or("the saved card is gone")?;
    let note =
        f.rt.state
            .store
            .note(card.note_id)
            .map_err(|error| error.to_string())?
            .ok_or("the saved note is gone")?;
    assert_eq!(
        note.model_id, model.id,
        "the note is written with the typing type"
    );
    Ok(())
}

#[test]
fn cancel_and_navigation_end_the_add_card_session() -> Result<(), String> {
    let (mut f, _, sessions) = counting_seed(1)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    assert_eq!(sessions.begins(), 1);

    f.rt.update(|state, tx| dispatch(state, UiAction::CancelAdd, tx));
    f.rt.frame(STEP);
    assert_eq!(sessions.ends(), 1, "cancel ends the session");
    assert_ne!(f.rt.state.view, View::AddCard);

    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    assert_eq!(sessions.begins(), 2, "reopening starts a new session");
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenBrowse, tx));
    f.rt.frame(STEP);
    assert_eq!(sessions.ends(), 2, "navigation ends the session");
    assert_eq!(f.rt.state.view, View::Browse);
    Ok(())
}

#[test]
fn saving_a_new_note_ends_the_session_without_hidden_refreshes()
-> Result<(), String> {
    let (mut f, calls, sessions) = counting_seed(1)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "Session note");
    click_key(&mut f.rt, "add-field-1")?;
    text(&mut f.rt, "Session back");

    let totals = calls.totals();
    let forecast = calls.forecast();
    let browse = calls.browse_queries();
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));

    assert_eq!(sessions.begins(), 1);
    assert_eq!(sessions.ends(), 1, "a successful save ends the session");
    assert_eq!(calls.totals(), totals, "save recomputed hidden deck counts");
    assert_eq!(calls.forecast(), forecast, "save recomputed the forecast");
    assert_eq!(calls.browse_queries(), browse, "save queried hidden browse");
    assert!(f.rt.state.decks_ui.stale, "decks wait until they are shown");
    assert!(
        f.rt.state.browse.query.is_none(),
        "browse waits until it is shown"
    );
    let hits =
        f.rt.state
            .store
            .browse_cards("Session note")
            .map_err(|error| error.to_string())?;
    assert_eq!(hits.len(), 1, "the note was saved");
    Ok(())
}

#[test]
fn saving_an_edit_ends_the_session_and_refreshes_browse() -> Result<(), String>
{
    let (mut f, calls, sessions) = counting_seed(1)?;
    let card =
        f.rt.state
            .store
            .card(f.cards[0])
            .map_err(|error| error.to_string())?
            .ok_or("no seeded card")?;
    let card_id = card.id;
    let note_id = card.note_id;
    f.rt.update(|state, tx| add_card::edit_note(state, card_id, note_id, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "Edited front");

    let browse = calls.browse_queries();
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    assert_eq!(sessions.ends(), 1, "saving an edit ends the session");
    assert_eq!(f.rt.state.view, View::Browse);
    assert_eq!(
        calls.browse_queries(),
        browse + 1,
        "visible browse refreshes"
    );
    assert!(
        f.rt.state
            .add
            .fields
            .iter()
            .all(|field| field.text.is_empty()),
        "saving an edit clears the draft"
    );
    Ok(())
}

#[test]
fn escaping_an_edit_clears_the_form_it_loaded() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let card =
        f.rt.state
            .store
            .card(f.cards[0])
            .map_err(|error| error.to_string())?
            .ok_or("no seeded card")?;
    let card_id = card.id;
    let note_id = card.note_id;
    f.rt.update(|state, tx| add_card::edit_note(state, card_id, note_id, tx));
    f.rt.frame(STEP);
    assert_eq!(field_text(&f.rt, "Front").as_deref(), Some("Question 0?"));

    press(&mut f.rt, Key::Escape, Mods::default());
    assert_eq!(f.rt.state.view, View::Browse, "Escape leaves the form");
    assert!(
        f.rt.state
            .add
            .fields
            .iter()
            .all(|field| field.text.is_empty()),
        "Escape clears the fields the edit loaded"
    );

    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    assert!(
        field_text(&f.rt, "Front").is_none_or(|text| text.is_empty()),
        "the next card opens on an empty field"
    );
    Ok(())
}

#[test]
fn a_failed_session_begin_keeps_the_form_usable() -> Result<(), String> {
    let (mut f, _, sessions) = counting_seed_with(1, true)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    assert_eq!(sessions.begins(), 1);
    assert_eq!(sessions.ends(), 0, "no session was started to end");
    assert!(
        f.rt.state.toasts.iter().any(|toast| {
            toast.kind == ToastKind::Error && toast.text.contains("session")
        }),
        "the failed begin is reported"
    );

    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "Per call note");
    click_key(&mut f.rt, "add-field-1")?;
    text(&mut f.rt, "Per call back");
    press(
        &mut f.rt,
        Key::Enter,
        Mods {
            cmd: true,
            ..Mods::default()
        },
    );
    let hits =
        f.rt.state
            .store
            .browse_cards("Per call note")
            .map_err(|error| error.to_string())?;
    assert_eq!(hits.len(), 1, "the form still saves per call");
    assert_eq!(sessions.ends(), 0);
    Ok(())
}

pub(super) fn color_near(actual: rune::Color, expected: rune::Color) -> bool {
    (actual.r - expected.r).abs() < 0.01
        && (actual.g - expected.g).abs() < 0.01
        && (actual.b - expected.b).abs() < 0.01
        && (actual.a - expected.a).abs() < 0.01
}

fn element_by_key(rt: &Rt, key: &str) -> Result<rune::ElementInfo, String> {
    rt.elements()
        .into_iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .ok_or_else(|| format!("no element with key {key}"))
}

#[derive(Debug, PartialEq)]
struct ModeStyle {
    selected: bool,
    fill: String,
    border: String,
    heading: String,
}

fn mode_style(rt: &Rt, title: &str) -> Result<ModeStyle, String> {
    let elements = rt.elements();
    let index = elements
        .iter()
        .position(|element| {
            element.text.as_deref() == Some(title)
                || element.label.as_deref() == Some(title)
        })
        .ok_or_else(|| format!("no mode button titled {title}"))?;
    let heading = elements
        .get(index)
        .ok_or_else(|| format!("no mode button titled {title}"))?;
    let mut button = heading;
    let mut parent = heading.parent;
    while let Some(index) = parent {
        let Some(candidate) = elements.get(index) else {
            break;
        };
        if candidate.role == "button"
            || candidate.role == "radio"
            || (candidate.fill.a > 0.0 && candidate.rect[3] <= 100.0)
        {
            button = candidate;
            break;
        }
        parent = candidate.parent;
    }
    Ok(ModeStyle {
        selected: button.item_selected,
        fill: button.fill.hex(),
        border: button
            .border_color
            .map_or_else(String::new, rune::Color::hex),
        heading: heading
            .text_color
            .map_or_else(String::new, rune::Color::hex),
    })
}

#[test]
fn add_card_shows_six_supported_note_type_cards_in_reference_order()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);

    let radios: Vec<_> =
        f.rt.elements()
            .into_iter()
            .filter(|element| !element.exiting && element.role == "radio")
            .collect();
    let labels = [
        "Basic",
        "Basic (and reversed card)",
        "Basic (optional reversed card)",
        "Basic (type in the answer)",
        "Cloze",
        "Image Occlusion",
    ];
    assert_eq!(radios.len(), labels.len(), "one card per note type");
    for (card, label) in radios.iter().zip(labels) {
        assert_eq!(card.label.as_deref(), Some(label), "note type card order");
        assert!(
            card.key
                .as_deref()
                .is_some_and(|key| key.starts_with("add-model-tab-")),
            "note type {label} keeps its tab key"
        );
        let first_height =
            radios.first().map(|card| card.rect[3]).unwrap_or_default();
        assert!(
            near(card.rect[3], first_height),
            "{label} card height matches the other cards: {} vs {first_height}",
            card.rect[3]
        );
        assert!(
            card.rect[3] + 1.0 >= 88.0,
            "{label} card is at least 88 points tall: {}",
            card.rect[3]
        );
        assert!(near(card.radius, 20.0), "{label} card radius");
    }
    Ok(())
}

#[test]
fn note_type_cards_fill_one_row_to_the_page_edge() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);

    let page = element_by_key(&f.rt, "add-page")?;
    let page_end = page.rect[0] + page.rect[2];
    let cards: Vec<ElementInfo> =
        f.rt.elements()
            .into_iter()
            .filter(|element| !element.exiting && element.role == "radio")
            .collect();
    let first = cards.first().ok_or("no note type cards")?;
    for card in &cards {
        assert!(
            near(card.rect[1], first.rect[1]),
            "{:?} shares the first row",
            card.label
        );
    }
    let last = cards.last().ok_or("no note type cards")?;
    assert!(
        near(first.rect[0], page.rect[0]),
        "the first card starts with the page: {} vs {}",
        first.rect[0],
        page.rect[0]
    );
    assert!(
        near(last.rect[0] + last.rect[2], page_end),
        "the last card ends with the page: {} vs {page_end}",
        last.rect[0] + last.rect[2]
    );
    Ok(())
}

/// A stored name longer than its card is cut with an ellipsis, and the card's
/// tooltip still starts with the whole name, at desktop and at phone widths.
#[test]
fn a_long_note_type_name_is_cut_inside_its_card() -> Result<(), String> {
    const LONG: &str = "A note type with a name far too long for one card";
    for viewport in [(1280.0, 800.0), (390.0, 844.0)] {
        let mut f = seed(1, no_save())?;
        f.rt.update(|state, _| {
            let mut model = StockModelKind::Basic.definition();
            model.id = 999;
            model.name = LONG.to_owned();
            model.original_stock_kind = None;
            state.models.push(model);
        });
        let mut rt = runtime_at(f.rt.state, viewport);
        rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
        rt.frame(STEP);

        let card = rt
            .elements()
            .into_iter()
            .find(|element| {
                !element.exiting
                    && element.role == "radio"
                    && element.label.as_deref() == Some(LONG)
            })
            .ok_or_else(|| {
                format!("{viewport:?}: no card for the long name")
            })?;
        let name = text_in(&rt, LONG, &card);
        assert!(name.truncate, "{viewport:?}: the name is cut, not wrapped");
        assert!(
            name.rect[0] + name.rect[2] <= card.rect[0] + card.rect[2] + 0.5,
            "{viewport:?}: the name stays inside its card: {} vs {}",
            name.rect[0] + name.rect[2],
            card.rect[0] + card.rect[2]
        );
        assert!(
            card.help
                .as_deref()
                .is_some_and(|help| help.starts_with(LONG)),
            "{viewport:?}: the card's tooltip starts with the whole name: {:?}",
            card.help
        );
    }
    Ok(())
}

#[test]
fn add_card_geometry_and_styles_match_the_measurements() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);

    let page = element_by_key(&f.rt, "add-page")?;
    assert!(near(page.rect[0], 264.0), "page x: {}", page.rect[0]);
    assert!(near(page.rect[2], 984.0), "page width: {}", page.rect[2]);

    let header = element_by_key(&f.rt, "add-header")?;
    assert!(near(header.rect[1], 40.0), "header y: {}", header.rect[1]);
    assert!(
        near(header.rect[3], 56.0),
        "header height: {}",
        header.rect[3]
    );

    let title =
        f.rt.elements()
            .into_iter()
            .find(|element| element.text.as_deref() == Some("New card"))
            .ok_or("no New card title")?;
    let style = title.text_style.ok_or("no title text style")?;
    assert!(near(style.size, 28.0), "title size: {}", style.size);
    assert!(near(style.weight, 700.0), "title weight: {}", style.weight);
    assert!(
        (style.tracking + 0.28).abs() < 0.02,
        "title tracking: {}",
        style.tracking
    );

    let preview = element_by_key(&f.rt, "add-preview")?;
    assert!(
        near(preview.rect[2], 400.0),
        "preview width: {}",
        preview.rect[2]
    );
    assert!(near(preview.radius, 20.0), "preview radius");
    assert!(
        color_near(preview.fill, theme::mocha().surface0),
        "preview fill: {}",
        preview.fill.hex()
    );
    let field = element_by_key(&f.rt, "add-field-0")?;
    assert!(
        near(preview.rect[1], field.rect[1]),
        "the preview outline sits level with the field outline: {} vs {}",
        preview.rect[1],
        field.rect[1]
    );

    let save = element_by_key(&f.rt, "add-save")?;
    assert!(near(save.rect[3], 52.0), "save height: {}", save.rect[3]);
    assert!(near(save.radius, 12.0), "save radius");
    assert!(
        color_near(save.fill, theme::mocha().mauve),
        "save fill: {}",
        save.fill.hex()
    );
    Ok(())
}

/// A field that wraps past its minimum height grows instead of clipping the
/// text, on a phone and on the desktop.
#[test]
fn a_wrapped_field_grows_to_fit_its_text() -> Result<(), String> {
    const LONG: &str = "Add every row and column together, one at a time. The result shows a \
                        new matrix whose entries come from the two above, and the sum keeps \
                        their size\n\n$A + B = mat(delim: none, 1, 2, 3 ; 4, 5, 6 ; 7, 8, 9) + \
                        mat(delim: none, 1, 0, 0 ; 0, 1, 0 ; 0, 0, 1)$ = $mat(delim: none, 2, 2, \
                        3 ; 4, 6, 6 ; 7, 8, 10)$";
    for viewport in [(390.0, 844.0), (1280.0, 800.0)] {
        let mut f = seed(1, no_save())?;
        f.rt = runtime_at(f.rt.state, viewport);
        f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
        f.rt.frame(STEP);

        let empty = by_key(&f.rt, "add-field-0").rect[3];
        click_key(&mut f.rt, "add-field-0")?;
        text(&mut f.rt, LONG);
        f.rt.frame(STEP);

        let field = by_key(&f.rt, "add-field-0");
        let editor = field_editor(&f.rt, "add-field-0")?;
        assert!(
            field.rect[3] > empty + 40.0,
            "the field grows at {viewport:?}: {} from {empty}",
            field.rect[3]
        );
        assert!(
            editor.rect[1] + editor.rect[3]
                <= field.rect[1] + field.rect[3] + 1.0,
            "the editor stays inside its field at {viewport:?}"
        );
    }
    Ok(())
}

fn open_long_edit(f: Fixture, viewport: (f32, f32)) -> Result<Fixture, String> {
    let mut f = f;
    let state = f.rt.state;
    f.rt = runtime_at(state, viewport);
    let card =
        f.rt.state
            .store
            .card(f.cards[0])
            .map_err(|error| error.to_string())?
            .ok_or("no seeded card")?;
    let (card_id, note_id) = (card.id, card.note_id);
    f.rt.update(|state, tx| add_card::edit_note(state, card_id, note_id, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(
        &mut f.rt,
        " and a tail long enough to run well past the middle of the header",
    );
    f.rt.frame(STEP);
    Ok(f)
}

#[test]
fn a_long_title_stays_in_its_half_of_the_header() -> Result<(), String> {
    let f = open_long_edit(seed(1, no_save())?, (1280.0, 800.0))?;

    let header = element_by_key(&f.rt, "add-header")?;
    let title = element_by_key(&f.rt, "add-title")?;
    assert!(
        title.rect[2] <= header.rect[2] / 2.0 + 1.0,
        "title keeps its half: {} of {}",
        title.rect[2],
        header.rect[2]
    );

    let deck = element_by_key(&f.rt, "add-deck-picker")?;
    assert!(
        near(deck.rect[1], header.rect[1]),
        "deck button stays on the header row: {} vs {}",
        deck.rect[1],
        header.rect[1]
    );
    assert!(
        deck.rect[0] + deck.rect[2] <= header.rect[0] + header.rect[2] + 1.0,
        "deck button ends inside the header"
    );
    Ok(())
}

#[test]
fn a_long_title_takes_the_row_when_the_deck_button_wraps() -> Result<(), String>
{
    let f = open_long_edit(seed(1, no_save())?, (700.0, 800.0))?;

    let header = element_by_key(&f.rt, "add-header")?;
    let title = element_by_key(&f.rt, "add-title")?;
    assert!(
        title.rect[2] > header.rect[2] / 2.0,
        "title takes the row: {} of {}",
        title.rect[2],
        header.rect[2]
    );

    let deck = element_by_key(&f.rt, "add-deck-picker")?;
    assert!(
        deck.rect[1] >= header.rect[1] + title.rect[3],
        "deck button wraps below the title: {} vs {}",
        deck.rect[1],
        header.rect[1] + title.rect[3]
    );
    Ok(())
}

#[test]
fn backspace_on_an_empty_tag_field_removes_the_last_chip() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);

    click_key(&mut f.rt, "add-tags-input")?;
    text(&mut f.rt, "geography ");
    text(&mut f.rt, "history ");
    assert_eq!(
        f.rt.state.add.tag_chips,
        ["geography", "history"],
        "two chips wait in the box"
    );

    press(&mut f.rt, Key::Backspace, Mods::default());
    assert_eq!(
        f.rt.state.add.tag_chips,
        ["geography"],
        "backspace on the empty field removed the last chip"
    );

    text(&mut f.rt, "art");
    press(&mut f.rt, Key::Backspace, Mods::default());
    assert_eq!(
        f.rt.state.add.tags.text, "ar",
        "backspace edits the text while the field has any"
    );
    assert_eq!(
        f.rt.state.add.tag_chips,
        ["geography"],
        "the chips stay put while the field has text"
    );

    for _ in 0..3 {
        press(&mut f.rt, Key::Backspace, Mods::default());
    }
    assert_eq!(f.rt.state.add.tags.text, "", "the text is gone");
    assert!(
        f.rt.state.add.tag_chips.is_empty(),
        "the last chip went with the last backspace"
    );
    press(&mut f.rt, Key::Backspace, Mods::default());
    assert!(
        f.rt.state.add.tag_chips.is_empty(),
        "backspace with nothing left keeps the box empty"
    );
    Ok(())
}

#[test]
fn tag_box_centers_its_row_vertically() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);

    let tags = by_key(&f.rt, "add-tags");
    assert!(near(tags.rect[3], 60.0), "tags height: {}", tags.rect[3]);
    let row = by_key(&f.rt, "add-tags-input");
    assert!(near(row.rect[3], 36.0), "tags row height: {}", row.rect[3]);
    let above = row.rect[1] - tags.rect[1];
    let below = tags.rect[1] + tags.rect[3] - (row.rect[1] + row.rect[3]);
    assert!(
        near(above, below),
        "tags row sits {above} above and {below} below"
    );
    Ok(())
}

/// Runs the frames a viewport change needs before the new rects are read.
fn settle(rt: &mut Rt) {
    for _ in 0..6 {
        rt.frame(STEP);
    }
}

#[test]
fn tag_suggestions_open_as_wide_as_the_tag_field() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let model =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Basic)
            .map_err(|error| error.to_string())?;
    f.rt.state
        .store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: f.deck,
            fields: vec![String::from("Q"), String::from("A")],
            tags: vec![String::from("spanish")],
        })
        .map_err(|error| error.to_string())?;

    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-tags-input")?;
    text(&mut f.rt, "sp");

    let field = by_key(&f.rt, "add-tags-input");
    let popup = by_key(&f.rt, "add-tag-popup");
    assert!(
        popup.rect[2] >= field.rect[2],
        "the suggestions are narrower than the tag field: {} < {}",
        popup.rect[2],
        field.rect[2]
    );

    // The panel answers a press to dismiss, but only its rows are controls: the
    // padding keeps the arrow and a suggestion keeps the hand.
    let padding = (popup.rect[0] + 2.0, popup.rect[1] + 2.0);
    f.rt.pointer_move(padding.0, padding.1);
    f.rt.frame(0.0);
    assert_eq!(f.rt.cursor(), rune::Cursor::Default, "popup padding");
    let inside = format!("{}/", popup.path);
    let row =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                !element.exiting
                    && element.role == "button"
                    && element.path.starts_with(&inside)
            })
            .ok_or("no suggestion row")?;
    f.rt.pointer_move(
        row.rect[0] + row.rect[2] * 0.5,
        row.rect[1] + row.rect[3] * 0.5,
    );
    f.rt.frame(0.0);
    assert_eq!(f.rt.cursor(), rune::Cursor::Pointer, "suggestion row");
    Ok(())
}

#[test]
fn tag_suggestions_open_and_confirm_while_editing_a_note() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    let model =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Basic)
            .map_err(|error| error.to_string())?;
    f.rt.state
        .store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: f.deck,
            fields: vec![String::from("Q"), String::from("A")],
            tags: vec![String::from("spanish")],
        })
        .map_err(|error| error.to_string())?;
    let card =
        f.rt.state
            .store
            .card(f.cards[0])
            .map_err(|error| error.to_string())?
            .ok_or("no seeded card")?;
    f.rt.update(|state, tx| {
        add_card::edit_note(state, card.id, card.note_id, tx);
    });
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-tags-input")?;
    text(&mut f.rt, "sp");

    by_key(&f.rt, "add-tag-popup");
    press(&mut f.rt, Key::Enter, Mods::default());
    assert_eq!(
        f.rt.state.add.tag_chips,
        ["spanish"],
        "enter confirms the suggested tag while editing"
    );
    Ok(())
}

#[test]
fn the_add_card_popups_explain_their_rows() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let model =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Basic)
            .map_err(|error| error.to_string())?;
    f.rt.state
        .store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: f.deck,
            fields: vec![String::from("Q"), String::from("A")],
            tags: vec![String::from("spanish")],
        })
        .map_err(|error| error.to_string())?;
    f.rt.state.reload_collection();
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);

    click_key(&mut f.rt, "add-tags-input")?;
    text(&mut f.rt, "sp");
    let suggestion =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                !element.exiting && element.label.as_deref() == Some("spanish")
            })
            .ok_or("no spanish suggestion")?;
    assert_eq!(
        suggestion.help.as_deref(),
        Some("Adds the tag spanish to this note."),
        "the suggestion says what pressing it does"
    );

    click_key(&mut f.rt, "add-deck-picker")?;
    let deck_row = by_key(&f.rt, "add-deck-0");
    assert!(
        deck_row
            .help
            .as_deref()
            .is_some_and(|tip| tip.starts_with("Adds the card to ")),
        "the deck row says where the card goes: {:?}",
        deck_row.help
    );

    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "Color me");
    press(
        &mut f.rt,
        Key::Home,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    let button = toolbar_button_rect(&f.rt, "add-field-0", "Text color")?;
    click_center(&mut f.rt, button);
    let swatch = by_key(&f.rt, "add-color-2");
    assert_eq!(
        swatch.help.as_deref(),
        Some("Mauve (#cba6f7) as the text color on the selection."),
        "the swatch says which color it paints"
    );
    Ok(())
}

#[test]
fn tag_box_border_follows_the_tag_input_focus() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    let colors = f.rt.state.colors();

    assert_border(
        by_key(&f.rt, "add-tags").border_color,
        &colors.surface0.hex(),
        "tags at rest",
    );
    click_key(&mut f.rt, "add-tags-input")?;
    assert_border(
        by_key(&f.rt, "add-tags").border_color,
        &colors.mauve.hex(),
        "tags focused",
    );
    click_key(&mut f.rt, "add-field-0")?;
    assert_border(
        by_key(&f.rt, "add-tags").border_color,
        &colors.surface0.hex(),
        "tags blurred",
    );
    Ok(())
}

#[test]
fn add_card_footer_spans_the_whole_page() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);

    let page = element_by_key(&f.rt, "add-page")?;
    let page_end = page.rect[0] + page.rect[2];
    let field = element_by_key(&f.rt, "add-field-0")?;
    assert!(
        field.rect[0] + field.rect[2] < page_end,
        "the field column stops before the preview rail"
    );
    let footer = element_by_key(&f.rt, "add-footer")?;
    assert!(
        near(footer.rect[0], page.rect[0]),
        "the divider starts with the page: {} vs {}",
        footer.rect[0],
        page.rect[0]
    );
    assert!(
        near(footer.rect[0] + footer.rect[2], page_end),
        "the divider crosses the preview rail: {} vs {page_end}",
        footer.rect[0] + footer.rect[2]
    );

    let save = element_by_key(&f.rt, "add-save")?;
    assert!(
        near(save.rect[0] + save.rect[2], page_end),
        "the save button ends with the page: {} vs {page_end}",
        save.rect[0] + save.rect[2]
    );

    f.rt.set_viewport((2100.0, 1000.0), 1.0);
    settle(&mut f.rt);
    let page = element_by_key(&f.rt, "add-page")?;
    let page_end = page.rect[0] + page.rect[2];
    assert!(
        near(page.rect[2], 1240.0),
        "the page keeps its cap: {}",
        page.rect[2]
    );
    for key in ["add-footer", "add-preview", "add-deck-picker", "add-save"] {
        let element = element_by_key(&f.rt, key)?;
        assert!(
            near(element.rect[0] + element.rect[2], page_end),
            "{key} ends with the page past the cap: {} vs {page_end}",
            element.rect[0] + element.rect[2]
        );
    }

    f.rt.set_viewport((390.0, 844.0), 1.0);
    settle(&mut f.rt);
    let field = element_by_key(&f.rt, "add-field-0")?;
    let footer = element_by_key(&f.rt, "add-footer")?;
    assert!(
        near(
            footer.rect[0] + footer.rect[2],
            field.rect[0] + field.rect[2]
        ),
        "the phone divider still ends with the field column"
    );

    f.rt.update(|state, _| add_card::seed_occlusion_scene(state));
    f.rt.frame(STEP);
    f.rt.set_viewport((1600.0, 1000.0), 1.0);
    settle(&mut f.rt);
    let page = element_by_key(&f.rt, "add-page")?;
    let footer = element_by_key(&f.rt, "add-footer")?;
    assert!(
        near(footer.rect[0] + footer.rect[2], page.rect[0] + page.rect[2]),
        "the occlusion divider keeps the page width: {} vs {}",
        footer.rect[0] + footer.rect[2],
        page.rect[0] + page.rect[2]
    );
    Ok(())
}

#[test]
fn ctrl_shift_c_inserts_a_cloze_marker_into_the_focused_field()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_label(&mut f.rt, "Cloze")?;
    f.rt.frame(STEP);
    click_label(&mut f.rt, "Text")?;
    text(&mut f.rt, "answer me");
    assert_eq!(field_text(&f.rt, "Text").as_deref(), Some("answer me"));

    press(
        &mut f.rt,
        Key::Command('c'),
        Mods {
            cmd: true,
            ctrl: true,
            shift: true,
            ..Mods::default()
        },
    );
    let value = field_text(&f.rt, "Text").ok_or("no Text field")?;
    assert!(
        value.contains("{{c1::"),
        "the shortcut inserts a cloze marker: {value}"
    );
    Ok(())
}

/// The preview header only names a count once the draft makes more than one
/// card, so a single card leaves the title alone.
#[test]
fn the_preview_header_hides_a_single_card_count() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_label(&mut f.rt, "Cloze")?;
    f.rt.frame(STEP);
    assert_eq!(
        preview_header_texts(&f.rt),
        ["Preview", "0 cards"],
        "an empty cloze draft still names the count"
    );

    click_label(&mut f.rt, "Text")?;
    text(&mut f.rt, "{{c1::One}} and {{c2::two}}");
    f.rt.frame(STEP);
    assert_eq!(
        preview_header_texts(&f.rt),
        ["Preview", "2 cards"],
        "two cards name the count"
    );

    click_label(&mut f.rt, "Basic")?;
    f.rt.frame(STEP);
    click_label(&mut f.rt, "Front")?;
    text(&mut f.rt, "Only one card");
    f.rt.frame(STEP);
    assert_eq!(
        preview_header_texts(&f.rt),
        ["Preview"],
        "one card leaves the title alone"
    );
    Ok(())
}

/// The texts drawn in the add preview's header row.
fn preview_header_texts(rt: &Rt) -> Vec<String> {
    let heading = descendants(rt, "add-preview")
        .into_iter()
        .find(|element| element.text.as_deref() == Some("Preview"))
        .expect("the preview panel draws no heading");
    let (row, _) = heading
        .path
        .rsplit_once('/')
        .expect("the heading has no row");
    let prefix = format!("{row}/");
    rt.elements()
        .into_iter()
        .filter(|element| !element.exiting && element.path.starts_with(&prefix))
        .filter_map(|element| element.text)
        .collect()
}

#[test]
fn occlusion_modes_show_their_titles_and_switch() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    f.rt.update(|state, _| add_card::seed_occlusion_scene(state));
    f.rt.frame(STEP);

    let texts: Vec<String> =
        f.rt.elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
    for title in ["Hide all, guess one", "Hide one, guess one"] {
        assert!(
            texts.iter().any(|text| text == title),
            "missing mode title {title}"
        );
    }
    for caption in [
        "Every mask shows; one is revealed per card",
        "Only the mask being tested is shown",
    ] {
        assert!(
            !texts.iter().any(|text| text == caption),
            "a mode caption still renders: {caption}"
        );
    }

    let before = mode_style(&f.rt, "Hide one, guess one")?;
    let target = f
        .rt
        .elements()
        .into_iter()
        .find(|element| element.text.as_deref() == Some("Hide one, guess one"))
        .map(|element| element.rect)
        .ok_or("no hide-one button")?;
    click_center(&mut f.rt, target);
    f.rt.frame(STEP);
    let after = mode_style(&f.rt, "Hide one, guess one")?;
    assert_ne!(before, after, "the other mode becomes the selected one");
    Ok(())
}

#[test]
fn occlusion_mode_titles_sit_in_the_middle_of_their_boxes() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    f.rt.update(|state, _| add_card::seed_occlusion_scene(state));
    f.rt.frame(STEP);

    for (key, title) in [
        ("io-mode-hide-all", "Hide all, guess one"),
        ("io-mode-hide-one", "Hide one, guess one"),
    ] {
        let button = by_key(&f.rt, key);
        let heading =
            f.rt.elements()
                .into_iter()
                .find(|element| element.text.as_deref() == Some(title))
                .ok_or_else(|| format!("no mode title {title}"))?;
        let above = heading.rect[1] - button.rect[1];
        let below = button.rect[1] + button.rect[3]
            - (heading.rect[1] + heading.rect[3]);
        assert!(
            near(above, below),
            "{title} leaves {above} above and {below} below"
        );
    }
    Ok(())
}

/// Puts an image occlusion draft with the example masks on the form, ready to
/// save into the fixture's deck.
fn occlusion_draft(f: &mut Fixture) -> Result<(), String> {
    let deck = f.deck;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    let index = f
        .rt
        .state
        .models
        .iter()
        .position(|model| {
            StockModelKind::of(model) == Some(StockModelKind::ImageOcclusion)
        })
        .ok_or("the form lists no occlusion type")?;
    click_key(&mut f.rt, &format!("add-model-tab-{index}"))?;
    f.rt.update(|state, _| {
        add_card::seed_occlusion_scene(state);
        state.add.deck_id = Some(deck);
    });
    f.rt.frame(STEP);
    Ok(())
}

#[test]
fn occlusion_modes_write_the_masks_they_hide() -> Result<(), String> {
    for hide_one in [false, true] {
        let mut f = seed(0, no_save())?;
        occlusion_draft(&mut f)?;
        let masks = f.rt.state.add.occlusion_masks().len();
        if hide_one {
            click_key(&mut f.rt, "io-mode-hide-one")?;
        }
        f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
        f.rt.frame(STEP);
        let cards =
            f.rt.state.store.find_cards("").map_err(|e| e.to_string())?;
        let card_id = *cards.first().ok_or("the draft was not saved")?;
        let card =
            f.rt.state
                .store
                .card(card_id)
                .map_err(|e| e.to_string())?
                .ok_or("the saved card is gone")?;
        let note =
            f.rt.state
                .store
                .note(card.note_id)
                .map_err(|e| e.to_string())?
                .ok_or("the saved note is gone")?;
        let occlusion = note
            .fields
            .first()
            .ok_or("the note has no occlusion field")?;
        assert_eq!(
            occlusion.matches(":oi=1}}").count(),
            if hide_one { 0 } else { masks },
            "hide all covers every mask, hide one covers only the guess"
        );
    }
    Ok(())
}

#[test]
fn saving_without_masks_shows_an_error_toast() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    occlusion_draft(&mut f)?;
    let masks = f.rt.state.add.occlusion_masks().len();
    assert!(masks > 0, "the scene starts with masks");
    for remaining in (1..=masks).rev() {
        click_label(&mut f.rt, "Remove mask")?;
        if remaining > 1 {
            click_key(&mut f.rt, "io-mask-0")?;
        }
    }
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    f.rt.frame(STEP);

    assert_eq!(
        f.rt.state.view,
        View::AddCard,
        "the draft stays on the form"
    );
    assert!(
        f.rt.state.toasts.iter().any(|toast| {
            toast.kind == ToastKind::Error
                && toast.text == "Draw at least one mask on the image"
        }),
        "the missing mask becomes an error toast"
    );
    assert!(
        !f.rt.elements().iter().any(|element| {
            element
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("validation:"))
        }),
        "the message no longer sits under the editor as plain text"
    );
    Ok(())
}

#[test]
fn duplicate_stock_kind_models_stay_selectable() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| {
        let mut model = StockModelKind::Basic.definition();
        model.id = 999;
        model.name = "Biology".to_owned();
        state.models.push(model);
        dispatch(state, UiAction::OpenAdd, tx);
    });
    f.rt.frame(STEP);
    assert!(
        f.rt.elements().iter().any(|element| element.role == "radio"
            && element.label.as_deref() == Some("Biology")),
        "a renamed model with a duplicate stock kind keeps its tab"
    );
    Ok(())
}

#[test]
fn genanki_note_types_take_one_tab_under_their_own_name() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| {
        let mut model = StockModelKind::BasicAndReversed.definition();
        model.id = 999;
        model.name = "Basic (and reversed card) (genanki)".to_owned();
        model.original_stock_kind = None;
        state.models.push(model);
        let mut stale = StockModelKind::BasicAndReversed.definition();
        stale.id = 1000;
        stale.name = "Basic (and reversed card) imported".to_owned();
        stale.original_stock_kind = Some(1);
        state.models.push(stale);
        dispatch(state, UiAction::OpenAdd, tx);
    });
    f.rt.frame(STEP);

    let radios: Vec<_> =
        f.rt.elements()
            .into_iter()
            .filter(|element| !element.exiting && element.role == "radio")
            .collect();
    let labels = [
        "Basic",
        "Basic (and reversed card)",
        "Basic (optional reversed card)",
        "Basic (type in the answer)",
        "Cloze",
        "Image Occlusion",
        "Basic (and reversed card) (genanki)",
        "Basic (and reversed card) imported",
    ];
    assert_eq!(radios.len(), labels.len(), "one tab per stored type");
    for (card, label) in radios.iter().zip(labels) {
        assert_eq!(card.label.as_deref(), Some(label), "the stored name shows");
    }
    let reversed = radios
        .iter()
        .find(|card| {
            card.label.as_deref() == Some("Basic (and reversed card) (genanki)")
        })
        .ok_or("no reversed card tab")?;
    click_center(&mut f.rt, reversed.rect);
    f.rt.frame(STEP);
    let selected = f.rt.state.add.model_index;
    assert_eq!(
        f.rt.state.models[selected].id, 999,
        "the installed genanki model is selected"
    );
    Ok(())
}

#[test]
fn an_imported_duplicate_keeps_the_name_anki_stored() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| {
        let mut duplicate = StockModelKind::Basic.definition();
        duplicate.id = 999;
        duplicate.name = "Basic_".to_owned();
        duplicate.original_stock_kind = None;
        state.models.push(duplicate);
        dispatch(state, UiAction::OpenAdd, tx);
    });
    f.rt.frame(STEP);

    let labels: Vec<_> =
        f.rt.elements()
            .into_iter()
            .filter(|element| !element.exiting && element.role == "radio")
            .filter_map(|element| element.label)
            .collect();
    assert_eq!(
        labels,
        [
            "Basic",
            "Basic (and reversed card)",
            "Basic (optional reversed card)",
            "Basic (type in the answer)",
            "Cloze",
            "Image Occlusion",
            "Basic_",
        ],
        "the imported duplicate is offered under its own name"
    );
    Ok(())
}

#[test]
fn add_card_scroll_view_has_a_scroll_bar_and_bottom_padding()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    f.rt.set_viewport((1280.0, 500.0), 1.0);
    f.rt.update(|_, tx| tx.scroll_to_bottom_instant("add-scroll"));
    f.rt.frame(STEP);

    assert!(
        f.rt.elements().iter().any(|element| {
            element.key.as_deref() == Some("scroll-bar")
                && element.path.contains("add-scroll")
        }),
        "the add form uses the shared scroll bar"
    );

    let save = element_by_key(&f.rt, "add-save")?;
    let bottom = save.rect[1] + save.rect[3];
    assert!(
        near(bottom, 436.0),
        "the save button keeps 64 points of bottom padding: {bottom}"
    );
    Ok(())
}

fn math_fixture(count: usize, syntax: MathSyntax) -> Result<Fixture, String> {
    let mut f = seed(count, no_save())?;
    f.rt.update(|state, _| state.options.math_syntax = syntax);
    Ok(f)
}

fn saved_note(f: &Fixture, index: usize) -> Result<Note, String> {
    let cards =
        f.rt.state
            .store
            .find_cards("")
            .map_err(|error| error.to_string())?;
    let card_id = *cards.get(index).ok_or("missing saved card")?;
    let card =
        f.rt.state
            .store
            .card(card_id)
            .map_err(|error| error.to_string())?
            .ok_or("missing card")?;
    f.rt.state
        .store
        .note(card.note_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "missing note".to_owned())
}

fn math_button_rect(rt: &Rt) -> Result<[f32; 4], String> {
    toolbar_button_rect(rt, "add-field-0", "Inline math")
}

fn toolbar_button_rect(
    rt: &Rt,
    field: &str,
    help: &str,
) -> Result<[f32; 4], String> {
    let prefix = format!("{}/", by_key(rt, field).path);
    rt.elements()
        .into_iter()
        .find(|element| {
            element.path.starts_with(&prefix)
                && element.help.as_deref() == Some(help)
        })
        .map(|element| element.rect)
        .ok_or_else(|| format!("no toolbar button labelled {help} in {field}"))
}

#[test]
fn the_color_buttons_wrap_the_selection_in_a_style_span() -> Result<(), String>
{
    for (help, swatch_name, property) in [
        ("Text color", "Mauve", "color"),
        ("Background color", "Red", "background-color"),
    ] {
        let mut f = seed(1, no_save())?;
        f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
        f.rt.frame(STEP);
        click_key(&mut f.rt, "add-field-0")?;
        text(&mut f.rt, "Color me");
        press(
            &mut f.rt,
            Key::Home,
            Mods {
                shift: true,
                ..Mods::default()
            },
        );
        let button = toolbar_button_rect(&f.rt, "add-field-0", help)?;
        click_center(&mut f.rt, button);
        let popup = by_key(&f.rt, "add-color-popup");
        assert!(
            near(popup.rect[0], button[0])
                && popup.rect[1] >= button[1] + button[3],
            "{help} opens its picker at the button: button {button:?}, popup {:?}",
            popup.rect
        );
        click_label(&mut f.rt, swatch_name)?;

        let hex = theme::card_colors(f.rt.state.theme())
            .iter()
            .find(|swatch| swatch.name == swatch_name)
            .ok_or_else(|| format!("no {swatch_name} swatch"))?
            .hex;
        assert_eq!(
            field_text(&f.rt, "Front").as_deref(),
            Some(
                format!("<span style=\"{property}: {hex}\">Color me</span>")
                    .as_str()
            ),
            "{help} wraps the selection"
        );
    }
    Ok(())
}

/// A field's color button opens the picker under that button and writes the
/// span into that field.
#[test]
fn each_field_color_button_opens_its_own_picker() -> Result<(), String> {
    for (field, label, other) in [
        ("add-field-0", "Front", "Back"),
        ("add-field-1", "Back", "Front"),
    ] {
        let mut f = seed(1, no_save())?;
        f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
        f.rt.frame(STEP);
        let editor = field_editor(&f.rt, field)?;
        click_center(&mut f.rt, editor.rect);
        text(&mut f.rt, "Color me");
        press(
            &mut f.rt,
            Key::Home,
            Mods {
                shift: true,
                ..Mods::default()
            },
        );
        let button = toolbar_button_rect(&f.rt, field, "Text color")?;
        click_center(&mut f.rt, button);
        let popup = by_key(&f.rt, "add-color-popup");
        assert!(
            near(popup.rect[0], button[0])
                && (near(popup.rect[1], button[1] + button[3])
                    || near(popup.rect[1], button[1] - popup.rect[3])),
            "{field}'s picker opens at its own button: button {button:?}, popup {:?}",
            popup.rect
        );
        click_label(&mut f.rt, "Mauve")?;

        let hex = theme::card_colors(f.rt.state.theme())
            .iter()
            .find(|swatch| swatch.name == "Mauve")
            .ok_or("no Mauve swatch")?
            .hex;
        assert_eq!(
            field_text(&f.rt, label).as_deref(),
            Some(
                format!("<span style=\"color: {hex}\">Color me</span>")
                    .as_str()
            ),
            "{field}'s picker wraps that field"
        );
        assert_eq!(
            field_text(&f.rt, other).as_deref(),
            Some(""),
            "{field}'s picker leaves the other field alone"
        );
    }
    Ok(())
}

/// The picker opens above a bar that sits too low to hold it, in the band the
/// keyboard leaves for it.
#[test]
fn a_low_bar_opens_its_picker_above_itself() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    app::setup(&mut f.rt.state, Arc::new(|| {}));
    let mut rt = runtime_at(f.rt.state, (390.0, 844.0));
    rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    rt.frame(STEP);
    click_key(&mut rt, "add-field-1")?;
    let button = toolbar_button_rect(&rt, "add-field-1", "Text color")?;
    click_center(&mut rt, button);
    rt.frame(STEP);
    let popup = by_key(&rt, "add-color-popup");
    assert!(
        popup.rect[1] + popup.rect[3] <= 844.0 + 0.5,
        "the picker stays inside a phone window: {:?}",
        popup.rect
    );
    assert!(
        popup.rect[1] + popup.rect[3] <= button[1] + 0.5,
        "the picker opens above the bar: popup {:?}, button {button:?}",
        popup.rect
    );

    let mut f = seed(1, no_save())?;
    app::setup(&mut f.rt.state, Arc::new(|| {}));
    let mut rt = runtime_at(f.rt.state, (390.0, 844.0));
    rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    rt.frame(STEP);
    click_key(&mut rt, "add-field-0")?;
    rt.set_keyboard_inset(320.0);
    // The keyboard scrolls the focused field into the band before its bar is
    // tappable.
    rt.frame(STEP);
    rt.frame(STEP);
    let band = 524.0;
    let button = toolbar_button_rect(&rt, "add-field-0", "Text color")?;
    click_center(&mut rt, button);
    rt.frame(STEP);
    let popup = by_key(&rt, "add-color-popup");
    assert!(
        popup.rect[1] + popup.rect[3] <= band + 0.5,
        "the picker clears the keyboard: {:?}",
        popup.rect
    );
    Ok(())
}

/// Every field carries the formatting bar, and each bar edits its own field.
#[test]
fn each_field_toolbar_edits_its_own_field() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    let editor = field_editor(&f.rt, "add-field-1")?;
    click_center(&mut f.rt, editor.rect);
    text(&mut f.rt, "An answer");
    press(
        &mut f.rt,
        Key::Home,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    let button = toolbar_button_rect(&f.rt, "add-field-1", "Bold")?;
    click_center(&mut f.rt, button);
    assert_eq!(
        field_text(&f.rt, "Back").as_deref(),
        Some("<b>An answer</b>"),
        "the back field's bold button wraps the back field"
    );
    Ok(())
}

/// The bar's buttons and the picker's swatches are buttons, so the pointer
/// hands over each of them.
#[test]
fn the_bar_and_its_swatches_hand_the_pointer() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    for help in [
        "Bold",
        "Italic",
        "Underline",
        "Code block",
        "Inline math",
        "Text color",
        "Background color",
        "Add media",
    ] {
        let rect = toolbar_button_rect(&f.rt, "add-field-0", help)?;
        hand_over(&mut f.rt, rect);
        assert_eq!(f.rt.cursor(), rune::Cursor::Pointer, "{help}");
    }
    let picker = toolbar_button_rect(&f.rt, "add-field-0", "Text color")?;
    click_center(&mut f.rt, picker);
    for swatch in ["add-color-0", "add-color-2"] {
        // The name band under the swatch, so the hand is not read off the
        // preview square alone.
        let rect = by_key(&f.rt, swatch).rect;
        hand_over(
            &mut f.rt,
            [rect[0], rect[1] + rect[3] * 0.7, rect[2], rect[3] * 0.3],
        );
        assert_eq!(f.rt.cursor(), rune::Cursor::Pointer, "{swatch}");
    }
    // The hand belongs to each swatch, not to the grid they sit in.
    let first = by_key(&f.rt, "add-color-0").rect;
    let second = by_key(&f.rt, "add-color-1").rect;
    let gap = (first[0] + first[2] + second[0]) * 0.5;
    hand_over(&mut f.rt, [gap, first[1], 1.0, 1.0]);
    assert_eq!(
        f.rt.cursor(),
        rune::Cursor::Default,
        "the gap between two swatches"
    );
    Ok(())
}

/// The occlusion form edits its header and back extra with the same bar.
#[test]
fn occlusion_header_and_back_extra_carry_the_toolbar() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    app::setup(&mut f.rt.state, Arc::new(|| {}));
    let mut rt = runtime_at(f.rt.state, (1280.0, 1400.0));
    rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    rt.frame(STEP);
    rt.update(|state, _| add_card::seed_occlusion_scene(state));
    rt.frame(STEP);

    for field in ["add-field-2", "add-field-3"] {
        for help in ["Bold", "Italic", "Underline", "Inline math", "Add media"]
        {
            toolbar_button_rect(&rt, field, help)?;
        }
    }

    let editor = field_editor(&rt, "add-field-2")?;
    click_center(&mut rt, editor.rect);
    press(
        &mut rt,
        Key::Command('a'),
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    let button = toolbar_button_rect(&rt, "add-field-2", "Bold")?;
    click_center(&mut rt, button);
    assert_eq!(
        field_text(&rt, "Header").as_deref(),
        Some("<b>Shown above the image on every card</b>"),
        "the header's bold button wraps the header"
    );
    assert_eq!(
        field_text(&rt, "Back extra").as_deref(),
        Some("Notes shown after the answer"),
        "the header's bar leaves the back extra alone"
    );
    Ok(())
}

#[test]
fn picking_a_math_syntax_segment_saves_the_setting() -> Result<(), String> {
    let saved_settings: Arc<Mutex<Vec<Settings>>> =
        Arc::new(Mutex::new(Vec::new()));
    let saver: SettingsSaver = Arc::new({
        let sink = Arc::clone(&saved_settings);
        move |settings| {
            sink.lock()
                .map_err(|error| error.to_string())?
                .push(settings.clone());
            Ok(())
        }
    });
    let mut f = seed(1, saver)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.options.math_syntax, MathSyntax::Latex);

    click_label(&mut f.rt, "Typst")?;
    assert_eq!(f.rt.state.options.math_syntax, MathSyntax::Typst);
    let values = saved_settings.lock().map_err(|error| error.to_string())?;
    assert_eq!(
        values.last().map(|settings| settings.math_syntax),
        Some(MathSyntax::Typst)
    );
    Ok(())
}

#[test]
fn typst_math_is_stored_as_latex_when_saving_a_note() -> Result<(), String> {
    let mut f = math_fixture(0, MathSyntax::Typst)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "$x^2$");
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));

    let note = saved_note(&f, 0)?;
    assert_eq!(
        note.fields.first().map(String::as_str),
        Some("\\(x^2\\)"),
        "Typst input is written as an Anki math span"
    );
    Ok(())
}

#[test]
fn unclosed_typst_math_blocks_the_save() -> Result<(), String> {
    let mut f = math_fixture(1, MathSyntax::Typst)?;
    let before =
        f.rt.state
            .store
            .find_cards("")
            .map_err(|error| error.to_string())?
            .len();
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "$x^2");
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));

    let after =
        f.rt.state
            .store
            .find_cards("")
            .map_err(|error| error.to_string())?
            .len();
    assert_eq!(after, before, "an invalid field writes nothing");
    let error =
        f.rt.state
            .add
            .errors
            .get("math:0")
            .ok_or("no error for the invalid field")?;
    assert!(error.contains("math"), "unexpected error: {error}");
    Ok(())
}

#[test]
fn editing_a_typst_note_shows_and_keeps_typst_math() -> Result<(), String> {
    let mut f = math_fixture(0, MathSyntax::Typst)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "$x^2$");
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    let card_id =
        f.rt.state
            .store
            .find_cards("")
            .map_err(|error| error.to_string())?
            .first()
            .copied()
            .ok_or("no saved card")?;
    let note_id = saved_note(&f, 0)?.id;

    f.rt.update(|state, tx| {
        add_card::edit_note(state, card_id, note_id, tx);
    });
    f.rt.frame(STEP);
    assert_eq!(
        field_text(&f.rt, "Front").as_deref(),
        Some("$x^2$"),
        "the editor shows the reverse-converted field"
    );

    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    let note = saved_note(&f, 0)?;
    assert_eq!(note.id, note_id);
    assert_eq!(
        note.fields.first().map(String::as_str),
        Some("\\(x^2\\)"),
        "an untouched edit keeps the stored LaTeX"
    );
    Ok(())
}

#[test]
fn the_math_toolbar_follows_the_syntax_setting() -> Result<(), String> {
    for (syntax, delimiters) in
        [(MathSyntax::Typst, "$$"), (MathSyntax::Latex, "\\(\\)")]
    {
        let mut f = math_fixture(0, syntax)?;
        f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
        f.rt.frame(STEP);
        click_key(&mut f.rt, "add-field-0")?;
        let rect = math_button_rect(&f.rt)?;
        click_center(&mut f.rt, rect);
        assert_eq!(
            field_text(&f.rt, "Front").as_deref(),
            Some(delimiters),
            "the math button inserts the delimiters for {syntax:?}"
        );
    }
    Ok(())
}

#[test]
fn the_empty_math_error_lands_where_it_sits() -> Result<(), String> {
    let mut f = math_fixture(0, MathSyntax::Typst)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    let rect = math_button_rect(&f.rt)?;
    click_center(&mut f.rt, rect);

    let prefix = format!("{}/", by_key(&f.rt, "add-field-0").path);
    let error =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                !element.exiting
                    && element.role == "text"
                    && element.path.starts_with(&prefix)
                    && element
                        .text
                        .as_deref()
                        .is_some_and(|text| text.starts_with("empty math"))
            })
            .ok_or("no empty math error in the field")?;
    let toolbar_bottom = rect[1] + rect[3];
    assert!(
        error.rect[1] > toolbar_bottom,
        "the error starts at y {} instead of under the toolbar at {toolbar_bottom}",
        error.rect[1]
    );
    Ok(())
}

#[test]
fn latex_mode_keeps_dollar_delimiters_byte_for_byte() -> Result<(), String> {
    let mut f = math_fixture(0, MathSyntax::Latex)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "$x^2$");
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));

    let note = saved_note(&f, 0)?;
    assert_eq!(
        note.fields.first().map(String::as_str),
        Some("$x^2$"),
        "LaTeX mode leaves the editor text untouched"
    );
    Ok(())
}

/// Types `$x^2$` into the front field and saves in Typst mode.
fn save_typst_note(f: &mut Fixture) -> Result<(Id, Id), String> {
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "$x^2$");
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    let card_id =
        f.rt.state
            .store
            .find_cards("")
            .map_err(|error| error.to_string())?
            .first()
            .copied()
            .ok_or("no saved card")?;
    Ok((card_id, saved_note(f, 0)?.id))
}

#[test]
fn switching_syntax_mid_edit_keeps_the_stored_latex() -> Result<(), String> {
    let mut f = math_fixture(0, MathSyntax::Typst)?;
    let (card_id, note_id) = save_typst_note(&mut f)?;
    f.rt.update(|state, tx| add_card::edit_note(state, card_id, note_id, tx));
    f.rt.frame(STEP);

    f.rt.update(|state, _| state.options.math_syntax = MathSyntax::Latex);
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    let note = saved_note(&f, 0)?;
    assert_eq!(
        note.fields.first().map(String::as_str),
        Some("\\(x^2\\)"),
        "an untouched draft keeps its stored LaTeX after a settings change"
    );

    f.rt.update(|state, tx| add_card::edit_note(state, card_id, note_id, tx));
    f.rt.frame(STEP);
    assert_eq!(
        field_text(&f.rt, "Front").as_deref(),
        Some("\\(x^2\\)"),
        "a draft opened after the change follows the new setting"
    );
    Ok(())
}

#[test]
fn an_open_typst_draft_keeps_its_delimiters_after_the_setting_changes()
-> Result<(), String> {
    let mut f = math_fixture(0, MathSyntax::Typst)?;
    let (card_id, note_id) = save_typst_note(&mut f)?;
    f.rt.update(|state, tx| add_card::edit_note(state, card_id, note_id, tx));
    f.rt.frame(STEP);
    f.rt.update(|state, _| state.options.math_syntax = MathSyntax::Latex);

    let rect = math_button_rect(&f.rt)?;
    click_center(&mut f.rt, rect);
    assert_eq!(
        field_text(&f.rt, "Front").as_deref(),
        Some("$x^2$$$"),
        "the toolbar follows the open draft, not the changed setting"
    );
    Ok(())
}

#[test]
fn a_mode_change_clears_a_stale_math_error() -> Result<(), String> {
    let mut f = math_fixture(0, MathSyntax::Typst)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "$x^2");
    assert!(
        f.rt.state.add.errors.contains_key("math:0"),
        "an unclosed span reports a field error"
    );

    f.rt.update(|state, _| state.options.math_syntax = MathSyntax::Latex);
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    assert!(
        !f.rt.state.add.errors.contains_key("math:0"),
        "the field is valid again and must not keep the old error"
    );
    Ok(())
}

/// A collection holding one image-occlusion note drawn with every shape.
#[expect(
    clippy::too_many_lines,
    reason = "one fixture builds the note every shape test edits"
)]
fn occlusion_note_seed() -> Result<(Fixture, Id, Id), String> {
    let mut f = seed(0, no_save())?;
    let model =
        f.rt.state
            .store
            .ensure_model(StockModelKind::ImageOcclusion)
            .map_err(|error| error.to_string())?;
    let masks = [
        OcclusionMask::rect(
            NormalizedRect {
                left: 0.1,
                top: 0.1,
                width: 0.2,
                height: 0.2,
            },
            1,
        ),
        OcclusionMask {
            shape: MaskShape::Ellipse,
            rect: NormalizedRect {
                left: 0.4,
                top: 0.1,
                width: 0.2,
                height: 0.1,
            },
            ordinal: 2,
            ..OcclusionMask::default()
        },
        OcclusionMask {
            shape: MaskShape::Polygon,
            rect: NormalizedRect {
                left: 0.4,
                top: 0.5,
                width: 0.2,
                height: 0.2,
            },
            points: vec![(0.4, 0.5), (0.6, 0.5), (0.5, 0.7)],
            ordinal: 3,
            ..OcclusionMask::default()
        },
        OcclusionMask {
            shape: MaskShape::Text,
            rect: label_rect((0.7, 0.05), "Keys: a:b", 0.05),
            text: "Keys: a:b".to_owned(),
            font_size: 0.05,
            ..OcclusionMask::default()
        },
    ];
    let fields = image_occlusion_fields(
        "Header",
        "Notes",
        "",
        "diagram.png",
        &masks,
        true,
    );
    let deck = f.deck;
    f.rt.state
        .store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: deck,
            fields,
            tags: Vec::new(),
        })
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| state.reload_collection());
    let card =
        f.rt.state
            .store
            .browse_cards("")
            .map_err(|error| error.to_string())?
            .into_iter()
            .next()
            .ok_or("no occlusion card")?;
    let note_id =
        f.rt.state
            .store
            .card(card.card_id)
            .map_err(|error| error.to_string())?
            .ok_or("no occlusion card")?
            .note_id;
    Ok((f, card.card_id, note_id))
}

#[test]
fn an_occlusion_note_opens_with_every_shape_it_stores() -> Result<(), String> {
    let (mut f, card_id, note_id) = occlusion_note_seed()?;
    f.rt.update(|state, tx| {
        add_card::edit_note(state, card_id, note_id, tx);
    });
    f.rt.frame(STEP);

    assert_eq!(f.rt.state.view, View::AddCard, "the form opens the note");
    assert_eq!(
        f.rt.state.add.occlusion_image(),
        Some("diagram.png"),
        "the form loads the picture the masks sit on"
    );
    let masks = f.rt.state.add.occlusion_masks().to_vec();
    assert_eq!(
        masks.iter().map(|mask| mask.shape).collect::<Vec<_>>(),
        [
            MaskShape::Rect,
            MaskShape::Ellipse,
            MaskShape::Polygon,
            MaskShape::Text
        ],
        "every stored shape loads"
    );
    assert_eq!(
        masks.iter().map(|mask| mask.ordinal).collect::<Vec<_>>(),
        [1, 2, 3, 0],
        "each mask keeps its ordinal, and a label makes no card"
    );
    assert_eq!(masks[2].points.len(), 3, "the outline loads");
    assert_eq!(masks[3].text, "Keys: a:b", "the label text loads");
    for index in 0..masks.len() {
        let key = format!("io-mask-{index}");
        assert!(
            f.rt.elements().iter().any(|element| !element.exiting
                && element.key.as_deref() == Some(key.as_str())),
            "mask {index} is drawn on the canvas"
        );
    }
    Ok(())
}

#[test]
fn saving_an_edited_occlusion_note_keeps_every_mask_marker()
-> Result<(), String> {
    let (mut f, card_id, note_id) = occlusion_note_seed()?;
    let before =
        f.rt.state
            .store
            .note(note_id)
            .map_err(|error| error.to_string())?
            .ok_or("no seeded note")?;
    f.rt.update(|state, tx| {
        add_card::edit_note(state, card_id, note_id, tx);
    });
    f.rt.frame(STEP);
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    f.rt.frame(STEP);

    assert_eq!(f.rt.state.view, View::Browse, "the edit returns to Browse");
    let after =
        f.rt.state
            .store
            .note(note_id)
            .map_err(|error| error.to_string())?
            .ok_or("the edited note is gone")?;
    assert_eq!(
        after.fields[0], before.fields[0],
        "an untouched edit writes the markers back as they were"
    );
    assert_eq!(after.fields[1], before.fields[1], "the picture is kept");
    assert_eq!(&after.fields[2..], &before.fields[2..]);
    let shapes = ranki_model::parse_image_occlusion_field(&after.fields[0]);
    assert_eq!(shapes.shapes.len(), 4, "every mask survives the edit");
    assert_eq!(shapes.shapes[1].shape.as_str(), "ellipse");
    assert_eq!(shapes.shapes[2].shape.as_str(), "polygon");
    assert_eq!(shapes.shapes[3].shape.as_str(), "text");
    Ok(())
}

#[test]
fn the_shape_picker_turns_the_selected_mask_into_any_shape()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    f.rt.update(|state, _| add_card::seed_occlusion_scene(state));
    f.rt.frame(STEP);
    assert_eq!(
        f.rt.state.add.occlusion_masks()[1].shape,
        MaskShape::Rect,
        "the scene selects a rectangle"
    );

    click_key(&mut f.rt, "io-shape-polygon")?;
    f.rt.frame(STEP);
    let mask = &f.rt.state.add.occlusion_masks()[1];
    assert_eq!(mask.shape, MaskShape::Polygon, "the picker turns the shape");
    assert_eq!(
        mask.points.len(),
        4,
        "a rectangle becomes a four-point outline"
    );

    click_key(&mut f.rt, "io-shape-text")?;
    f.rt.frame(STEP);
    let mask = &f.rt.state.add.occlusion_masks()[1];
    assert_eq!(mask.shape, MaskShape::Text, "the label shape applies");
    assert_eq!(mask.ordinal, 0, "a label stops hiding a card");
    assert!(
        f.rt.elements().iter().any(|element| {
            !element.exiting && element.key.as_deref() == Some("io-label-input")
        }),
        "the label field appears for a label mask"
    );
    Ok(())
}

#[test]
fn a_shape_switch_saves_the_ordinal_the_mask_had() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    f.rt.update(|state, _| add_card::seed_occlusion_scene(state));
    f.rt.frame(STEP);
    // The scene selects the second rectangle, which hides card 2.
    click_key(&mut f.rt, "io-shape-polygon")?;
    f.rt.frame(STEP);
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    f.rt.frame(STEP);

    let note = f
        .rt
        .state
        .store
        .browse_cards("")
        .map_err(|error| error.to_string())?
        .into_iter()
        .find_map(|entry| {
            let card = f.rt.state.store.card(entry.card_id).ok().flatten()?;
            let note = f.rt.state.store.note(card.note_id).ok().flatten()?;
            note.fields[0].contains("image-occlusion").then_some(note)
        })
        .ok_or("the occlusion note was not saved")?;
    let shapes = ranki_model::parse_image_occlusion_field(&note.fields[0]);
    let polygon = shapes
        .shapes
        .iter()
        .find(|shape| shape.shape.as_str() == "polygon")
        .ok_or("the switched mask was not saved")?;
    assert_eq!(
        polygon.ordinals,
        [2],
        "the switched mask keeps the card it hid"
    );
    Ok(())
}

#[test]
fn typing_a_label_reaches_the_canvas_and_the_saved_marker() -> Result<(), String>
{
    let (mut f, card_id, note_id) = occlusion_note_seed()?;
    f.rt.update(|state, _| {
        add_card::seed_edit_occlusion_scene(state, card_id, note_id);
    });
    f.rt.frame(STEP);
    assert!(
        f.rt.elements().iter().any(|element| {
            !element.exiting && element.key.as_deref() == Some("io-label-input")
        }),
        "the stored label is selected, so its field shows"
    );

    click_key(&mut f.rt, "io-label-input")?;
    text(&mut f.rt, "!");
    let canvas =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                !element.exiting && element.key.as_deref() == Some("io-mask-3")
            })
            .and_then(|element| element.text)
            .ok_or("the label is not drawn")?;
    assert_ne!(
        canvas, "Keys: a:b",
        "typing changes the label on the canvas"
    );

    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    f.rt.frame(STEP);
    let note =
        f.rt.state
            .store
            .note(note_id)
            .map_err(|error| error.to_string())?
            .ok_or("the edited note is gone")?;
    let shapes = ranki_model::parse_image_occlusion_field(&note.fields[0]);
    let label = shapes
        .shapes
        .iter()
        .find(|shape| shape.shape.as_str() == "text")
        .ok_or("the label marker is gone")?;
    assert_eq!(
        label.properties.get("text").map(String::as_str),
        Some(canvas.as_str()),
        "the saved marker holds the text the canvas shows"
    );
    Ok(())
}

#[test]
fn selected_occlusion_mask_keeps_the_remove_button_and_outline()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    f.rt.update(|state, _| add_card::seed_occlusion_scene(state));
    f.rt.frame(STEP);

    assert_fill(
        by_key(&f.rt, "io-mask-1").fill,
        "#cba6f7e0",
        "selected mask fill",
    );
    assert_border(
        by_key(&f.rt, "io-mask-1").border_color,
        "#fab387ff",
        "selected mask border",
    );
    assert_border(
        by_key(&f.rt, "io-mask-0").border_color,
        "#cba6f7ff",
        "unselected mask border",
    );

    let elements = f.rt.elements();
    assert_eq!(
        elements
            .iter()
            .filter(|element| element.label.as_deref() == Some("Remove mask"))
            .count(),
        1,
        "the remove button stays on the selected mask"
    );
    let dots = elements.iter().filter(|element| {
        element.fill.hex() == "#fab387ff"
            && near(element.radius, 5.0)
            && near(element.rect[2], 10.0)
            && near(element.rect[3], 10.0)
    });
    assert_eq!(dots.count(), 0, "corner resize dots are gone");
    Ok(())
}

/// Whether no drawn element sits below `path`.
fn is_leaf(path: &str, drawn: &[ElementInfo]) -> bool {
    let prefix = format!("{path}/");
    !drawn.iter().any(|other| other.path.starts_with(&prefix))
}

/// The add-card preview draws the body a card draws, so its math is typeset
/// and a long equation shrinks instead of running out of the panel it is in.
#[test]
fn add_preview_typesets_math_inside_its_panel() -> Result<(), String> {
    for viewport in [(1280.0, 800.0), (390.0, 844.0), (320.0, 640.0)] {
        let mut f = seed(1, no_save())?;
        app::setup(&mut f.rt.state, Arc::new(|| {}));
        let mut rt = runtime_at(f.rt.state, viewport);
        rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
        rt.frame(STEP);
        click_key(&mut rt, "add-field-0")?;
        text(&mut rt, r"\[f(-x) = -2(-x)^3 + (-x) - 1 = 2x^3 + x - 1\]");
        rt.frame(STEP);

        let panel = by_key(&rt, "add-preview");
        let prefix = format!("{}/", panel.path);
        let drawn = rt
            .elements()
            .into_iter()
            .filter(|element| !element.exiting)
            .filter(|element| {
                element.path == panel.path || element.path.starts_with(&prefix)
            })
            .collect::<Vec<_>>();
        let math = drawn
            .iter()
            .filter(|element| is_leaf(&element.path, &drawn))
            .filter(|element| element.text.is_none() && element.rect[3] > 4.0)
            .max_by(|a, b| a.rect[2].total_cmp(&b.rect[2]))
            .ok_or("the add preview draws no typeset math")?;
        let (line_path, _) = math
            .path
            .rsplit_once('/')
            .ok_or("the typeset math has no line")?;
        let line = drawn
            .iter()
            .find(|element| element.path == line_path)
            .ok_or("the typeset math's line is not drawn")?;
        let right = math.rect[0] + math.rect[2];
        let limit = line.rect[0] + line.rect[2];
        assert!(
            right <= limit + 0.5,
            "{:?}: the equation runs {} pt past its line: right {right}, \
             limit {limit}",
            viewport,
            right - limit
        );
        assert!(
            drawn.iter().all(|element| element
                .text
                .as_deref()
                .is_none_or(|text| !text.contains('^'))),
            "{viewport:?}: the add preview draws math source glyphs instead \
             of the expression"
        );
    }
    Ok(())
}

#[test]
fn every_note_type_tab_explains_itself_on_hover() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    for kind in StockModelKind::ALL {
        f.rt.state
            .store
            .ensure_model(kind)
            .map_err(|error| error.to_string())?;
    }
    f.rt.state.reload_collection();
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);

    let tabs: Vec<ElementInfo> =
        f.rt.elements()
            .into_iter()
            .filter(|element| {
                !element.exiting
                    && element
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("add-model-tab-"))
            })
            .collect();
    assert_eq!(tabs.len(), 6, "one tab per note type the form offers");
    for tab in &tabs {
        let help = tab.help.as_deref().unwrap_or_default();
        assert!(
            !help.is_empty(),
            "{:?} has no tooltip explaining the type",
            tab.label
        );
    }

    let basic = &tabs[0];
    f.rt.pointer_move(
        basic.rect[0] + basic.rect[2] * 0.5,
        basic.rect[1] + basic.rect[3] * 0.5,
    );
    for _ in 0..24 {
        f.rt.frame(1.0 / 60.0);
    }
    let (tip, _) = f.rt.help_tooltip().expect("a tooltip on the resting tab");
    assert_eq!(
        tip,
        format!(
            "{}: Shows a front, then its back.",
            basic.label.as_deref().unwrap_or_default()
        )
    );
    Ok(())
}

/// The header and tags column takes exactly half of the occlusion editor and
/// the back extra takes the other half, at a desktop and at a page-capped
/// window, with a tag wider than the column.
#[test]
fn occlusion_lower_columns_split_the_editor_in_half() -> Result<(), String> {
    for viewport in [(1280.0, 1400.0), (1920.0, 1400.0)] {
        let mut f = seed(1, no_save())?;
        app::setup(&mut f.rt.state, Arc::new(|| {}));
        let mut rt = runtime_at(f.rt.state, viewport);
        rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
        rt.frame(STEP);
        rt.update(|state, _| add_card::seed_occlusion_scene(state));
        rt.frame(STEP);
        click_key(&mut rt, "add-tags-input")?;
        let tag =
            "a-tag-far-wider-than-half-of-the-editor-so-it-must-wrap-or-clip";
        text(&mut rt, &format!("{tag} "));
        rt.frame(STEP);
        let remove = format!("Remove {tag}");
        assert!(
            rt.elements().into_iter().any(
                |element| element.label.as_deref() == Some(remove.as_str())
            ),
            "{viewport:?}: the long tag became a chip"
        );

        let editor = by_key(&rt, "io-editor");
        let header = by_key(&rt, "add-field-2");
        let extra = by_key(&rt, "add-field-3");
        assert!(
            near(header.rect[2], extra.rect[2]),
            "{viewport:?}: header {} and back extra {} are not the same width",
            header.rect[2],
            extra.rect[2]
        );
        assert!(
            near(header.rect[0], editor.rect[0]),
            "{viewport:?}: the header column starts at {} instead of {}",
            header.rect[0],
            editor.rect[0]
        );
        assert!(
            near(
                extra.rect[0] + extra.rect[2],
                editor.rect[0] + editor.rect[2]
            ),
            "{viewport:?}: the back extra column ends at {} instead of {}",
            extra.rect[0] + extra.rect[2],
            editor.rect[0] + editor.rect[2]
        );
        assert!(
            near(extra.rect[0] - (header.rect[0] + header.rect[2]), 20.0),
            "{viewport:?}: the columns are {} apart, not 20",
            extra.rect[0] - (header.rect[0] + header.rect[2])
        );
    }
    Ok(())
}

#[test]
fn the_deck_picker_names_a_subdeck_the_way_the_card_preview_does()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let child =
        f.rt.state
            .store
            .create_deck("Parent::Child")
            .map_err(|error| error.to_string())?
            .id;
    f.rt.state.reload_collection();
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    f.rt.update(|state, _| state.add.deck_id = Some(child));
    f.rt.frame(STEP);

    let button = by_key(&f.rt, "add-deck-picker");
    text_in(&f.rt, "Parent › Child", &button);

    click_key(&mut f.rt, "add-deck-picker")?;
    f.rt.frame(STEP);
    let index =
        f.rt.state
            .decks
            .iter()
            .position(|deck| deck.id == child)
            .ok_or("the child deck left the list")?;
    let row = by_key(&f.rt, &format!("add-deck-{index}"));
    text_in(&f.rt, "Parent › Child", &row);
    assert_eq!(
        row.help.as_deref(),
        Some("Adds the card to Parent › Child."),
        "the row's help spells the path the way the row does"
    );
    Ok(())
}

/// The same box on the card the phone adds notes on.
#[test]
fn a_tap_on_an_add_card_field_label_focuses_it() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    let mut rt = runtime_at(f.rt.state, (390.0, 844.0));
    rt.frame(STEP);
    rt.update(|_, tx| tx.blur());
    rt.frame(STEP);
    let editor = field_editor(&rt, "add-field-0")?;
    let label = rt
        .elements()
        .into_iter()
        .filter(|element| element.text.as_deref() == Some("Front"))
        .min_by(|left, right| left.rect[1].total_cmp(&right.rect[1]))
        .ok_or("no first field label")?;
    let point = (label.rect[0] + label.rect[2] * 0.5, label.rect[1] + 6.0);
    rt.touch(1, rune::TouchPhase::Started, point.0, point.1, 1.0);
    rt.touch(1, rune::TouchPhase::Ended, point.0, point.1, 1.06);
    rt.frame(0.1);
    let focused = rt
        .elements()
        .into_iter()
        .find(|element| element.focused && !element.exiting)
        .ok_or("the field label focused nothing")?;
    assert_eq!(
        focused.path, editor.path,
        "the label focused the front editor"
    );
    Ok(())
}

/// The last label on the add card, whose field sits below the first screenful.
#[test]
fn a_tap_on_the_tags_label_focuses_its_field() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    let mut rt = runtime_at(f.rt.state, (390.0, 844.0));
    rt.frame(STEP);
    rt.update(|_, tx| tx.blur());
    rt.frame(STEP);
    for _ in 0..20 {
        let shown = rt.elements().into_iter().any(|element| {
            element.text.as_deref() == Some("Tags")
                && element.rect[1] >= 100.0
                && element.rect[1] + element.rect[3] <= 760.0
        });
        if shown {
            break;
        }
        rt.update(|_, tx| {
            tx.scroll_to_instant("add-scroll", 0.0, f32::MAX);
        });
        rt.frame(0.05);
    }
    let editor = field_editor(&rt, "add-tags")?;
    let label = rt
        .elements()
        .into_iter()
        .filter(|element| element.text.as_deref() == Some("Tags"))
        .min_by(|left, right| left.rect[1].total_cmp(&right.rect[1]))
        .ok_or("no tags label")?;
    let point = (label.rect[0] + label.rect[2] * 0.5, label.rect[1] + 6.0);
    rt.touch(1, rune::TouchPhase::Started, point.0, point.1, 1.0);
    rt.touch(1, rune::TouchPhase::Ended, point.0, point.1, 1.06);
    rt.frame(0.1);
    let focused = rt
        .elements()
        .into_iter()
        .find(|element| element.focused && !element.exiting)
        .ok_or("the tags label focused nothing")?;
    assert_eq!(focused.path, editor.path, "the label focused the tag entry");
    Ok(())
}

/// The link button wraps the selected words in an anchor to the typed
/// destination, using the selection as the link's name.
#[test]
fn the_link_button_wraps_the_selection_in_an_anchor() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "Anki manual");
    press(
        &mut f.rt,
        Key::Home,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    let button = toolbar_button_rect(&f.rt, "add-field-0", "Add link")?;
    click_center(&mut f.rt, button);
    let popup = by_key(&f.rt, "add-link-popup");
    assert!(
        near(popup.rect[0], button[0]),
        "the dialog opens at its button: button {button:?}, popup {:?}",
        popup.rect
    );

    click_key(&mut f.rt, "add-link-dest")?;
    text(&mut f.rt, "docs.ankiweb.net");
    press(&mut f.rt, Key::Enter, Mods::default());

    assert_eq!(
        field_text(&f.rt, "Front").as_deref(),
        Some("<a href=\"https://docs.ankiweb.net\">Anki manual</a>"),
        "a bare domain gains a scheme and the selection becomes the words"
    );
    assert!(
        f.rt.elements()
            .iter()
            .all(|element| element.key.as_deref() != Some("add-link-popup")),
        "the dialog closes once the anchor is written"
    );
    Ok(())
}

/// Escape closes the link dialog without touching the field.
#[test]
fn escape_closes_the_link_dialog() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "Plain words");
    let button = toolbar_button_rect(&f.rt, "add-field-0", "Add link")?;
    click_center(&mut f.rt, button);
    by_key(&f.rt, "add-link-popup");

    press(&mut f.rt, Key::Escape, Mods::default());

    assert_eq!(
        field_text(&f.rt, "Front").as_deref(),
        Some("Plain words"),
        "the field keeps its text"
    );
    assert_eq!(
        f.rt.state.view,
        View::AddCard,
        "Escape only closes the dialog"
    );
    Ok(())
}
