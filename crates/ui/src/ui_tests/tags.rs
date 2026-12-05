//! Tags screen: the entry points, the list, the search, and the dialogs.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use ranki_model::{Id, Note, Store, TagUsage};
use rune::{Color, ElementInfo, Key, Mods};

use super::{
    EPS, Fixture, Rt, STEP, assert_near, by_key, click_key, click_key_with,
    click_label, contains, create_collection, double_click_key, field_box,
    menu_labels, near, no_save, press, row_count, runtime_at, seed, style,
    text, text_in,
};

use crate::{
    Options,
    app::{Confirmation, Launch, State, UiAction, View, dispatch},
    theme,
    theme::Space,
};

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

/// The text a row draws inside itself, so a count or name reads from that row.
fn row_text(rt: &Rt, key: &str, value: &str) -> Option<ElementInfo> {
    let prefix = format!("{}/", by_key(rt, key).path);
    rt.elements().into_iter().find(|element| {
        !element.exiting
            && element.path.starts_with(&prefix)
            && element.text.as_deref() == Some(value)
    })
}

/// Right-clicks the row of the tag named `name`.
fn right_click_tag(rt: &mut Rt, name: &str) {
    let row = by_key(rt, &format!("tags-row-{name}")).rect;
    let (x, y) = (row[0] + 60.0, row[1] + row[3] * 0.5);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(STEP);
}

/// A phone window at the tags screen, with one note carrying `tags`.
fn phone_screen(tags: &[&str]) -> Result<(tempfile::TempDir, Rt), String> {
    let (dir, mut store, _deck, cards) = create_collection(1)?;
    let card = store
        .card(cards[0])
        .map_err(|error| error.to_string())?
        .ok_or("the seeded card")?;
    let mut note = store
        .note(card.note_id)
        .map_err(|error| error.to_string())?
        .ok_or("the seeded note")?;
    note.tags = tags.iter().map(|tag| (*tag).to_owned()).collect();
    store
        .update_note(&note, card.deck_id)
        .map_err(|error| error.to_string())?;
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
    open_screen(&mut rt);
    Ok((dir, rt))
}

#[test]
fn the_tags_screen_opens_from_the_rail() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    tag_card(&mut f, 0, &["exam"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    click_key(&mut f.rt, "nav-Tags")?;
    f.rt.frame(STEP);

    assert_eq!(f.rt.state.view, View::Tags);
    assert!(by_key(&f.rt, "tags-list").rect[2] > 0.0, "the list draws");
    assert!(
        by_key(&f.rt, "tags-row-exam").rect[3] > 0.0,
        "the seeded tag has its row"
    );
    assert!(
        by_key(&f.rt, "tags-search-input").focused,
        "the search takes focus"
    );

    let colors = f.rt.state.colors();
    let button = by_key(&f.rt, "tags-add");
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
    let label_element = text_in(&f.rt, "Add tag", &button);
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
fn the_tags_heading_carries_no_count() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    tag_card(&mut f, 0, &["exam", "grammar"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    assert!(
        element_with_text(&f.rt, "2 tags").is_none(),
        "the heading says the title alone"
    );
    assert!(
        by_key(&f.rt, "tags-row-exam").rect[3] > 0.0,
        "the list draws"
    );
    Ok(())
}

#[test]
fn a_tag_paints_its_own_hue() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    tag_card(&mut f, 0, &["exam", "language::verbs"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    let colors = f.rt.state.colors();
    let exam = theme::tag_hue("exam", colors);
    let verbs = theme::tag_hue("language::verbs", colors);
    assert_ne!(exam, verbs, "two names take their own hues");
    for (name, hue) in [("exam", exam), ("language::verbs", verbs)] {
        let row = by_key(&f.rt, &format!("tags-row-{name}"));
        assert!(
            tag_tile(&f.rt, &row, hue).is_some(),
            "the {name} row paints its tile in its hue"
        );
    }
    Ok(())
}

/// The tile a row opens with: a tinted square in `hue`.
fn tag_tile(rt: &Rt, row: &ElementInfo, hue: Color) -> Option<ElementInfo> {
    rt.elements().into_iter().find(|element| {
        !element.exiting
            && near(element.rect[2], element.rect[3])
            && element.rect[2] >= 24.0
            && element.fill == theme::alpha(hue, 0.16)
            && contains(row.rect, element.rect)
    })
}

#[test]
fn the_search_filters_the_list_as_it_is_typed() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    tag_card(&mut f, 0, &["language::verbs"])?;
    tag_card(&mut f, 1, &["language::nouns", "exam"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    click_key(&mut f.rt, "tags-search")?;
    text(&mut f.rt, "verb");
    f.rt.frame(STEP);
    by_key(&f.rt, "tags-row-language::verbs");
    assert!(
        f.rt.find("tags-row-language::nouns").is_none(),
        "a part of another tag does not match"
    );
    assert!(f.rt.find("tags-row-exam").is_none());

    select_all(&mut f.rt);
    text(&mut f.rt, "LANGUAGE");
    f.rt.frame(STEP);
    by_key(&f.rt, "tags-row-language::verbs");
    by_key(&f.rt, "tags-row-language::nouns");
    assert!(
        f.rt.find("tags-row-exam").is_none(),
        "the match ignores case"
    );

    select_all(&mut f.rt);
    text(&mut f.rt, "nothing");
    f.rt.frame(STEP);
    by_key(&f.rt, "tags-no-matches");
    assert!(f.rt.find("tags-list").is_none(), "the list steps aside");
    Ok(())
}

#[test]
fn adding_a_tag_lists_it_with_no_notes() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    open_screen(&mut f.rt);
    click_key(&mut f.rt, "tags-add")?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, "tags-add-name")?;
    text(&mut f.rt, "grammar");
    click_key(&mut f.rt, "tags-add-submit")?;
    f.rt.frame(STEP);

    assert!(f.rt.state.tags.dialog.is_none(), "the dialog closes");
    assert!(
        stored_tags(&f)
            .iter()
            .any(|tag| tag.name == "grammar" && tag.notes == 0),
        "the tag is stored with no notes: {:?}",
        stored_tags(&f)
    );
    by_key(&f.rt, "tags-row-grammar");
    assert!(
        row_text(&f.rt, "tags-row-grammar", "No notes").is_some(),
        "the row says the tag carries no notes"
    );
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| toast.text == "Tag added")
    );
    Ok(())
}

#[test]
fn an_empty_name_stays_in_the_dialog_as_an_error() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    open_screen(&mut f.rt);
    click_key(&mut f.rt, "tags-add")?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, "tags-add-submit")?;
    f.rt.frame(STEP);

    let dialog = f.rt.state.tags.dialog.as_ref().ok_or("still open")?;
    assert_eq!(
        dialog.error.as_deref(),
        Some("A tag needs a name"),
        "the error shows inside the dialog"
    );
    assert!(stored_tags(&f).is_empty(), "nothing was stored");
    Ok(())
}

#[test]
fn a_tag_that_already_exists_stays_in_the_dialog_as_an_error()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    tag_card(&mut f, 0, &["travel"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);
    click_key(&mut f.rt, "tags-add")?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, "tags-add-name")?;
    text(&mut f.rt, "Travel");
    click_key(&mut f.rt, "tags-add-submit")?;
    // The refused box fades to red, so the color settles over a few frames.
    for _ in 0..4 {
        f.rt.frame(STEP);
    }

    let dialog = f.rt.state.tags.dialog.as_ref().ok_or("still open")?;
    assert_eq!(
        dialog.error.as_deref(),
        Some("A tag named travel already exists"),
        "the dialog names the tag that is already there"
    );
    assert_eq!(
        field_box(&f.rt, "tags-add-name").border_color,
        Some(f.rt.state.colors().red),
        "the name box draws in red"
    );
    assert_eq!(stored_tags(&f).len(), 1, "nothing new is stored");
    assert!(
        !f.rt
            .state
            .toasts
            .iter()
            .any(|toast| toast.text == "Tag added"),
        "a refused tag does not report a write"
    );
    Ok(())
}

#[test]
fn renaming_a_tag_moves_every_note_and_merges_the_two() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    tag_card(&mut f, 0, &["exam"])?;
    tag_card(&mut f, 1, &["school"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    click_key(&mut f.rt, "tags-rename-exam")?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, "tags-rename-name")?;
    select_all(&mut f.rt);
    text(&mut f.rt, "School");
    click_key(&mut f.rt, "tags-rename-submit")?;
    f.rt.frame(STEP);

    let tags = stored_tags(&f);
    assert!(
        tags.iter()
            .any(|tag| tag.name == "school" && tag.notes == 2),
        "both notes carry the merged tag: {tags:?}"
    );
    assert!(
        tags.iter().all(|tag| tag.name != "exam"),
        "the old name is gone: {tags:?}"
    );
    by_key(&f.rt, "tags-row-school");
    assert!(f.rt.find("tags-row-exam").is_none(), "the old row is gone");
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| toast.text == "Tag renamed on 1 note")
    );
    assert_eq!(
        note_tags(&f, 0)?,
        ["school"],
        "the note carries the renamed tag"
    );
    Ok(())
}

#[test]
fn deleting_a_tag_asks_first_and_then_removes_it() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    tag_card(&mut f, 0, &["exam"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    click_key(&mut f.rt, "tags-delete-exam")?;
    f.rt.frame(STEP);
    assert!(
        matches!(
            f.rt.state.confirmation,
            Some(Confirmation::RemoveTag { ref names, notes, children })
                if names == &[String::from("exam")]
                    && notes == 1
                    && children == 0
        ),
        "{:?}",
        f.rt.state.confirmation
    );
    click_key(&mut f.rt, "confirm-primary")?;
    f.rt.frame(STEP);

    assert!(f.rt.state.confirmation.is_none());
    assert!(
        stored_tags(&f).iter().all(|tag| tag.name != "exam"),
        "{:?}",
        stored_tags(&f)
    );
    assert!(f.rt.find("tags-row-exam").is_none(), "the row is gone");
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| toast.text == "Tag removed from 1 note")
    );
    assert!(
        note_tags(&f, 0)?.is_empty(),
        "the note lost the tag: {:?}",
        note_tags(&f, 0)?
    );
    Ok(())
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
fn the_empty_state_stands_in_for_a_collection_without_tags()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    open_screen(&mut f.rt);

    assert_eq!(stored_tags(&f).len(), 0, "{:?}", stored_tags(&f));
    assert!(
        by_key(&f.rt, "tags-empty").rect[3] > 0.0,
        "the empty state draws"
    );
    assert!(f.rt.find("tags-list").is_none(), "there is no list");
    Ok(())
}

#[test]
fn a_long_tag_name_truncates_inside_its_row() -> Result<(), String> {
    let name = String::from(
        "medical_terminology_of_the_second_year_programme_and_the_first_year_programme_and_the_optional_summer_programme_and_the_graduation_programme",
    );
    let mut f = seed(1, no_save())?;
    tag_card(&mut f, 0, &[name.as_str()])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    let row = by_key(&f.rt, &format!("tags-row-{name}"));
    let panel = by_key(&f.rt, "tags-list");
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
        label.rect[0] + label.rect[2] <= panel.rect[0] + panel.rect[2] + EPS,
        "the name stays inside the list panel: {:?} in {:?}",
        label.rect,
        panel.rect
    );
    assert_eq!(
        label.help.as_deref(),
        Some(name.as_str()),
        "the tooltip carries the whole name"
    );
    Ok(())
}

/// The note count's help hangs from its own words: resting on the numbers
/// names what they count, and the tooltip opens under the pointer.
#[test]
fn the_note_count_tooltip_opens_under_its_numbers() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    tag_card(&mut f, 0, &["language::verbs"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    let count = row_text(&f.rt, "tags-row-language::verbs", "1 note")
        .ok_or("the row shows its note count")?;
    let row = by_key(&f.rt, "tags-row-language::verbs");
    assert!(
        count.rect[2] < row.rect[2] * 0.5,
        "the count hugs its words, so its help does not cover the row: {:?} in {:?}",
        count.rect,
        row.rect
    );

    let at = [count.rect[0] + 6.0, count.rect[1] + count.rect[3] * 0.5];
    f.rt.pointer_move(at[0], at[1]);
    for _ in 0..30 {
        f.rt.frame(1.0 / 60.0);
    }
    let (tip, rect) =
        f.rt.help_tooltip()
            .ok_or("the resting count showed no tooltip")?;
    assert_eq!(tip, "1 note carries this tag");
    let centre = rect[0] + rect[2] * 0.5;
    assert!(
        (centre - at[0]).abs() <= 2.0,
        "the tooltip hangs under the pointer at {}, not {}: {rect:?}",
        at[0],
        centre
    );
    Ok(())
}

/// Hovering a row leaves its children where they are. A control that gains or
/// loses a child on hover repaints the rest of its content one slot over, which
/// draws the row's icon at the pointer and its count where the icon belongs.
#[test]
fn a_hovered_row_keeps_its_content_slots() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    tag_card(&mut f, 0, &["exam"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    let count = row_text(&f.rt, "tags-row-exam", "1 note")
        .ok_or("the row shows its note count")?;
    let row = by_key(&f.rt, "tags-row-exam");
    f.rt.pointer_move(
        row.rect[0] + row.rect[2] * 0.5,
        row.rect[1] + row.rect[3] * 0.5,
    );
    for _ in 0..30 {
        f.rt.frame(1.0 / 60.0);
    }
    let hovered = row_text(&f.rt, "tags-row-exam", "1 note")
        .ok_or("the row still shows its note count")?;
    assert_eq!(
        hovered.path, count.path,
        "the row's content keeps its paint slots while the tooltip anchor mounts"
    );
    Ok(())
}

/// The whole card takes the pointer, not only its words: resting past the
/// actions' end still lights the card, and the card itself names no tooltip.
#[test]
fn the_whole_card_lights_under_the_pointer() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    tag_card(&mut f, 0, &["language::verbs"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    let row = by_key(&f.rt, "tags-row-language::verbs");
    let card = by_key(&f.rt, "tags-select-language::verbs");
    assert_near(card.rect[2], row.rect[2], "the card spans its row");
    let panel = by_key(&f.rt, "tags-list");
    assert_near(
        row.rect[0],
        panel.rect[0],
        "the row starts at the list border",
    );
    assert_near(
        row.rect[2],
        panel.rect[2],
        "the row runs to the list border",
    );
    f.rt.pointer_move(
        row.rect[0] + row.rect[2] - Space::INLINE.px(),
        row.rect[1] + row.rect[3] * 0.5,
    );
    for _ in 0..40 {
        f.rt.frame(1.0 / 60.0);
    }
    let hovered = by_key(&f.rt, "tags-select-language::verbs");
    assert_near(
        hovered.hover,
        1.0,
        "the card lights anywhere under the pointer",
    );
    assert_eq!(
        hovered.border_color.map_or(0.0, |edge| edge.a),
        0.0,
        "the hover paints a fill, not an outline"
    );
    assert!(
        f.rt.help_tooltip().is_none(),
        "the card names no tooltip: {:?}",
        f.rt.help_tooltip()
    );
    Ok(())
}

#[test]
fn the_search_action_opens_browse_on_the_cards_that_carry_it()
-> Result<(), String> {
    let mut f = seed(2, no_save())?;
    tag_card(&mut f, 0, &["language::verbs"])?;
    tag_card(&mut f, 1, &["exam"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    click_key(&mut f.rt, "tags-search-language::verbs")?;
    f.rt.frame(STEP);

    assert_eq!(f.rt.state.view, View::Browse, "the search opens Browse");
    assert_eq!(
        f.rt.state.browse.search.text, "tag:language::verbs",
        "Browse searches the tag the action names"
    );
    assert_eq!(
        f.rt.state.browse.hits.len(),
        1,
        "only the card that carries the tag shows: {:?}",
        f.rt.state.browse.hits
    );
    Ok(())
}

#[test]
fn thousands_of_tags_build_only_the_rows_on_screen() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    open_screen(&mut f.rt);
    let start = Instant::now();
    f.rt.update(|state, _tx| {
        state.tags.tags = (0..5_000)
            .map(|index| TagUsage {
                name: format!("topic_{:02}::tag_{index:04}", index % 37),
                notes: index % 13,
            })
            .collect();
        state.tags.changed();
    });
    f.rt.frame(STEP);
    let elapsed = start.elapsed();
    // A 64 point row fills the window about twelve times over at this height,
    // and the list keeps up to two viewports either side of what it shows.
    let window = (f.rt.state.height / 64.0).ceil() * 5.0;
    let mounted = row_count(&f.rt, "tags-row-");
    let rows = f32::from(u16::try_from(mounted).unwrap_or(u16::MAX));
    println!("5k tags: {elapsed:?}, mounted {mounted}, window {window}");
    assert!(
        rows <= window,
        "mounted {mounted} of 5000 tag rows against a window of {window}"
    );
    by_key(&f.rt, "tags-row-topic_00::tag_0000");

    f.rt.update(|_, tx| tx.scroll_to_bottom_instant("tags-scroll"));
    f.rt.frame(STEP);
    by_key(&f.rt, "tags-row-topic_04::tag_4999");
    let mounted = row_count(&f.rt, "tags-row-");
    let rows = f32::from(u16::try_from(mounted).unwrap_or(u16::MAX));
    assert!(
        rows <= window,
        "mounted {mounted} tag rows at the end against a window of {window}"
    );
    Ok(())
}

#[test]
fn the_phone_rows_keep_their_touch_target_and_actions() -> Result<(), String> {
    let (_dir, rt) = phone_screen(&["language::verbs", "exam"])?;
    let width = rt.state.width;
    for name in ["language::verbs", "exam"] {
        let row = by_key(&rt, &format!("tags-row-{name}"));
        assert!(
            row.rect[2] > width * 0.7,
            "the row takes the page width: {:?} in {width}",
            row.rect
        );
        assert!(
            row.rect[3] >= theme::MOBILE_TOUCH_TARGET - EPS,
            "the row is a touch target: {:?}",
            row.rect
        );
        let select = by_key(&rt, &format!("tags-select-{name}"));
        assert!(
            select.rect[3] >= theme::MOBILE_TOUCH_TARGET - EPS,
            "the tag itself is a touch target: {:?}",
            select.rect
        );
        assert!(
            select.rect[0] <= row.rect[0] + Space::RELATED.px() + EPS,
            "the tag's tile is part of the press target: {:?} in {:?}",
            select.rect,
            row.rect
        );
        let search = by_key(&rt, &format!("tags-search-{name}"));
        let rename = by_key(&rt, &format!("tags-rename-{name}"));
        let delete = by_key(&rt, &format!("tags-delete-{name}"));
        for (label, action) in [
            ("search", search.rect),
            ("rename", rename.rect),
            ("delete", delete.rect),
        ] {
            assert!(
                action[3] >= theme::MOBILE_TOUCH_TARGET - EPS,
                "the {label} action is a touch target: {action:?}"
            );
            assert!(
                action[0] + action[2] <= row.rect[0] + row.rect[2] + EPS,
                "the {label} action stays inside its row: {action:?} in {:?}",
                row.rect
            );
            assert!(
                action[0] + action[2] <= width + EPS,
                "the {label} action stays on screen: {action:?} in {width}"
            );
        }
        assert!(
            rename.rect[0] > row.rect[0] + row.rect[2] * 0.5,
            "the actions sit at the right edge: {:?} in {:?}",
            rename.rect,
            row.rect
        );
    }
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
fn the_more_sheet_reaches_tags_on_a_phone() -> Result<(), String> {
    let (_dir, mut rt) = phone_screen(&[])?;
    rt.update(|state, tx| dispatch(state, UiAction::OpenDecks, tx));
    rt.frame(STEP);
    click_key(&mut rt, "bottom-nav-More")?;
    rt.frame(STEP);
    click_key(&mut rt, "more-tags")?;
    rt.frame(STEP);

    assert_eq!(rt.state.view, View::Tags);
    assert!(!rt.state.nav.more_open, "a pick closes the sheet");
    assert_eq!(
        tab_ink(&rt, "More"),
        rt.state.colors().mauve,
        "More reads as the current destination"
    );
    by_key(&rt, "tags-scroll");
    Ok(())
}

#[test]
fn ctrl_click_selects_tags_and_one_removal_takes_them_all() -> Result<(), String>
{
    let mut f = seed(2, no_save())?;
    tag_card(&mut f, 0, &["exam"])?;
    tag_card(&mut f, 1, &["school"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    click_key_with(&mut f.rt, "tags-select-exam", ctrl)?;
    click_key_with(&mut f.rt, "tags-select-school", ctrl)?;
    f.rt.frame(STEP);

    assert_eq!(
        f.rt.state.tags.selection.items().to_vec(),
        ["exam", "school"],
        "both rows are selected"
    );
    right_click_tag(&mut f.rt, "school");
    assert_eq!(
        menu_labels(&f.rt, "tags-menu"),
        ["Remove 2 tags"],
        "a menu on the selection offers only the removal"
    );

    click_label(&mut f.rt, "Remove 2 tags")?;
    f.rt.frame(STEP);
    assert!(
        element_with_text(&f.rt, "Remove 2 tags?").is_some(),
        "the dialog counts the tags going"
    );
    assert!(
        matches!(
            f.rt.state.confirmation,
            Some(Confirmation::RemoveTag { ref names, .. })
                if names == &[String::from("exam"), String::from("school")]
        ),
        "{:?}",
        f.rt.state.confirmation
    );
    click_key(&mut f.rt, "confirm-primary")?;
    f.rt.frame(STEP);

    assert!(stored_tags(&f).is_empty(), "{:?}", stored_tags(&f));
    assert!(
        f.rt.find("tags-row-exam").is_none(),
        "the first row is gone"
    );
    assert!(
        f.rt.find("tags-row-school").is_none(),
        "the second row is gone"
    );
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| toast.text == "2 tags removed")
    );
    Ok(())
}

#[test]
fn shift_click_selects_the_tags_between_two_rows() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    tag_card(&mut f, 0, &["alpha", "beta", "gamma"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    click_key_with(
        &mut f.rt,
        "tags-select-alpha",
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    )?;
    click_key_with(
        &mut f.rt,
        "tags-select-gamma",
        Mods {
            shift: true,
            ..Mods::default()
        },
    )?;
    f.rt.frame(STEP);

    assert_eq!(
        f.rt.state.tags.selection.items().to_vec(),
        ["alpha", "beta", "gamma"],
        "the range spans the rows between the clicks"
    );
    assert_eq!(
        f.rt.state.tags.selection.primary().map(String::as_str),
        Some("alpha"),
        "the range keeps the anchor"
    );
    Ok(())
}

#[test]
fn a_plain_click_selects_the_tag_and_a_double_click_renames_it()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    tag_card(&mut f, 0, &["exam"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    click_key(&mut f.rt, "tags-select-exam")?;
    f.rt.frame(STEP);

    assert_eq!(f.rt.state.view, View::Tags, "a plain click stays here");
    assert_eq!(
        f.rt.state.tags.selection.items().to_vec(),
        ["exam"],
        "a plain click selects the tag alone"
    );

    double_click_key(&mut f.rt, "tags-select-exam")?;
    f.rt.frame(STEP);

    let dialog =
        f.rt.state
            .tags
            .dialog
            .as_ref()
            .ok_or("a double click opens the rename dialog")?;
    assert_eq!(dialog.name.text, "exam", "the dialog starts from the tag");
    by_key(&f.rt, "tags-rename-name");
    Ok(())
}

#[test]
fn a_right_click_picks_the_tag_under_it_and_renames_it() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    tag_card(&mut f, 0, &["exam", "school"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    right_click_tag(&mut f.rt, "school");
    assert_eq!(
        f.rt.state.tags.selection.items(),
        ["school"],
        "the press picks the row under it alone"
    );
    assert_eq!(
        menu_labels(&f.rt, "tags-menu"),
        ["Rename", "Remove"],
        "one picked tag offers both actions"
    );

    click_label(&mut f.rt, "Rename")?;
    f.rt.frame(STEP);
    assert!(
        element_with_text(&f.rt, "Rename tag").is_some(),
        "the rename dialog opens on the tag"
    );
    assert_eq!(
        f.rt.state.view,
        View::Tags,
        "the rename stays on the screen"
    );
    Ok(())
}

#[test]
fn a_plain_click_collapses_the_picks() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    tag_card(&mut f, 0, &["exam"])?;
    tag_card(&mut f, 1, &["school"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    click_key_with(&mut f.rt, "tags-select-exam", ctrl)?;
    click_key_with(&mut f.rt, "tags-select-school", ctrl)?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, "tags-select-exam")?;
    f.rt.frame(STEP);

    assert_eq!(f.rt.state.view, View::Tags, "the click stays on the list");
    assert_eq!(
        f.rt.state.tags.selection.items(),
        ["exam"],
        "a plain click keeps that tag alone"
    );
    Ok(())
}

#[test]
fn the_row_menu_acts_only_on_the_tags_the_search_shows() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    tag_card(&mut f, 0, &["exam"])?;
    tag_card(&mut f, 1, &["school"])?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    click_key_with(&mut f.rt, "tags-select-exam", ctrl)?;
    click_key_with(&mut f.rt, "tags-select-school", ctrl)?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, "tags-search")?;
    text(&mut f.rt, "school");
    f.rt.frame(STEP);

    right_click_tag(&mut f.rt, "school");
    assert_eq!(
        menu_labels(&f.rt, "tags-menu"),
        ["Rename", "Remove"],
        "the search leaves one name, so its menu offers both actions"
    );
    click_label(&mut f.rt, "Remove")?;
    f.rt.frame(STEP);
    assert!(
        matches!(
            f.rt.state.confirmation,
            Some(Confirmation::RemoveTag { ref names, .. })
                if names == &[String::from("school")]
        ),
        "{:?}",
        f.rt.state.confirmation
    );
    click_key(&mut f.rt, "confirm-primary")?;
    f.rt.frame(STEP);

    assert_eq!(
        note_tags(&f, 0)?,
        ["exam"],
        "the tag the search hid stays on its note"
    );
    assert!(note_tags(&f, 1)?.is_empty(), "the shown tag is removed");
    Ok(())
}

#[test]
fn deleting_unused_tags_leaves_the_tags_on_notes() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    tag_card(&mut f, 0, &["exam"])?;
    f.rt.state
        .store
        .register_tag("travel")
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _tx| state.reload_collection());
    open_screen(&mut f.rt);

    click_key(&mut f.rt, "tags-delete-unused")?;
    f.rt.frame(STEP);
    assert!(
        matches!(
            f.rt.state.confirmation,
            Some(Confirmation::RemoveUnusedTags { tags }) if tags == 1
        ),
        "{:?}",
        f.rt.state.confirmation
    );
    assert!(
        element_with_text(&f.rt, "1 tag that no note uses will be deleted.")
            .is_some(),
        "the dialog says what goes"
    );
    click_key(&mut f.rt, "confirm-primary")?;
    f.rt.frame(STEP);

    let left: Vec<String> =
        stored_tags(&f).into_iter().map(|tag| tag.name).collect();
    assert_eq!(left, [String::from("exam")], "{left:?}");
    assert_eq!(note_tags(&f, 0)?, ["exam"], "the note keeps its tag");
    assert!(f.rt.find("tags-row-travel").is_none(), "the row is gone");
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| toast.text == "1 unused tag deleted")
    );
    Ok(())
}
