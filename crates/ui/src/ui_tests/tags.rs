//! Tags screen: the entry points, the list, the search, and the dialogs.

use ranki_model::{Id, Note, TagUsage};
use rune::ElementInfo;

use super::{Fixture, Rt, STEP, click_key, no_save, seed};

use crate::app::{Confirmation, UiAction, dispatch};

/// Opens the screen the way the rail does, and lets the frame settle.
fn open_screen(rt: &mut Rt) {
    rt.update(|state, tx| dispatch(state, UiAction::OpenTags, tx));
    rt.frame(STEP);
    rt.frame(STEP);
}

/// One seeded card's deck and note, so a test can read or write its tags.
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

/// Writes `tags` over the seeded card's note, so the rows have counts.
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

/// The tags the store holds, with their note counts.
fn stored_tags(f: &Fixture) -> Vec<TagUsage> {
    f.rt.state.store.tag_counts().expect("tag counts")
}

/// The tags one seeded card's note carries.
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
