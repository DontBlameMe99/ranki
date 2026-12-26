use ranki_model::{Id, Note, StockModelKind};
use rune::{Key, Mods};

use super::{Fixture, Rt, STEP, by_key, click_key, no_save, press, seed, text};
use crate::app::{Confirmation, UiAction, dispatch};

fn open_screen(rt: &mut Rt) {
    rt.update(|state, tx| dispatch(state, &UiAction::OpenNoteTypes, tx));
    rt.frame(STEP);
    rt.frame(STEP);
}

fn stored(f: &Fixture) -> Vec<ranki_model::NoteModel> {
    f.rt.state.store.models().expect("models")
}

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
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "create, field removal, card add, delete, and delete-unused are one editor scenario list"
)]
fn delete_unused_removes_genanki_and_cloned_types_but_keeps_stock_types()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let genanki = add_stored_type(&mut f, "Basic (genanki)")?;
    let mut plus = StockModelKind::Basic.definition();
    plus.name = String::from("Basic++");
    let plus_id =
        f.rt.state
            .store
            .create_model(&plus)
            .map(|stored| stored.id)
            .map_err(|error| error.to_string())?;
    let spare = add_stored_type(&mut f, "Spare")?;
    let _cloze =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Cloze)
            .map_err(|error| error.to_string())?;
    let _occlusion =
        f.rt.state
            .store
            .ensure_model(StockModelKind::ImageOcclusion)
            .map_err(|error| error.to_string())?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    click_key(&mut f.rt, "note-types-delete-unused")?;
    f.rt.frame(STEP);
    let mut expected = vec![genanki, plus_id, spare];
    expected.sort_unstable();
    match &f.rt.state.confirmation {
        Some(Confirmation::RemoveUnusedNoteTypes { ids }) => {
            let mut found = ids.clone();
            found.sort_unstable();
            assert_eq!(
                found, expected,
                "the confirmation names the unused types"
            );
        }
        other => panic!("expected a delete-unused confirmation, got {other:?}"),
    }

    click_key(&mut f.rt, "confirm-primary")?;
    f.rt.frame(STEP);
    let names: Vec<String> =
        stored(&f).iter().map(|model| model.name.clone()).collect();
    for kept in ["Basic", "Cloze", "Image Occlusion"] {
        assert!(names.iter().any(|name| name == kept), "{kept} stays");
    }
    for gone in ["Basic (genanki)", "Basic++", "Spare"] {
        assert!(!names.iter().any(|name| name == gone), "{gone} goes");
    }
    {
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
                .entries()
                .iter()
                .any(|toast| toast.options.text == "Note type created")
        );
        by_key(&f.rt, "note-card-0");
    }
    {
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
    }
    {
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
    }
    {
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
                .entries()
                .iter()
                .any(|toast| toast.options.text == "Note type removed")
        );
        assert!(f.rt.state.confirmation.is_none());
    }
    Ok(())
}

#[test]
fn ctrl_a_selects_every_note_type() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    open_screen(&mut f.rt);
    let expected =
        f.rt.state
            .models
            .iter()
            .map(|model| model.id)
            .collect::<Vec<_>>();
    assert!(
        expected.len() > 1,
        "there is more than one note type to select"
    );
    let anchor = expected[1];
    click_key(&mut f.rt, &format!("note-types-row-{anchor}"))?;
    press(
        &mut f.rt,
        Key::Command('a'),
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    assert_eq!(
        f.rt.state.note_types.selection.items(),
        expected.as_slice(),
        "Ctrl+A selects every note type"
    );
    assert_eq!(
        f.rt.state.note_types.selection.primary().copied(),
        Some(anchor),
        "Ctrl+A keeps the current note type primary"
    );
    Ok(())
}
