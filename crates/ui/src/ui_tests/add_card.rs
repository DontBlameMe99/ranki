use super::{Fixture, Rt, STEP, click_key, no_save, press, seed, text};
use crate::{
    add_card,
    app::{UiAction, View, dispatch},
};
use ranki_model::image_occlusion::ShapeKind;
use ranki_model::occlusion::{
    ImageOcclusionDraft, NormalizedRect, OcclusionMask, label_rect,
};
use ranki_model::{Id, MathSyntax, NewNote, Note, StockModelKind};
use rune::{Key, Mods};

fn field_text(rt: &Rt, label: &str) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|element| element.label.as_deref() == Some(label))
        .and_then(|element| element.text)
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "saving a new note plus the duplicate-refusal scenario read as one add flow"
)]
fn ctrl_enter_saves_the_add_card_form() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, &UiAction::OpenAdd, tx));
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
    {
        let mut f = seed(1, no_save())?;
        f.rt.update(|state, tx| dispatch(state, &UiAction::OpenAdd, tx));
        f.rt.frame(STEP);
        click_key(&mut f.rt, "add-field-0")?;
        text(&mut f.rt, "Question 0?");
        click_key(&mut f.rt, "add-field-1")?;
        text(&mut f.rt, "a typed back");
        press(
            &mut f.rt,
            Key::Enter,
            Mods {
                cmd: true,
                ctrl: true,
                ..Mods::default()
            },
        );
        assert!(
            f.rt.state
                .toasts
                .entries()
                .iter()
                .any(|toast| toast.options.text
                    == "A note with this first field already exists"),
            "the duplicate reported loudly"
        );
        let texts: Vec<&str> =
            f.rt.state
                .add
                .fields
                .iter()
                .map(|field| field.text.as_str())
                .collect();
        assert_eq!(
            texts,
            ["Question 0?", "a typed back"],
            "the draft kept its text"
        );
    }
    {
        let mut f = math_fixture(0, MathSyntax::Typst)?;
        f.rt.update(|state, tx| dispatch(state, &UiAction::OpenAdd, tx));
        f.rt.frame(STEP);
        click_key(&mut f.rt, "add-field-0")?;
        text(&mut f.rt, "$x^2$");
        f.rt.update(|state, tx| dispatch(state, &UiAction::SaveNote, tx));
        let note = saved_note(&f, 0)?;
        assert_eq!(
            note.fields.first().map(String::as_str),
            Some("\\(x^2\\)"),
            "Typst input is written as an Anki math span"
        );
        assert!(
            f.rt.state
                .add
                .fields
                .iter()
                .all(|field| field.text.is_empty()),
            "the untouched form clears even though stored math differs"
        );
    }
    {
        let mut f = math_fixture(1, MathSyntax::Typst)?;
        let before =
            f.rt.state
                .store
                .find_cards("")
                .map_err(|error| error.to_string())?
                .len();
        f.rt.update(|state, tx| dispatch(state, &UiAction::OpenAdd, tx));
        f.rt.frame(STEP);
        click_key(&mut f.rt, "add-field-0")?;
        text(&mut f.rt, "$x^2");
        f.rt.update(|state, tx| dispatch(state, &UiAction::SaveNote, tx));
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
    }
    Ok(())
}

#[test]
fn reloading_models_during_an_edit_keeps_the_edited_model_selected()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let reversed = f
        .rt
        .state
        .models
        .iter()
        .position(|model| {
            StockModelKind::of(model) == Some(StockModelKind::BasicAndReversed)
        })
        .ok_or("the form lists no reversed type")?;
    let model_id = f.rt.state.models[reversed].id;
    let field_count = f.rt.state.models[reversed].fields.len();
    let ids =
        f.rt.state
            .store
            .add_note(&ranki_model::NewNote {
                model_id,
                deck_id: f.deck,
                fields: vec!["front".to_owned(); field_count],
                tags: Vec::new(),
            })
            .map_err(|error| error.to_string())?;
    let card_id = ids[0];
    let note_id =
        f.rt.state
            .store
            .card(card_id)
            .map_err(|error| error.to_string())?
            .ok_or("no card for the new note")?
            .note_id;
    f.rt.update(|state, tx| {
        if state.edit_note(card_id, note_id) {
            tx.instant();
        }
    });
    f.rt.frame(STEP);
    let recorded_index = f.rt.state.add.model_index;
    assert_eq!(f.rt.state.models[recorded_index].id, model_id);

    // A reload replaces the model list. Drop an earlier model from the
    // cached list, as a deletion during the edit would, then resync.
    let earlier =
        f.rt.state
            .models
            .iter()
            .position(|model| model.id != model_id)
            .ok_or("no earlier model to drop")?;
    assert!(earlier < recorded_index, "the dropped model sits before it");
    f.rt.update(|state, _tx| {
        state.models.remove(earlier);
        add_card::sync_model_index(state);
    });
    let index = f.rt.state.add.model_index;
    assert_eq!(
        f.rt.state.models[index].id, model_id,
        "the index still names the edited model"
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
            shape: ShapeKind::Ellipse,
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
            shape: ShapeKind::Polygon,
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
            shape: ShapeKind::Text,
            rect: label_rect((0.7, 0.05), "Keys: a:b", 0.05),
            text: "Keys: a:b".to_owned(),
            font_size: 0.05,
            ..OcclusionMask::default()
        },
    ];
    let fields = ImageOcclusionDraft {
        header: String::from("Header"),
        back_extra: String::from("Notes"),
        comments: String::new(),
        image: String::from("diagram.png"),
        masks: masks.to_vec(),
        hides_inactive: true,
    }
    .into_fields();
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
        if state.edit_note(card_id, note_id) {
            tx.instant();
        }
    });
    f.rt.frame(STEP);
    f.rt.update(|state, tx| dispatch(state, &UiAction::SaveNote, tx));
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
fn deck_combobox_selection_sets_deck_and_clears_error() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, &UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    f.rt.update(|state, _tx| {
        state
            .add
            .errors
            .insert("deck".to_owned(), "Choose a deck".to_owned());
    });
    click_key(&mut f.rt, "add-deck-picker")?;
    f.rt.frame(STEP);
    let option = format!("add-deck-picker-option-{}", f.deck);
    click_key(&mut f.rt, &option)?;
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.add.deck_id, Some(f.deck));
    assert!(
        !f.rt.state.add.errors.contains_key("deck"),
        "choosing a deck clears the deck error"
    );
    Ok(())
}
