use ranki_model::{Id, Note, TagUsage};
use rune::{ElementInfo, Key, Mods};

use super::{Fixture, Rt, STEP, click_key, no_save, press, seed, text};

use crate::app::{Confirmation, UiAction, dispatch};

fn open_screen(rt: &mut Rt) {
    rt.update(|state, tx| dispatch(state, &UiAction::OpenTags, tx));
    rt.frame(STEP);
    rt.frame(STEP);
}

fn seeded_note(f: &Fixture, index: usize) -> Result<(Id, Note), String> {
    let card_id = *f.cards.get(index).ok_or("the seeded card")?;
    let card =
        f.rt.state
            .store
            .card(card_id)
            .map_err(|error| error.to_string())?
            .ok_or("the seeded card")?;
    let note =
        f.rt.state
            .store
            .note(card.note_id)
            .map_err(|error| error.to_string())?
            .ok_or("the seeded note")?;
    Ok((card.deck_id, note))
}

fn tag_card(
    f: &mut Fixture,
    index: usize,
    tags: &[&str],
) -> Result<(), String> {
    let (deck, mut note) = seeded_note(f, index)?;
    note.tags = tags.iter().map(|tag| (*tag).to_owned()).collect();
    f.rt.state
        .store
        .update_note(&note, deck)
        .map_err(|error| error.to_string())
}

fn stored_tags(f: &Fixture) -> Vec<TagUsage> {
    f.rt.state.store.tag_counts().expect("tag counts")
}

fn note_tags(f: &Fixture, index: usize) -> Result<Vec<String>, String> {
    Ok(seeded_note(f, index)?.1.tags)
}

fn element_with_text(rt: &Rt, value: &str) -> Option<ElementInfo> {
    rt.elements().into_iter().find(|element| {
        !element.exiting
            && element.role == "text"
            && element.text.as_deref() == Some(value)
    })
}

#[test]
fn deleting_a_parent_tag_takes_the_tags_under_it() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    tag_card(&mut f, 0, &["language", "language::verbs", "exam"])?;
    tag_card(&mut f, 1, &["language::nouns"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    click_key(&mut f.rt, "tags-delete-language")?;
    f.rt.frame(STEP);
    assert!(
        matches!(
            f.rt.state.confirmation,
            Some(Confirmation::RemoveTag { ref names, children, .. })
                if names == &[String::from("language")] && children == 2
        ),
        "{:?}",
        f.rt.state.confirmation
    );
    assert!(
        element_with_text(
            &f.rt,
            "language and the tags under it will be removed from your notes."
        )
        .is_some(),
        "the dialog says the children go too"
    );
    click_key(&mut f.rt, "confirm-primary")?;
    f.rt.frame(STEP);

    let left: Vec<String> =
        stored_tags(&f).into_iter().map(|tag| tag.name).collect();
    assert_eq!(left, [String::from("exam")], "{left:?}");
    assert!(note_tags(&f, 0)?.contains(&String::from("exam")));
    assert!(
        !note_tags(&f, 1)?
            .iter()
            .any(|tag| tag.starts_with("language")),
        "the second note lost its nested tag"
    );
    Ok(())
}

#[test]
fn ctrl_a_selects_all_filtered_tags() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    tag_card(&mut f, 0, &["language", "language::verbs", "exam"])?;
    tag_card(&mut f, 1, &["language::nouns", "math"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);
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
        f.rt.state.tags.selection.items().len(),
        5,
        "Ctrl+A selects every tag"
    );

    click_key(&mut f.rt, "tags-search")?;
    text(&mut f.rt, "language");
    f.rt.frame(STEP);
    press(&mut f.rt, Key::Escape, Mods::default());
    press(
        &mut f.rt,
        Key::Command('a'),
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    let mut picked = f.rt.state.tags.selection.items().to_vec();
    picked.sort();
    let mut expected = vec![
        String::from("language"),
        String::from("language::nouns"),
        String::from("language::verbs"),
    ];
    expected.sort();
    assert_eq!(picked, expected, "Ctrl+A selects only filtered tags");
    Ok(())
}
